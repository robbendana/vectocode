//! Managed persistent localhost preview servers decoupled from per-turn `kill_on_drop` CLI tasks.
use crate::db::now_ms;
use crate::workbench_atlas::redact_high_entropy;
use chrono::{DateTime, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};

const MAX_LOG_LINES: usize = 80;
const MAX_LINE_CHARS: usize = 400;

static ANSI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]").unwrap());

static LOCAL_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)(https?://(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\]):(\d{2,5})(?:/[^\s"'<>)\]]*)?)"#)
        .unwrap()
});

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewServerInfo {
    pub id: String,
    pub project_id: String,
    pub worktree: String,
    pub command: String,
    pub url: Option<String>,
    pub port: Option<u16>,
    pub pid: Option<u32>,
    pub status: String,
    pub started_at: String,
    pub logs_tail: Vec<String>,
}

struct EntryState {
    id: String,
    project_id: String,
    worktree: String,
    command: String,
    url: Option<String>,
    port: Option<u16>,
    pid: Option<u32>,
    status: String,
    started_ms: i64,
    logs: VecDeque<String>,
}

impl EntryState {
    fn snapshot(&self) -> PreviewServerInfo {
        PreviewServerInfo {
            id: self.id.clone(),
            project_id: self.project_id.clone(),
            worktree: self.worktree.clone(),
            command: self.command.clone(),
            url: self.url.clone(),
            port: self.port,
            pid: self.pid,
            status: self.status.clone(),
            started_at: DateTime::from_timestamp_millis(self.started_ms)
                .unwrap_or_else(Utc::now)
                .to_rfc3339(),
            logs_tail: self.logs.iter().cloned().collect(),
        }
    }

    fn push_log(&mut self, raw_line: &str) {
        let stripped = ANSI_RE.replace_all(raw_line, "");
        let safe = redact_high_entropy(stripped.trim_end_matches(['\r', '\n']));
        if let Some((url, port)) = detect_local_url(&safe) {
            self.url = Some(url);
            self.port = Some(port);
            if self.status == "starting" {
                self.status = "running".to_string();
            }
        }
        let line: String = safe.chars().take(MAX_LINE_CHARS).collect();
        if self.logs.len() >= MAX_LOG_LINES {
            self.logs.pop_front();
        }
        self.logs.push_back(line);
    }
}

struct ManagedEntry {
    state: Arc<Mutex<EntryState>>,
    child: Mutex<Option<Child>>,
}

impl ManagedEntry {
    fn refresh_exit_state(&self) {
        let mut child_guard = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let exited = match child_guard.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(status)) => Some(status.success()),
                Ok(None) => None,
                Err(error) => {
                    tracing::warn!(%error, "Could not poll managed preview server status.");
                    None
                }
            },
            None => None,
        };
        if let Some(success) = exited {
            *child_guard = None;
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.pid = None;
            if st.status != "stopped" {
                st.status = if success {
                    "stopped".to_string()
                } else {
                    "failed".to_string()
                };
            }
        }
    }

    fn kill_process_tree(&self) {
        let mut child_guard = self.child.lock().unwrap_or_else(|e| e.into_inner());
        let pid_opt = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.status = "stopped".to_string();
            st.pid.take()
        };
        if let Some(pid) = pid_opt {
            terminate_pid_tree(pid);
        }
        if let Some(mut child) = child_guard.take() {
            let child_pid = child.id();
            if pid_opt != Some(child_pid) {
                terminate_pid_tree(child_pid);
            }
            if let Err(error) = child.kill() {
                if error.kind() != std::io::ErrorKind::InvalidInput {
                    tracing::debug!(%error, pid = child_pid, "Preview server child already exited during kill.");
                }
            }
            if let Err(error) = child.wait() {
                tracing::warn!(%error, pid = child_pid, "Could not reap stopped preview server child.");
            }
        }
    }
}

struct PreviewServerManagerInner {
    entries: Mutex<HashMap<String, Arc<ManagedEntry>>>,
}

impl PreviewServerManagerInner {
    fn stop_all_inner(&self) {
        let drained: Vec<Arc<ManagedEntry>> = self
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .map(|(_, entry)| entry)
            .collect();
        for entry in drained {
            entry.kill_process_tree();
        }
    }
}

impl Drop for PreviewServerManagerInner {
    fn drop(&mut self) {
        self.stop_all_inner();
    }
}

/// Manages detached localhost preview server processes that outlive individual AI turns.
#[derive(Clone)]
pub struct PreviewServerManager {
    inner: Arc<PreviewServerManagerInner>,
}

impl Default for PreviewServerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewServerManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(PreviewServerManagerInner {
                entries: Mutex::new(HashMap::new()),
            }),
        }
    }

    pub fn start(
        &self,
        project_id: &str,
        worktree: &str,
        cwd: &Path,
        command: &str,
        port_hint: Option<u16>,
    ) -> Result<PreviewServerInfo, String> {
        let cmd_text = command.trim();
        if cmd_text.is_empty() {
            return Err("Preview server command cannot be empty.".into());
        }
        if !cwd.is_dir() {
            return Err(format!(
                "Preview server folder does not exist: {}",
                cwd.display()
            ));
        }

        let pid_label = if project_id.trim().is_empty() {
            "default".to_string()
        } else {
            project_id.trim().to_string()
        };
        let wt_label = if worktree.trim().is_empty() {
            "main".to_string()
        } else {
            worktree.trim().to_string()
        };

        let mut cmd = build_detached_shell_command(cmd_text, cwd);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Could not start preview server: {e}"))?;
        let child_pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let id = format!("prev_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let started_ms = now_ms();
        let initial_url = port_hint.map(|port| format!("http://127.0.0.1:{port}"));
        let initial_status = if port_hint.is_some() {
            "running".to_string()
        } else {
            "starting".to_string()
        };

        let state = Arc::new(Mutex::new(EntryState {
            id: id.clone(),
            project_id: pid_label,
            worktree: wt_label,
            command: cmd_text.to_string(),
            url: initial_url,
            port: port_hint,
            pid: Some(child_pid),
            status: initial_status,
            started_ms,
            logs: VecDeque::with_capacity(MAX_LOG_LINES),
        }));

        if let Some(out) = stdout {
            spawn_log_reader(out, state.clone());
        }
        if let Some(err) = stderr {
            spawn_log_reader(err, state.clone());
        }

        let snapshot = state.lock().unwrap_or_else(|e| e.into_inner()).snapshot();
        let entry = Arc::new(ManagedEntry {
            state,
            child: Mutex::new(Some(child)),
        });

        self.inner
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, entry);

        Ok(snapshot)
    }

    pub fn list(&self, project_id: Option<&str>) -> Vec<PreviewServerInfo> {
        let filter = project_id.map(str::trim).filter(|s| !s.is_empty());
        let entries: Vec<Arc<ManagedEntry>> = self
            .inner
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        let mut out = Vec::new();
        for entry in entries {
            entry.refresh_exit_state();
            let snap = entry.state.lock().unwrap_or_else(|e| e.into_inner()).snapshot();
            if filter.is_none_or(|pid| snap.project_id == pid) {
                out.push(snap);
            }
        }
        out.sort_by(|a, b| b.started_at.cmp(&a.started_at).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn get(&self, id: &str) -> Option<PreviewServerInfo> {
        let entry = self
            .inner
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
            .cloned()?;
        entry.refresh_exit_state();
        Some(entry.state.lock().unwrap_or_else(|e| e.into_inner()).snapshot())
    }

    pub fn stop(&self, id: &str) -> Result<bool, String> {
        let removed = self
            .inner
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        let Some(entry) = removed else {
            return Ok(false);
        };
        entry.kill_process_tree();
        Ok(true)
    }

    pub fn stop_all(&self) {
        self.inner.stop_all_inner();
    }
}

fn spawn_log_reader<R: std::io::Read + Send + 'static>(reader: R, state: Arc<Mutex<EntryState>>) {
    std::thread::spawn(move || {
        let mut buf = BufReader::new(reader);
        let mut line = String::new();
        loop {
            line.clear();
            match buf.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                    st.push_log(&line);
                }
                Err(error) => {
                    tracing::debug!(%error, "Preview server log stream closed.");
                    break;
                }
            }
        }
    });
}

pub(crate) fn detect_local_url(line: &str) -> Option<(String, u16)> {
    let caps = LOCAL_URL_RE.captures(line)?;
    let raw_url = caps.get(1)?.as_str().trim_end_matches(['.', ',', ';']);
    let port: u16 = caps.get(2)?.as_str().parse().ok()?;
    let normalized = raw_url
        .replace("://0.0.0.0:", "://127.0.0.1:")
        .replace("://[::1]:", "://127.0.0.1:");
    Some((normalized, port))
}

fn build_detached_shell_command(command: &str, cwd: &Path) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/C", command])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", command])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }
}

fn terminate_pid_tree(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        match Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status()
        {
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%error, pid, "Could not run taskkill for managed preview server.");
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}
