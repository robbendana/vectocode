//! Warm persistent CLI worker pool for `claude` and `agy`.
//! Reuses long-lived `--input-format stream-json --output-format stream-json`
//! processes keyed by `(thread_id, session_id)` so Turn 2+ skips cold CLI
//! startup and MCP re-handshakes while never reusing a mismatched session.
//! Workers are evicted immediately on cancel, error, or any config/model/MCP
//! change, and auto-reaped after 8 minutes of inactivity.
use super::connections::{self, RunFiles};
use super::error_classifier::CliFailureClassifier;
use super::ndjson::{parse_agy_ndjson_line, parse_claude_ndjson_line};
use super::windows_shim::{build_tokio_cli_command, kill_process_tree_by_pid_async};
use super::{StreamEvent, StreamRunRequest};
use crate::vault::SecretMasker;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout};
use tokio::sync::{mpsc, watch};

const WARM_IDLE_SECS: u64 = 480;
const FIRST_EVENT_TIMEOUT_SECS: u64 = 120;
const MAX_STDERR_BYTES: usize = 4096;

type PoolSlot = (String, Option<String>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct WarmKey {
    provider: String,
    session_id: Option<String>,
    model: String,
    effort: String,
    shield_mode: String,
    cwd: PathBuf,
    mcp_digest: String,
}

impl WarmKey {
    fn from_req(bin: &str, req: &StreamRunRequest) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(bin.as_bytes());
        if let Ok(access) = &req.base.connections {
            hasher.update(if access.inherit_cli { b"1" } else { b"0" });
            for (k, v) in &access.servers {
                hasher.update(k.as_bytes());
                hasher.update(v.to_string().as_bytes());
            }
            for name in &access.enabled_native {
                hasher.update(b"+");
                hasher.update(name.as_bytes());
            }
            for name in &access.disabled_native {
                hasher.update(b"-");
                hasher.update(name.as_bytes());
            }
        }
        if let Some(sp) = &req.system_prompt {
            hasher.update(b"|sys|");
            hasher.update(sp.as_bytes());
        }
        for (k, v) in &req.base.env_vars {
            hasher.update(k.as_bytes());
            hasher.update(b"=");
            hasher.update(v.as_bytes());
        }
        let session_id = req
            .session_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('-'))
            .map(str::to_string);
        Self {
            provider: bin.to_string(),
            session_id,
            model: req.base.model.clone(),
            effort: req.base.effort.clone(),
            shield_mode: req.base.shield_mode.clone(),
            cwd: req.base.cwd.clone(),
            mcp_digest: format!("{:x}", hasher.finalize()),
        }
    }
}

struct WarmWorker {
    key: WarmKey,
    child: Child,
    pid: u32,
    stdin: ChildStdin,
    lines: Lines<BufReader<ChildStdout>>,
    stderr_buf: Arc<Mutex<Vec<u8>>>,
    _files: Option<RunFiles>,
    last_used: tokio::time::Instant,
}

fn read_warm_stderr(stderr_buf: &Arc<Mutex<Vec<u8>>>) -> String {
    let raw = stderr_buf.lock().unwrap_or_else(|e| e.into_inner()).clone();
    String::from_utf8_lossy(&raw).into_owned()
}

fn log_warm_stderr(
    bin: &str,
    stderr_buf: &Arc<Mutex<Vec<u8>>>,
    masker: &SecretMasker,
    reason: &str,
) -> String {
    let raw = read_warm_stderr(stderr_buf);
    if !raw.trim().is_empty() {
        let safe = masker.mask(raw.trim());
        let snippet: String = safe.chars().take(600).collect();
        tracing::warn!(cli = bin, reason, stderr = %snippet, "Warm CLI worker diagnostic");
    }
    raw
}

static WARM_POOL: LazyLock<Mutex<HashMap<PoolSlot, WarmWorker>>> = LazyLock::new(Mutex::default);

/// Immediately drop and kill any warm CLI workers associated with `thread_id`.
pub fn evict_thread(thread_id: &str) {
    let mut pool = WARM_POOL.lock().unwrap_or_else(|e| e.into_inner());
    pool.retain(|(tid, _), _| tid != thread_id);
}

fn evict_other_sessions_locked(
    pool: &mut HashMap<PoolSlot, WarmWorker>,
    thread_id: &str,
    keep_session: &Option<String>,
) {
    pool.retain(|(tid, sid), _| tid != thread_id || sid == keep_session);
}

fn take_worker(thread_id: &str, expected: &WarmKey) -> Option<WarmWorker> {
    let mut pool = WARM_POOL.lock().unwrap_or_else(|e| e.into_inner());
    // Evict any stale worker parked for this thread under a different session_id.
    evict_other_sessions_locked(&mut pool, thread_id, &expected.session_id);
    let slot = (thread_id.to_string(), expected.session_id.clone());
    let mut worker = pool.remove(&slot)?;
    if worker.key != *expected {
        drop(worker);
        return None;
    }
    match worker.child.try_wait() {
        Ok(None) => Some(worker),
        _ => {
            drop(worker);
            None
        }
    }
}

fn park_worker(thread_id: String, mut worker: WarmWorker) {
    let stamped = tokio::time::Instant::now();
    worker.last_used = stamped;
    let slot = (thread_id.clone(), worker.key.session_id.clone());
    {
        let mut pool = WARM_POOL.lock().unwrap_or_else(|e| e.into_inner());
        evict_other_sessions_locked(&mut pool, &thread_id, &slot.1);
        pool.insert(slot.clone(), worker);
    }
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(WARM_IDLE_SECS)).await;
        let mut pool = WARM_POOL.lock().unwrap_or_else(|e| e.into_inner());
        if pool.get(&slot).is_some_and(|w| w.last_used == stamped) {
            pool.remove(&slot);
        }
    });
}

async fn terminate_worker(bin: &str, worker: &mut WarmWorker) {
    if worker.pid != 0 {
        kill_process_tree_by_pid_async(worker.pid).await;
    }
    if let Err(error) = worker.child.kill().await
        && error.kind() != std::io::ErrorKind::InvalidInput
    {
        tracing::warn!(cli = bin, pid = worker.pid, %error, "Could not kill warm CLI worker");
    }
    if tokio::time::timeout(Duration::from_secs(2), worker.child.wait())
        .await
        .is_err()
    {
        tracing::warn!(cli = bin, pid = worker.pid, "Warm CLI worker did not exit within 2s");
    }
}

async fn send_event(tx: &mpsc::Sender<StreamEvent>, bin: &str, event: StreamEvent) {
    if let Err(error) = tx.send(event).await {
        tracing::warn!(cli = bin, %error, "Warm CLI stream receiver dropped");
    }
}

async fn spawn_worker(bin: &str, req: &StreamRunRequest, key: WarmKey) -> Result<WarmWorker, String> {
    let mut cmd = build_tokio_cli_command(bin)
        .ok_or_else(|| format!("VectoCode could not find the '{bin}' CLI."))?;
    let files = connections::configure_warm_worker(&mut cmd, bin, req, &crate::db::home_dir())?;
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn '{bin}' CLI: {e}"))?;
    let pid = child.id().unwrap_or(0);
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| format!("No stdin pipe for '{bin}'"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("No stdout pipe for '{bin}'"))?;
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    if let Some(mut stderr) = child.stderr.take() {
        let buf_c = Arc::clone(&stderr_buf);
        tokio::spawn(async move {
            let mut chunk = [0u8; 512];
            while let Ok(n) = stderr.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                let mut guard = buf_c.lock().unwrap_or_else(|e| e.into_inner());
                let rem = MAX_STDERR_BYTES.saturating_sub(guard.len());
                if rem > 0 {
                    guard.extend_from_slice(&chunk[..n.min(rem)]);
                }
            }
        });
    }
    Ok(WarmWorker {
        key,
        child,
        pid,
        stdin,
        lines: BufReader::new(stdout).lines(),
        stderr_buf,
        _files: files,
        last_used: tokio::time::Instant::now(),
    })
}

pub(super) fn format_turn_ndjson(bin: &str, prompt: &str) -> Vec<u8> {
    let payload = if bin == "claude" {
        json!({
            "type": "user",
            "message": {
                "role": "user",
                "content": [{ "type": "text", "text": prompt }]
            }
        })
    } else {
        json!({
            "event": "user",
            "message": {
                "role": "user",
                "content": prompt
            }
        })
    };
    let mut bytes = payload.to_string().into_bytes();
    bytes.push(b'\n');
    bytes
}

fn is_turn_terminal(bin: &str, v: &Value) -> bool {
    if bin == "claude" {
        v["type"].as_str() == Some("result")
    } else {
        v["event"].as_str() == Some("result")
    }
}

pub(super) enum WarmOutcome {
    Handled,
    Fallback,
}

/// Attempts to execute a streaming turn through a warm persistent CLI worker (`claude` or `agy`).
/// Propagates fatal CLI protocol/flag/auth/rate-limit errors directly without triggering a
/// doomed cold double-spawn. Returns `WarmOutcome::Fallback` ONLY for transient warm-stream
/// startup/EOF failures when no user-visible output or fatal error was emitted yet.
pub(super) async fn try_run_warm_turn(
    bin: &str,
    req: &StreamRunRequest,
    masker: &SecretMasker,
    tx: &mpsc::Sender<StreamEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
) -> WarmOutcome {
    let Some(thread_id) = req
        .thread_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return WarmOutcome::Fallback;
    };
    if !matches!(bin, "claude" | "agy") {
        return WarmOutcome::Fallback;
    }
    if *cancel_rx.borrow() {
        return WarmOutcome::Handled;
    }

    let key = WarmKey::from_req(bin, req);
    let mut worker = match take_worker(thread_id, &key) {
        Some(w) => {
            w.stderr_buf.lock().unwrap_or_else(|e| e.into_inner()).clear();
            w
        }
        None => match spawn_worker(bin, req, key.clone()).await {
            Ok(w) => w,
            Err(spawn_err) => {
                let classified = CliFailureClassifier::classify_error_text(bin, &spawn_err, masker);
                if classified.fatal_no_fallback {
                    send_event(tx, bin, StreamEvent::Error(classified.message)).await;
                    return WarmOutcome::Handled;
                }
                tracing::warn!(cli = bin, error = %masker.mask(&spawn_err), "Warm CLI spawn failed; falling back to one-shot");
                return WarmOutcome::Fallback;
            }
        },
    };

    if worker.pid != 0 {
        send_event(tx, bin, StreamEvent::ProcessStarted(worker.pid)).await;
    }

    let turn_bytes = format_turn_ndjson(bin, &req.base.prompt);
    let written = tokio::select! {
        biased;
        _ = cancel_rx.changed() => {
            terminate_worker(bin, &mut worker).await;
            return WarmOutcome::Handled;
        }
        res = tokio::time::timeout(Duration::from_secs(15), async {
            worker.stdin.write_all(&turn_bytes).await?;
            worker.stdin.flush().await
        }) => matches!(res, Ok(Ok(()))),
    };

    if !written {
        let stderr_raw = log_warm_stderr(bin, &worker.stderr_buf, masker, "stdin_write_failed");
        terminate_worker(bin, &mut worker).await;
        let classified = CliFailureClassifier::classify(
            bin,
            None,
            &stderr_raw,
            "",
            req.base.connections.as_ref().ok(),
            masker,
        );
        if classified.fatal_no_fallback {
            send_event(tx, bin, StreamEvent::Error(classified.message)).await;
            return WarmOutcome::Handled;
        }
        return WarmOutcome::Fallback;
    }

    let mut emitted_delta = false;
    let mut full_text = String::new();
    let mut tokens_est: i64 = 0;
    let mut parsed_events = Vec::new();
    let mut saw_error = false;
    let mut fatal_error = false;
    let mut completed_turn = false;
    let mut emitted_any = false;
    let mut observed_session: Option<String> = None;
    let first_event_deadline = tokio::time::sleep(Duration::from_secs(FIRST_EVENT_TIMEOUT_SECS));
    tokio::pin!(first_event_deadline);

    loop {
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    terminate_worker(bin, &mut worker).await;
                    return WarmOutcome::Handled;
                }
            }
            _ = &mut first_event_deadline, if !emitted_any => {
                let _ = log_warm_stderr(bin, &worker.stderr_buf, masker, "first_event_timeout");
                terminate_worker(bin, &mut worker).await;
                return WarmOutcome::Fallback;
            }
            line_res = worker.lines.next_line() => {
                match line_res {
                    Ok(Some(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
                            parsed_events.clear();
                            match bin {
                                "claude" => parse_claude_ndjson_line(&v, &mut emitted_delta, &mut parsed_events),
                                "agy" => parse_agy_ndjson_line(&v, &mut emitted_delta, &mut parsed_events),
                                _ => {}
                            }
                            for ev in parsed_events.drain(..) {
                                match ev {
                                    StreamEvent::Delta(d) => {
                                        emitted_any = true;
                                        let safe = masker.mask(&d);
                                        full_text.push_str(&safe);
                                        send_event(tx, bin, StreamEvent::Delta(safe)).await;
                                    }
                                    StreamEvent::Thinking(t) => {
                                        emitted_any = true;
                                        send_event(tx, bin, StreamEvent::Thinking(masker.mask(&t))).await;
                                    }
                                    StreamEvent::Tool { name, detail, status } => {
                                        emitted_any = true;
                                        send_event(
                                            tx,
                                            bin,
                                            StreamEvent::Tool {
                                                name,
                                                detail: masker.mask(&detail),
                                                status,
                                            },
                                        )
                                        .await;
                                    }
                                    StreamEvent::Session(sid) => {
                                        observed_session = Some(sid.clone());
                                        send_event(tx, bin, StreamEvent::Session(sid)).await;
                                    }
                                    StreamEvent::Usage { input_tokens, output_tokens } => {
                                        tokens_est = (input_tokens + output_tokens) as i64;
                                        send_event(
                                            tx,
                                            bin,
                                            StreamEvent::Usage {
                                                input_tokens,
                                                output_tokens,
                                            },
                                        )
                                        .await;
                                    }
                                    StreamEvent::Error(e) => {
                                        saw_error = true;
                                        let classified = CliFailureClassifier::classify_error_text(bin, &e, masker);
                                        if classified.fatal_no_fallback {
                                            fatal_error = true;
                                            emitted_any = true;
                                            send_event(tx, bin, StreamEvent::Error(classified.message)).await;
                                        } else if !emitted_any {
                                            break;
                                        } else {
                                            emitted_any = true;
                                            send_event(tx, bin, StreamEvent::Error(masker.mask(&e))).await;
                                        }
                                    }
                                    other => {
                                        send_event(tx, bin, other).await;
                                    }
                                }
                            }
                            if saw_error && !emitted_any && !fatal_error {
                                break;
                            }
                            if is_turn_terminal(bin, &v) {
                                completed_turn = true;
                                break;
                            }
                        }
                    }
                    Ok(None) | Err(_) => break,
                }
            }
        }
    }

    if saw_error {
        let stderr_raw = log_warm_stderr(bin, &worker.stderr_buf, masker, "cli_error");
        terminate_worker(bin, &mut worker).await;
        if !emitted_any && !fatal_error {
            let classified = CliFailureClassifier::classify(
                bin,
                None,
                &stderr_raw,
                "",
                req.base.connections.as_ref().ok(),
                masker,
            );
            if classified.fatal_no_fallback {
                send_event(tx, bin, StreamEvent::Error(classified.message)).await;
                return WarmOutcome::Handled;
            }
            return WarmOutcome::Fallback;
        }
        return WarmOutcome::Handled;
    }

    if !completed_turn || full_text.trim().is_empty() {
        let stderr_raw = log_warm_stderr(bin, &worker.stderr_buf, masker, "incomplete_or_empty");
        let exit_code = worker.child.try_wait().ok().flatten().and_then(|s| s.code());
        terminate_worker(bin, &mut worker).await;
        let classified = CliFailureClassifier::classify(
            bin,
            exit_code,
            &stderr_raw,
            &full_text,
            req.base.connections.as_ref().ok(),
            masker,
        );
        if classified.fatal_no_fallback {
            send_event(tx, bin, StreamEvent::Error(classified.message)).await;
            return WarmOutcome::Handled;
        }
        if !emitted_any {
            return WarmOutcome::Fallback;
        }
        send_event(tx, bin, StreamEvent::Error(classified.message)).await;
        return WarmOutcome::Handled;
    }

    if let Some(sid) = observed_session {
        worker.key.session_id = Some(sid);
    }
    if tokens_est == 0 {
        tokens_est = ((req.base.prompt.len() + full_text.len()) / 4).max(24) as i64;
    }
    park_worker(thread_id.to_string(), worker);
    send_event(
        tx,
        bin,
        StreamEvent::Done {
            final_text: full_text,
            tokens_estimate: tokens_est,
        },
    )
    .await;
    WarmOutcome::Handled
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::AdapterRunRequest;

    #[test]
    fn turn_ndjson_formats_match_claude_and_agy_wire_protocols() {
        let claude: Value =
            serde_json::from_slice(&format_turn_ndjson("claude", "hello")).unwrap();
        assert_eq!(claude["type"], "user");
        assert_eq!(claude["message"]["content"][0]["text"], "hello");

        let agy: Value = serde_json::from_slice(&format_turn_ndjson("agy", "hello")).unwrap();
        assert_eq!(agy["event"], "user");
        assert_eq!(agy["message"]["role"], "user");
        assert_eq!(agy["message"]["content"], "hello");
        assert!(is_turn_terminal("claude", &json!({"type": "result"})));
        assert!(is_turn_terminal("agy", &json!({"event": "result"})));
    }

    #[test]
    fn warm_key_includes_session_id_and_classifier_blocks_fatal_double_spawn() {
        let make_req = |sid: Option<&str>| StreamRunRequest {
            base: AdapterRunRequest {
                provider: "claude".into(),
                model: "claude-sonnet-4-6".into(),
                effort: "medium".into(),
                gear: "Quick".into(),
                shield_mode: "Balanced".into(),
                prompt: "Hello".into(),
                cwd: std::env::temp_dir(),
                connections: Ok(Default::default()),
                env_vars: vec![],
            },
            session_id: sid.map(str::to_string),
            state_dir: std::env::temp_dir(),
            local_endpoint_url: None,
            system_prompt: None,
            thread_id: Some("thr-key".into()),
        };

        let k_none = WarmKey::from_req("claude", &make_req(None));
        let k_one = WarmKey::from_req("claude", &make_req(Some("sess-1")));
        let k_two = WarmKey::from_req("claude", &make_req(Some("sess-2")));
        assert_ne!(k_none, k_one);
        assert_ne!(k_one, k_two);
        assert_eq!(k_one.session_id.as_deref(), Some("sess-1"));

        // Fatal flag conflict and auth expiration must NOT trigger a cold fallback double-spawn.
        let masker = SecretMasker::new();
        assert!(
            CliFailureClassifier::classify_error_text(
                "agy",
                "Error: --settings: unknown setting \"mcpServers\"",
                &masker
            )
            .fatal_no_fallback
        );
        assert!(
            CliFailureClassifier::classify_error_text(
                "claude",
                "Failed to authenticate OAuth token",
                &masker
            )
            .fatal_no_fallback
        );
    }
}
