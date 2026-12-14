//! Provider adapter facade: streaming & one-shot execution across native BYOA
//! CLIs (`claude`, `agy`, `codex`), local OpenAI-compatible SSE endpoints, and
//! deterministic test mode. Heavy domains live in focused submodules:
//! - [`catalog`]: provider discovery, model metadata, budgets, `/doctor`
//! - [`cli_spec`]: typed CLI invocation builders enforcing flag invariants
//! - [`connections`]: scoped MCP config isolation & abandoned-profile cleanup
//! - [`error_classifier`]: secret-masked honest failure classification
//! - [`images`]: single-turn approved image frame transport
//! - [`ndjson`]: Claude / Antigravity / Codex / OpenAI SSE stream parsers
//! - [`warm_pool`]: `(thread_id, session_id)` persistent CLI worker pool
//! - [`windows_shim`]: PATH lookup, `.cmd` unwrapping, process-tree cleanup
mod catalog;
pub mod cli_spec;
mod connections;
pub mod error_classifier;
pub mod images;
mod local_sse;
pub mod ndjson;
mod warm_pool;
pub mod windows_shim;

pub use catalog::{
    DoctorCheck, DoctorReport, LocalEndpointInfo, ModelBudget, OrchestratorPresetInfo,
    ProviderModel, ProviderStatus, ProvidersSnapshot, build_external_model, build_local_model,
    can_request_plan, default_model_for_provider, detect_local_endpoints, infer_billing_kind,
    infer_upstream_vendor, is_agy_orchestrator_model, is_safe_local_endpoint_url, list_providers,
    model_budget, model_budget_for, model_context_window, parse_agy_models_output,
    parse_codex_configured_model, parse_codex_models_cache, ram_fit_recommendation, run_doctor,
    strip_provider_prefix, subscription_pool,
};
pub(crate) use catalog::is_safe_model_arg;
pub use connections::{launch_access, prepare_agy_home};
pub use error_classifier::{CliFailure, CliFailureClassifier, CliFailureKind};
pub use ndjson::{
    parse_agy_ndjson_line, parse_claude_ndjson_line, parse_codex_ndjson_line, parse_openai_sse_line,
};
pub use warm_pool::evict_thread as evict_warm_worker;
pub use windows_shim::{
    STRIPPED_ENV, build_tokio_cli_command, kill_process_tree_by_pid,
    kill_process_tree_by_pid_async, no_window_std, no_window_tokio, resolve_bin_path, strip_env,
    strip_std_env, vectocode_api_url, which_bin,
};

use crate::vault::SecretMasker;
use serde_json::Value;
use std::path::PathBuf;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch};

pub fn is_test_adapter_mode() -> bool {
    #[cfg(test)]
    if let Some(enabled) = TEST_ADAPTER_OVERRIDE.get() {
        return enabled;
    }
    std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() == Some("1")
}

#[cfg(test)]
thread_local! {
    static TEST_ADAPTER_OVERRIDE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Override the adapter mode for a unit test and its current-thread Tokio runtime.
#[cfg(test)]
pub(crate) fn override_test_adapter_mode(enabled: bool) -> impl Drop {
    struct Restore {
        previous: Option<bool>,
        same_thread: std::marker::PhantomData<std::rc::Rc<()>>,
    }

    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_ADAPTER_OVERRIDE.set(self.previous);
        }
    }

    Restore {
        previous: TEST_ADAPTER_OVERRIDE.replace(Some(enabled)),
        same_thread: std::marker::PhantomData,
    }
}

#[derive(Debug, Clone)]
pub struct AdapterRunRequest {
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub gear: String,
    pub shield_mode: String,
    pub prompt: String,
    pub cwd: PathBuf,
    pub connections: Result<crate::connector_grants::Access, String>,
    pub env_vars: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct StreamRunRequest {
    pub base: AdapterRunRequest,
    pub session_id: Option<String>,
    pub state_dir: PathBuf,
    pub local_endpoint_url: Option<String>,
    pub system_prompt: Option<String>,
    pub thread_id: Option<String>,
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    ProcessStarted(u32),
    Delta(String),
    Thinking(String),
    Tool {
        name: String,
        detail: String,
        status: String,
    },
    Session(String),
    Usage {
        input_tokens: u64,
        output_tokens: u64,
    },
    RateLimit(crate::quota::ParsedPlanUsage),
    Error(String),
    Done {
        final_text: String,
        tokens_estimate: i64,
    },
}

#[derive(Debug, Clone)]
pub struct AdapterRunResponse {
    pub text: String,
    pub tokens_estimate: i64,
    pub provider: String,
    pub model: String,
}

pub(super) async fn emit_stream_event(
    tx: &mpsc::Sender<StreamEvent>,
    context: &str,
    event: StreamEvent,
) {
    if let Err(error) = tx.send(event).await {
        tracing::warn!(context, %error, "Adapter stream receiver closed before delivery");
    }
}

async fn stop_child(bin: &str, pid: u32, child: &mut tokio::process::Child) {
    if pid != 0 {
        kill_process_tree_by_pid_async(pid).await;
    }
    if let Err(error) = child.kill().await
        && error.kind() != std::io::ErrorKind::InvalidInput
    {
        tracing::warn!(cli = bin, pid, %error, "Could not kill provider CLI child");
    }
    if tokio::time::timeout(Duration::from_secs(2), child.wait())
        .await
        .is_err()
    {
        tracing::warn!(cli = bin, pid, "Provider CLI child did not exit within 2s");
    }
}

async fn run_test_adapter_stream(
    base: &AdapterRunRequest,
    masker: &SecretMasker,
    tx: &mpsc::Sender<StreamEvent>,
    cancel_rx: &mut watch::Receiver<bool>,
) {
    let masked_prompt = masker.mask(&base.prompt);
    emit_stream_event(
        tx,
        "test-adapter",
        StreamEvent::Tool {
            name: "read_file".into(),
            detail: "workspace".into(),
            status: "running".into(),
        },
    )
    .await;
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_millis(18)) => {}
        _ = cancel_rx.changed() => {
            if *cancel_rx.borrow() { return; }
        }
    }
    emit_stream_event(
        tx,
        "test-adapter",
        StreamEvent::Tool {
            name: "read_file".into(),
            detail: "workspace".into(),
            status: "done".into(),
        },
    )
    .await;

    let chunks = match base.gear.as_str() {
        "VectoFlow" => vec![
            format!("[VectoFlow | {} | {}] ", base.model, base.shield_mode),
            "Planner reviewed workspace and handed off to Executor. ".to_string(),
            "Scoped edits verified safely. ".to_string(),
            format!("Prompt: {masked_prompt}"),
        ],
        "VectoHive" => vec![
            format!("[VectoHive | {} | {}] ", base.model, base.shield_mode),
            "Worker completed isolated worktree slice. ".to_string(),
            format!("Task: {masked_prompt}"),
        ],
        _ => vec![
            format!("[Quick | {} | {}] ", base.model, base.shield_mode),
            "Streaming response ready. ".to_string(),
            "Verified workspace context. ".to_string(),
            format!("Prompt: {masked_prompt}"),
        ],
    };

    let mut full = String::new();
    for ch in chunks {
        if *cancel_rx.borrow() {
            return;
        }
        let safe_ch = masker.mask(&ch);
        full.push_str(&safe_ch);
        emit_stream_event(tx, "test-adapter", StreamEvent::Delta(safe_ch)).await;
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(18)) => {}
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() { return; }
            }
        }
    }
    let tokens = ((base.prompt.len() + full.len()) / 4).max(32) as i64;
    emit_stream_event(
        tx,
        "test-adapter",
        StreamEvent::Done {
            final_text: full,
            tokens_estimate: tokens,
        },
    )
    .await;
}

/// Real async line-by-line streaming adapter engine supporting `claude`, `agy`, `codex`,
/// local OpenAI-compatible SSE, and deterministic multi-chunk `VECTOCODE_TEST_ADAPTER=1`.
/// Respects cancellation via `cancel_rx` (kills child process immediately) and masks every chunk.
pub async fn run_prompt_stream(
    req: StreamRunRequest,
    masker: SecretMasker,
    tx: mpsc::Sender<StreamEvent>,
    cancel_rx: watch::Receiver<bool>,
) {
    run_prompt_stream_with_images(req, masker, tx, cancel_rx, None).await;
}

pub(crate) async fn run_prompt_stream_with_images(
    mut req: StreamRunRequest,
    masker: SecretMasker,
    tx: mpsc::Sender<StreamEvent>,
    mut cancel_rx: watch::Receiver<bool>,
    frames: Option<images::ApprovedFrames>,
) {
    if *cancel_rx.borrow() {
        return;
    }
    if let Some(f) = &frames {
        if let Err(error) = f.recheck(&req).await {
            emit_stream_event(&tx, "images", StreamEvent::Error(error)).await;
            return;
        }
        if *cancel_rx.borrow() {
            return;
        }
        req.base.prompt.push_str("\n\n");
        req.base.prompt.push_str(&f.description());
    }
    let base = &req.base;
    if let Err(error) = &base.connections {
        emit_stream_event(&tx, "connections", StreamEvent::Error(masker.mask(error))).await;
        return;
    }
    if is_test_adapter_mode() {
        run_test_adapter_stream(base, &masker, &tx, &mut cancel_rx).await;
        return;
    }
    if base.provider == "local"
        || base.model.starts_with("ollama:")
        || base.model.starts_with("local:")
    {
        local_sse::run_local_sse_stream(&req, frames.as_ref(), &masker, &tx, &mut cancel_rx).await;
        return;
    }

    // Native BYOA CLI NDJSON streaming (`claude`, `agy`, `codex`)
    let bin = match base.provider.as_str() {
        "agy" | "antigravity" => "agy",
        "codex" => "codex",
        "claude" => "claude",
        _ => {
            let safe_prov: String = base.provider.chars().take(48).collect();
            emit_stream_event(
                &tx,
                "provider",
                StreamEvent::Error(format!(
                    "Unsupported coding provider '{safe_prov}'. Choose a connected model or check Settings → AI Plans & Usage."
                )),
            )
            .await;
            return;
        }
    };

    if frames.is_none()
        && req.thread_id.is_some()
        && matches!(bin, "claude" | "agy")
        && matches!(
            warm_pool::try_run_warm_turn(bin, &req, &masker, &tx, &mut cancel_rx).await,
            warm_pool::WarmOutcome::Handled
        )
    {
        return;
    }

    let Some(mut cmd) = build_tokio_cli_command(bin) else {
        emit_stream_event(
            &tx,
            bin,
            StreamEvent::Error(format!(
                "VectoCode could not find the '{bin}' CLI. Install it or choose another provider."
            )),
        )
        .await;
        return;
    };

    let _files = match connections::configure_with_images(
        &mut cmd,
        bin,
        &req,
        &crate::db::home_dir(),
        frames.as_ref(),
    ) {
        Ok(files) => files,
        Err(error) => {
            emit_stream_event(&tx, bin, StreamEvent::Error(masker.mask(&error))).await;
            return;
        }
    };
    if *cancel_rx.borrow() {
        return;
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let failure = CliFailureClassifier::classify_error_text(bin, &e.to_string(), &masker);
            emit_stream_event(&tx, bin, StreamEvent::Error(failure.message)).await;
            return;
        }
    };

    let child_pid = child.id().unwrap_or(0);
    if child_pid != 0 {
        emit_stream_event(&tx, bin, StreamEvent::ProcessStarted(child_pid)).await;
    }
    let stderr_task = child.stderr.take().map(|mut stderr| {
        tokio::spawn(async move {
            let mut captured = Vec::new();
            if let Err(error) = (&mut stderr).take(4096).read_to_end(&mut captured).await {
                tracing::warn!(%error, "Error reading provider CLI stderr");
            }
            if let Err(error) = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await {
                tracing::warn!(%error, "Error draining remaining provider CLI stderr");
            }
            captured
        })
    });
    if let Some(mut stdin) = child.stdin.take() {
        let selected = frames
            .as_ref()
            .filter(|_| bin == "claude")
            .map(|f| f.claude_stdin(&base.prompt));
        let agy_ndjson = (bin == "agy" && connections::agy_uses_stream_stdin(&base.prompt))
            .then(|| warm_pool::format_turn_ndjson("agy", &base.prompt));
        let input = selected
            .as_deref()
            .or(agy_ndjson.as_deref())
            .unwrap_or(base.prompt.as_bytes());
        let written = tokio::select! {
            biased;
            _ = cancel_rx.changed() => false,
            result = tokio::time::timeout(Duration::from_secs(15), stdin.write_all(input)) => matches!(result, Ok(Ok(()))),
        };
        if !written {
            stop_child(bin, child_pid, &mut child).await;
            emit_stream_event(
                &tx,
                bin,
                StreamEvent::Error(
                    if selected.is_some() {
                        "Claude could not receive the selected images. No text-only retry was made."
                    } else {
                        "The provider could not receive the full prompt. No partial retry was made."
                    }
                    .into(),
                ),
            )
            .await;
            return;
        }
    }
    let Some(stdout) = child.stdout.take() else {
        stop_child(bin, child_pid, &mut child).await;
        emit_stream_event(&tx, bin, StreamEvent::Error(format!("No stdout pipe from '{bin}'")))
            .await;
        return;
    };
    let mut lines = BufReader::new(stdout).lines();
    let mut emitted_delta = false;
    let mut full_text = String::new();
    let mut tokens_est: i64 = 0;
    let mut parsed_events = Vec::new();
    let mut saw_error = false;

    loop {
        tokio::select! {
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() {
                    stop_child(bin, child_pid, &mut child).await;
                    return;
                }
            }
            line_res = lines.next_line() => {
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
                                "codex" => parse_codex_ndjson_line(&v, &mut emitted_delta, &mut parsed_events),
                                _ => {}
                            }
                            for ev in parsed_events.drain(..) {
                                match ev {
                                    StreamEvent::Delta(d) => {
                                        let safe = masker.mask(&d);
                                        full_text.push_str(&safe);
                                        emit_stream_event(&tx, bin, StreamEvent::Delta(safe)).await;
                                    }
                                    StreamEvent::Thinking(t) => {
                                        emit_stream_event(&tx, bin, StreamEvent::Thinking(masker.mask(&t))).await;
                                    }
                                    StreamEvent::Tool { name, detail, status } => {
                                        emit_stream_event(&tx, bin, StreamEvent::Tool {
                                            name,
                                            detail: masker.mask(&detail),
                                            status,
                                        }).await;
                                    }
                                    StreamEvent::Usage { input_tokens, output_tokens } => {
                                        tokens_est = (input_tokens + output_tokens) as i64;
                                        emit_stream_event(&tx, bin, StreamEvent::Usage { input_tokens, output_tokens }).await;
                                    }
                                    StreamEvent::Error(e) => {
                                        saw_error = true;
                                        emit_stream_event(&tx, bin, StreamEvent::Error(masker.mask(&e))).await;
                                    }
                                    other => {
                                        emit_stream_event(&tx, bin, other).await;
                                    }
                                }
                            }
                        } else {
                            let safe = masker.mask(trimmed);
                            if !full_text.is_empty() {
                                full_text.push('\n');
                            }
                            full_text.push_str(&safe);
                            emit_stream_event(&tx, bin, StreamEvent::Delta(format!("{safe}\n"))).await;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(cli = bin, %error, "Error reading provider CLI stdout");
                        stop_child(bin, child_pid, &mut child).await;
                        emit_stream_event(
                            &tx,
                            bin,
                            StreamEvent::Error(format!(
                                "Could not read the complete response from the '{bin}' CLI."
                            )),
                        )
                        .await;
                        return;
                    }
                }
            }
        }
    }

    let status = child.wait().await;
    let captured_stderr = match stderr_task {
        Some(handle) => tokio::time::timeout(Duration::from_millis(250), handle)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default(),
        None => Vec::new(),
    };
    if saw_error {
        return;
    }
    let stderr_str = String::from_utf8_lossy(&captured_stderr);
    let exit_code = status.as_ref().ok().and_then(|s| s.code());
    if !status.as_ref().is_ok_and(|s| s.success()) {
        if !stderr_str.trim().is_empty() {
            let safe_stderr = masker.mask(stderr_str.trim());
            let truncated: String = safe_stderr.chars().take(600).collect();
            tracing::warn!(
                cli = bin,
                exit_code = ?exit_code,
                stderr = %truncated,
                "Provider CLI exited with non-zero status"
            );
        }
        let failure = CliFailureClassifier::classify(
            bin,
            exit_code,
            &stderr_str,
            &full_text,
            base.connections.as_ref().ok(),
            &masker,
        );
        emit_stream_event(&tx, bin, StreamEvent::Error(failure.message)).await;
        return;
    }
    if full_text.trim().is_empty() {
        let failure = CliFailureClassifier::classify(
            bin,
            Some(0),
            &stderr_str,
            "",
            base.connections.as_ref().ok(),
            &masker,
        );
        emit_stream_event(&tx, bin, StreamEvent::Error(failure.message)).await;
        return;
    }
    if tokens_est == 0 {
        tokens_est = ((base.prompt.len() + full_text.len()) / 4).max(24) as i64;
    }
    emit_stream_event(
        &tx,
        bin,
        StreamEvent::Done {
            final_text: full_text,
            tokens_estimate: tokens_est,
        },
    )
    .await;
}

/// Collect the same adapter events for a non-streaming HTTP client. Preserve
/// the deterministic test adapter and never manufacture a production reply.
pub async fn run_prompt(
    request: StreamRunRequest,
    masker: SecretMasker,
) -> Result<AdapterRunResponse, String> {
    let req = &request.base;
    if let Err(error) = &req.connections {
        return Err(masker.mask(error));
    }
    if is_test_adapter_mode() {
        let text = match req.gear.as_str() {
            "VectoFlow" => format!(
                "[VectoFlow | {} | {}] Planner reviewed request and handed off to Executor:\n1. Inspect active worktree\n2. Apply scoped changes safely\n3. Run verification checks\n\nPrompt received: {}",
                req.model, req.shield_mode, req.prompt
            ),
            "VectoHive" => format!(
                "[VectoHive | {} | {}] Simulated worker response.\n\nPrompt received: {}",
                req.model, req.shield_mode, req.prompt
            ),
            _ => format!(
                "[Quick | {} | {}] Completed single-pass response for: {}",
                req.model, req.shield_mode, req.prompt
            ),
        };
        let tokens = ((req.prompt.len() + text.len()) / 4).max(32) as i64;
        return Ok(AdapterRunResponse {
            text,
            tokens_estimate: tokens,
            provider: req.provider.clone(),
            model: req.model.clone(),
        });
    }

    let (tx, mut rx) = mpsc::channel(64);
    let (cancel, cancel_rx) = watch::channel(false);
    let provider = req.provider.clone();
    let model = req.model.clone();
    let collect = async {
        let mut reply = None;
        let mut error = None;
        while let Some(event) = rx.recv().await {
            match event {
                StreamEvent::Done {
                    final_text,
                    tokens_estimate,
                } => {
                    reply = Some(AdapterRunResponse {
                        text: final_text,
                        tokens_estimate,
                        provider: provider.clone(),
                        model: model.clone(),
                    });
                }
                StreamEvent::Error(reason) => error = Some(reason),
                _ => {}
            }
        }
        if let Some(reason) = error {
            return Err(reason);
        }
        reply.ok_or_else(|| "The provider stopped without completing its reply.".into())
    };
    let execute = run_prompt_stream(request, masker, tx, cancel_rx);
    let work = async { tokio::join!(execute, collect).1 };
    tokio::pin!(work);
    match tokio::time::timeout(Duration::from_secs(60), &mut work).await {
        Ok(result) => result,
        Err(_) => {
            if let Err(error) = cancel.send(true) {
                tracing::warn!(%error, "Cancel signal receiver dropped during 60s timeout");
            }
            if tokio::time::timeout(Duration::from_secs(3), &mut work)
                .await
                .is_err()
            {
                tracing::warn!("Timed-out provider run did not settle within 3s grace period");
            }
            Err("The provider did not complete the request within 60 seconds.".into())
        }
    }
}
