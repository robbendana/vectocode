use crate::git::{git_version, is_git_repo, link_or_copy_dir};
use crate::settings::{ResolvedSettings, detect_system_ram};
use crate::vault::{SecretMasker, SecretVault};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::{mpsc, watch};
use url::Url;

/// Environment variables stripped from every BYOA CLI invocation so subscription
/// CLIs never accidentally read conflicting vendor API keys or server credentials.
pub const STRIPPED_ENV: &[&str] = &[
    "CREDENTIALS_DIRECTORY",
    "VAULT_KEY_FILE",
    "AUTH_PASSWORD",
    "OP_SERVICE_ACCOUNT_TOKEN",
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "OPENROUTER_API_KEY",
    "DEEPSEEK_API_KEY",
    "GEMINI_API_KEY",
    "AGY_ADC_AUTH",
    "GOOGLE_GEMINI_BASE_URL",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_API_KEY",
    "GOOGLE_CLOUD_PROJECT",
    "CLOUDSDK_AUTH_CREDENTIAL_FILE_OVERRIDE",
];

pub fn strip_std_env(cmd: &mut Command) {
    for k in STRIPPED_ENV {
        cmd.env_remove(k);
    }
}

pub fn strip_env(cmd: &mut tokio::process::Command) {
    for k in STRIPPED_ENV {
        cmd.env_remove(k);
    }
}

/// Returns the VectoCode API URL injected into spawned CLI subprocesses.
pub fn vectocode_api_url() -> String {
    std::env::var("VECTOCODE_API_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:43127".into())
}

fn configure_tokio_cli_env(cmd: &mut tokio::process::Command, env_vars: &[(String, String)]) {
    strip_env(cmd);
    cmd.env("VECTOCODE_API_URL", vectocode_api_url());
    for (k, v) in env_vars {
        cmd.env(k, v);
    }
}

/// Suppresses extra Windows console windows (`conhost.exe`) when a GUI app spawns CLI subprocesses.
pub fn no_window_std(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Async sibling of [`no_window_std`] for `tokio::process::Command`.
pub fn no_window_tokio(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Terminates `pid` and all descendant processes (critical on Windows where `.cmd`
/// wrappers or Chromium spawn detached child trees).
pub fn kill_process_tree_by_pid(pid: u32) {
    if pid == 0 || pid == std::process::id() {
        return;
    }
    #[cfg(windows)]
    {
        let mut cmd = Command::new("taskkill");
        no_window_std(&mut cmd);
        let _ = cmd
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(unix)]
    {
        let mut sys = sysinfo::System::new();
        sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
        let root = sysinfo::Pid::from_u32(pid);
        let mut queue = vec![root];
        let mut to_kill = Vec::new();
        while let Some(cur) = queue.pop() {
            if to_kill.contains(&cur) {
                continue;
            }
            to_kill.push(cur);
            for (child_pid, proc_info) in sys.processes() {
                if proc_info.parent() == Some(cur) {
                    queue.push(*child_pid);
                }
            }
        }
        for target in to_kill.into_iter().rev() {
            if let Some(p) = sys.process(target) {
                p.kill();
            }
        }
    }
}

/// Async wrapper around [`kill_process_tree_by_pid`] that avoids blocking the Tokio runtime.
pub async fn kill_process_tree_by_pid_async(pid: u32) {
    if pid == 0 || pid == std::process::id() {
        return;
    }
    let _ = tokio::task::spawn_blocking(move || kill_process_tree_by_pid(pid)).await;
}

pub fn is_test_adapter_mode() -> bool {
    std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() == Some("1")
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModel {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderStatus {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub installed: bool,
    pub authenticated: bool,
    pub models: Vec<String>,
    pub model_items: Vec<ProviderModel>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalEndpointInfo {
    pub name: String,
    pub url: String,
    pub reachable: bool,
    pub models: Vec<String>,
    pub ram_recommendation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProvidersSnapshot {
    pub providers: Vec<ProviderStatus>,
    pub local_endpoints: Vec<LocalEndpointInfo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorCheck {
    pub id: String,
    pub label: String,
    pub status: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DoctorReport {
    pub ok: bool,
    pub checks: Vec<DoctorCheck>,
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
    pub strict_mcp: bool,
    pub inherit_cli: bool,
    pub env_vars: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub struct StreamRunRequest {
    pub base: AdapterRunRequest,
    pub session_id: Option<String>,
    pub state_dir: PathBuf,
    pub local_endpoint_url: Option<String>,
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Delta(String),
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

/// Checks if a URL is strictly localhost/loopback (SSRF guard for local model probing).
pub fn is_safe_local_endpoint_url(raw_url: &str) -> bool {
    let Ok(parsed) = Url::parse(raw_url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return ip.is_loopback();
    }
    false
}

/// Computes plain-English local model RAM fit recommendation from detected host RAM.
pub fn ram_fit_recommendation(total_ram_gb: f64) -> String {
    if total_ram_gb <= 18.0 {
        format!(
            "Up to 4B quantized models recommended on {:.0} GB RAM",
            total_ram_gb.round()
        )
    } else if total_ram_gb <= 34.0 {
        format!(
            "Up to 8B-14B quantized models fit cleanly on {:.0} GB RAM",
            total_ram_gb.round()
        )
    } else {
        format!(
            "Up to 32B+ quantized models supported on {:.0} GB RAM",
            total_ram_gb.round()
        )
    }
}

pub fn which_bin(bin: &str) -> bool {
    resolve_bin_path(bin).is_some()
}

/// Resolves a CLI binary on PATH in pure Rust (zero subprocess spawns, preferring `.exe` on Windows).
pub fn resolve_bin_path(bin: &str) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }

    let check_candidate = |p: &Path| -> bool {
        if !p.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Ok(meta) = std::fs::metadata(p) {
                return (meta.permissions().mode() & 0o111) != 0;
            }
            return false;
        }
        #[cfg(not(unix))]
        {
            true
        }
    };

    #[cfg(windows)]
    let resolve_in_dir = |dir: &Path, name: &str| -> Option<(u8, PathBuf)> {
        let raw = dir.join(name);
        if Path::new(name).extension().is_some() {
            return check_candidate(&raw).then(|| {
                let rank = match raw
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase())
                    .as_deref()
                {
                    Some("exe") => 0,
                    Some("cmd") | Some("bat") => 1,
                    _ => 2,
                };
                (rank, raw)
            });
        }
        let pathext = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
        let mut exts: Vec<String> = pathext
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect();
        // Prefer .exe cleanly over .cmd/.bat/.com shims
        exts.sort_by_key(|e| match e.as_str() {
            ".exe" => 0,
            ".cmd" => 1,
            ".bat" => 2,
            _ => 3,
        });
        for ext in exts {
            let candidate = dir.join(format!("{name}{ext}"));
            if check_candidate(&candidate) {
                let rank = match ext.as_str() {
                    ".exe" => 0,
                    ".cmd" | ".bat" => 1,
                    _ => 2,
                };
                return Some((rank, candidate));
            }
        }
        check_candidate(&raw).then_some((2, raw))
    };

    if trimmed.contains(['/', '\\']) {
        let p = Path::new(trimmed);
        #[cfg(windows)]
        {
            if let Some(parent) = p.parent()
                && let Some(fname) = p.file_name().and_then(|s| s.to_str())
            {
                return resolve_in_dir(parent, fname).map(|(_, out)| out);
            }
        }
        return check_candidate(p).then(|| p.to_path_buf());
    }

    let path_var = std::env::var_os("PATH")?;
    #[cfg(windows)]
    {
        let mut best: Option<(u8, PathBuf)> = None;
        for dir in std::env::split_paths(&path_var) {
            if let Some(found) = resolve_in_dir(&dir, trimmed) {
                if found.0 == 0 {
                    return Some(found.1);
                }
                if best.as_ref().is_none_or(|b| found.0 < b.0) {
                    best = Some(found);
                }
            }
        }
        best.map(|(_, out)| out)
    }
    #[cfg(not(windows))]
    {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(trimmed);
            if check_candidate(&candidate) {
                return Some(candidate);
            }
        }
        None
    }
}

pub fn build_tokio_cli_command(bin: &str) -> Option<tokio::process::Command> {
    let resolved = resolve_bin_path(bin)?;
    #[cfg(windows)]
    {
        let is_batch = resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_batch {
            let mut cmd = tokio::process::Command::new("cmd.exe");
            no_window_tokio(&mut cmd);
            cmd.kill_on_drop(true);
            cmd.arg("/C").arg(&resolved);
            return Some(cmd);
        }
    }
    let mut cmd = tokio::process::Command::new(resolved);
    no_window_tokio(&mut cmd);
    cmd.kill_on_drop(true);
    Some(cmd)
}

/// Removes a leading provider prefix (`agy:`, `antigravity:`, `codex:`, `claude:`, `local:`, `ollama:`)
/// while preserving inner model version/tag colons such as `qwen2.5-coder:7b`.
pub fn strip_provider_prefix(model: &str) -> &str {
    let m = model.trim();
    for prefix in [
        "agy:",
        "antigravity:",
        "codex:",
        "claude:",
        "local:",
        "ollama:",
    ] {
        if m.len() > prefix.len() && m[..prefix.len()].eq_ignore_ascii_case(prefix) {
            return m[prefix.len()..].trim();
        }
    }
    m
}

fn is_safe_model_arg(clean_model: &str) -> bool {
    !clean_model.is_empty()
        && !clean_model.starts_with('-')
        && !clean_model.chars().any(char::is_whitespace)
}

fn has_embedded_effort_suffix(clean_model: &str) -> bool {
    let lower = clean_model.to_ascii_lowercase();
    ["-none", "-low", "-medium", "-high", "-xhigh", "-max"]
        .iter()
        .any(|sfx| lower.ends_with(sfx))
}

fn apply_tokio_model_and_effort(
    cmd: &mut tokio::process::Command,
    bin: &str,
    model: &str,
    effort: &str,
) {
    let clean_model = strip_provider_prefix(model);
    let eff = effort.trim().to_ascii_lowercase();
    let valid_effort = matches!(eff.as_str(), "low" | "medium" | "high" | "xhigh" | "max");
    match bin {
        "claude" => {
            if is_safe_model_arg(clean_model) {
                cmd.args(["--model", clean_model]);
            }
            if valid_effort {
                cmd.args(["--effort", &eff]);
            }
        }
        "agy" => {
            if is_safe_model_arg(clean_model) {
                cmd.args(["--model", clean_model]);
            }
            if valid_effort && !has_embedded_effort_suffix(clean_model) {
                cmd.args(["--effort", &eff]);
            }
        }
        "codex" => {
            if is_safe_model_arg(clean_model) {
                cmd.args(["-m", clean_model]);
            }
        }
        _ => {}
    }
}

fn build_std_cli_command(bin: &str) -> Option<Command> {
    let resolved = resolve_bin_path(bin)?;
    #[cfg(windows)]
    {
        let is_batch = resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_batch {
            let mut cmd = Command::new("cmd.exe");
            no_window_std(&mut cmd);
            cmd.arg("/C").arg(&resolved);
            return Some(cmd);
        }
    }
    let mut cmd = Command::new(resolved);
    no_window_std(&mut cmd);
    Some(cmd)
}

fn push_unique_model(out: &mut Vec<ProviderModel>, id: String, label: String) {
    if id.is_empty() || out.iter().any(|m| m.id.eq_ignore_ascii_case(&id)) {
        return;
    }
    let clean_label = if label.trim().is_empty() {
        id.clone()
    } else {
        label.trim().to_string()
    };
    out.push(ProviderModel {
        id,
        label: clean_label,
    });
}

/// Parses `agy models` stdout (`<slug>\t<display>` rows) into `agy:<slug>` items.
pub fn parse_agy_models_output(raw: &str) -> Vec<ProviderModel> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
            continue;
        }
        if let Some((slug, display)) = trimmed.split_once('\t') {
            let slug = slug.trim();
            if is_safe_model_arg(slug) {
                push_unique_model(&mut out, format!("agy:{slug}"), display.trim().to_string());
            }
        } else if !trimmed.ends_with("...")
            && !trimmed.chars().any(char::is_whitespace)
            && (trimmed.contains('-') || trimmed.contains('_'))
            && is_safe_model_arg(trimmed)
        {
            push_unique_model(&mut out, format!("agy:{trimmed}"), trimmed.to_string());
        }
    }
    out
}

/// Extracts top-level `model = "..."` from non-secret `~/.codex/config.toml` before any `[section]`.
pub fn parse_codex_configured_model(toml_text: &str) -> Option<String> {
    for line in toml_text.lines() {
        let no_comment = line.split('#').next().unwrap_or("").trim();
        if no_comment.is_empty() {
            continue;
        }
        if no_comment.starts_with('[') {
            break;
        }
        if let Some((k, v)) = no_comment.split_once('=')
            && k.trim() == "model"
        {
            let unquoted = v.trim().trim_matches(|c| c == '"' || c == '\'').trim();
            if is_safe_model_arg(unquoted) {
                return Some(unquoted.to_string());
            }
        }
    }
    None
}

/// Parses `~/.codex/models_cache.json` (`models[]`) into `codex:<slug>` items, putting `preferred` first.
pub fn parse_codex_models_cache(raw: &str, preferred: Option<&str>) -> Vec<ProviderModel> {
    let mut out = Vec::new();
    let v: Value = match serde_json::from_str(raw) {
        Ok(v) => v,
        Err(_) => {
            if let Some(pref) = preferred.map(str::trim).filter(|s| is_safe_model_arg(s)) {
                push_unique_model(&mut out, format!("codex:{pref}"), pref.to_string());
            }
            return out;
        }
    };
    let entries = v["models"].as_array().cloned().unwrap_or_default();
    if let Some(pref) = preferred.map(str::trim).filter(|s| is_safe_model_arg(s)) {
        let label = entries
            .iter()
            .find(|e| e["slug"].as_str() == Some(pref))
            .and_then(|e| e["display_name"].as_str())
            .unwrap_or(pref)
            .to_string();
        push_unique_model(&mut out, format!("codex:{pref}"), label);
    }
    for e in entries {
        if e["visibility"].as_str() == Some("hide") {
            continue;
        }
        if let Some(slug) = e["slug"].as_str().map(str::trim)
            && is_safe_model_arg(slug)
        {
            let label = e["display_name"].as_str().unwrap_or(slug).to_string();
            push_unique_model(&mut out, format!("codex:{slug}"), label);
        }
    }
    out
}

/// Resolves the model's context window size in tokens.
pub fn model_context_window(model: &str) -> i64 {
    let low = model.trim().to_ascii_lowercase();
    let bare = strip_provider_prefix(&low).to_string();

    if low.contains("[1m]") || bare.contains("gemini") {
        return 1_000_000;
    }

    let codex_cache = crate::db::home_dir().join(".codex").join("models_cache.json");
    if let Ok(raw) = std::fs::read_to_string(codex_cache)
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
        && let Some(entries) = v["models"].as_array()
        && let Some(found) = entries
            .iter()
            .find(|e| e["slug"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(&bare)))
        && let Some(cw) = found["context_window"].as_i64().filter(|&n| n >= 8_000)
    {
        return cw;
    }

    if bare.contains("gpt-6.2-sol")
        || bare.contains("gpt-6.1-sol")
        || bare.contains("gpt-6.1-terra")
    {
        return 500_000;
    }
    if bare.starts_with("gpt-6") || bare.starts_with("gpt-5") || bare.starts_with("o3") || bare.starts_with("o4") {
        return 272_000;
    }
    200_000
}

fn format_claude_model_label(slug: &str) -> String {
    let lower = slug.to_ascii_lowercase();
    let base = lower.split('[').next().unwrap_or(&lower);
    let parts: Vec<&str> = base.split('-').filter(|p| !p.is_empty()).collect();
    if parts.first().copied() == Some("claude") && parts.len() >= 3 {
        let family = parts[1];
        let fam_cap = format!(
            "{}{}",
            family.chars().next().map(|c| c.to_ascii_uppercase()).unwrap_or('C'),
            &family[family.chars().next().map(|c| c.len_utf8()).unwrap_or(0)..]
        );
        let nums: Vec<&str> = parts[2..]
            .iter()
            .copied()
            .take_while(|p| p.chars().all(|c| c.is_ascii_digit()))
            .collect();
        if nums.len() == 2 && nums[0].len() == 1 && nums[1].len() == 1 {
            return format!("Claude {fam_cap} {}.{}", nums[0], nums[1]);
        }
        if !nums.is_empty() {
            return format!("Claude {fam_cap} {}", nums.join("."));
        }
    }
    slug.to_string()
}

fn discover_agy_models() -> (Vec<ProviderModel>, bool) {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<Option<(std::time::Instant, Vec<ProviderModel>, bool)>>,
    > = std::sync::OnceLock::new();
    let cell = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(g) = cell.lock()
        && let Some((ts, items, ok)) = g.as_ref()
    {
        let ttl = if *ok {
            Duration::from_secs(300)
        } else {
            Duration::from_secs(15)
        };
        if ts.elapsed() < ttl {
            return (items.clone(), *ok);
        }
    }

    let Some(mut cmd) = build_std_cli_command("agy") else {
        return (Vec::new(), false);
    };
    strip_std_env(&mut cmd);
    cmd.env("VECTOCODE_API_URL", vectocode_api_url());
    cmd.arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    let mut result = (Vec::new(), false);
    if let Ok(mut child) = cmd.spawn() {
        let stdout = child.stdout.take();
        let reader_h = std::thread::spawn(move || {
            let mut buf = String::new();
            if let Some(mut s) = stdout {
                let _ = std::io::Read::read_to_string(&mut s, &mut buf);
            }
            buf
        });
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        let success = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st.success(),
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(25));
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let raw = reader_h.join().unwrap_or_default();
        if success {
            let parsed = parse_agy_models_output(&raw);
            let ok = !parsed.is_empty();
            result = (parsed, ok);
        }
    }

    if let Ok(mut g) = cell.lock() {
        *g = Some((std::time::Instant::now(), result.0.clone(), result.1));
    }
    result
}

fn discover_codex_models() -> (Vec<ProviderModel>, bool) {
    let base = std::env::var("CODEX_HOME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::db::home_dir().join(".codex"));
    let configured = std::fs::read_to_string(base.join("config.toml"))
        .ok()
        .and_then(|t| parse_codex_configured_model(&t));
    let items = match std::fs::read_to_string(base.join("models_cache.json")) {
        Ok(raw) => parse_codex_models_cache(&raw, configured.as_deref()),
        Err(_) => {
            let mut v = Vec::new();
            if let Some(pref) = configured.as_deref().filter(|s| is_safe_model_arg(s)) {
                push_unique_model(&mut v, format!("codex:{pref}"), pref.to_string());
            }
            v
        }
    };
    let signed_in = base.join("auth.json").exists() || !items.is_empty();
    (items, signed_in)
}

fn collect_recent_claude_logs(
    dir: &Path,
    out: &mut Vec<(std::time::SystemTime, PathBuf)>,
    depth: usize,
) {
    if depth > 2 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_recent_claude_logs(&p, out, depth + 1);
        } else if p.extension().and_then(|s| s.to_str()) == Some("jsonl")
            && let Ok(m) = entry.metadata().and_then(|m| m.modified())
        {
            out.push((m, p));
        }
    }
}

fn discover_claude_models() -> (Vec<ProviderModel>, bool) {
    let base = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::db::home_dir().join(".claude"));
    let mut items = Vec::new();

    if let Ok(raw) = std::fs::read_to_string(base.join("settings.json"))
        && let Ok(v) = serde_json::from_str::<Value>(&raw)
    {
        if let Some(m) = v["model"].as_str().map(str::trim)
            && is_safe_model_arg(m)
        {
            push_unique_model(&mut items, m.to_string(), format_claude_model_label(m));
        }
        if let Some(arr) = v["availableModels"].as_array() {
            for entry in arr {
                if let Some(m) = entry.as_str().map(str::trim)
                    && is_safe_model_arg(m)
                {
                    push_unique_model(&mut items, m.to_string(), format_claude_model_label(m));
                }
            }
        }
    }

    let projects_dir = base.join("projects");
    if projects_dir.is_dir() {
        let mut logs = Vec::new();
        collect_recent_claude_logs(&projects_dir, &mut logs, 0);
        logs.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, path) in logs.into_iter().take(5) {
            if let Ok(text) = std::fs::read_to_string(&path) {
                for line in text.lines().rev().take(80) {
                    if !line.contains("\"model\"") {
                        continue;
                    }
                    if let Ok(v) = serde_json::from_str::<Value>(line)
                        && let Some(m) = v["message"]["model"].as_str().map(str::trim)
                        && is_safe_model_arg(m)
                        && !m.starts_with('<')
                    {
                        push_unique_model(&mut items, m.to_string(), format_claude_model_label(m));
                    }
                }
            }
        }
    }

    for (alias, label) in [
        ("opus", "Opus (Claude latest alias)"),
        ("sonnet", "Sonnet (Claude balanced alias)"),
        ("haiku", "Haiku (Claude fast alias)"),
    ] {
        push_unique_model(&mut items, alias.to_string(), label.to_string());
    }

    let signed_in = base.exists() || base.join(".credentials.json").exists();
    (items, signed_in)
}

pub fn default_model_for_provider(provider: &str) -> String {
    let target = match provider {
        "antigravity" => "agy",
        other => other,
    };
    list_providers()
        .providers
        .into_iter()
        .find(|p| p.id == target)
        .and_then(|p| p.models.into_iter().next())
        .unwrap_or_default()
}

pub fn list_providers() -> ProvidersSnapshot {
    let test_mode = is_test_adapter_mode();
    let claude_installed = test_mode || which_bin("claude");
    let agy_installed = test_mode || which_bin("agy");
    let codex_installed = test_mode || which_bin("codex");

    if test_mode {
        let claude_items = vec![
            ProviderModel {
                id: "claude-sonnet-4-6".into(),
                label: "Claude Sonnet 4.6".into(),
            },
            ProviderModel {
                id: "claude-opus-4-6".into(),
                label: "Claude Opus 4.6".into(),
            },
            ProviderModel {
                id: "claude-haiku-4-5".into(),
                label: "Claude Haiku 4.5".into(),
            },
        ];
        let agy_items = vec![
            ProviderModel {
                id: "gemini-2.5-pro".into(),
                label: "Gemini 2.5 Pro".into(),
            },
            ProviderModel {
                id: "gemini-2.5-flash".into(),
                label: "Gemini 2.5 Flash".into(),
            },
        ];
        let codex_items = vec![
            ProviderModel {
                id: "gpt-5-codex".into(),
                label: "GPT-5 Codex".into(),
            },
            ProviderModel {
                id: "o4-mini".into(),
                label: "o4-mini".into(),
            },
        ];
        return ProvidersSnapshot {
            providers: vec![
                ProviderStatus {
                    id: "claude".into(),
                    name: "Claude CLI".into(),
                    kind: "cli_subscription".into(),
                    installed: true,
                    authenticated: true,
                    models: claude_items.iter().map(|m| m.id.clone()).collect(),
                    model_items: claude_items,
                },
                ProviderStatus {
                    id: "agy".into(),
                    name: "Antigravity CLI".into(),
                    kind: "cli_subscription".into(),
                    installed: true,
                    authenticated: true,
                    models: agy_items.iter().map(|m| m.id.clone()).collect(),
                    model_items: agy_items,
                },
                ProviderStatus {
                    id: "codex".into(),
                    name: "Codex CLI".into(),
                    kind: "cli_subscription".into(),
                    installed: true,
                    authenticated: true,
                    models: codex_items.iter().map(|m| m.id.clone()).collect(),
                    model_items: codex_items,
                },
            ],
            local_endpoints: Vec::new(),
        };
    }

    let (claude_items, claude_auth) = if claude_installed {
        discover_claude_models()
    } else {
        (Vec::new(), false)
    };
    let (agy_items, agy_auth) = if agy_installed {
        discover_agy_models()
    } else {
        (Vec::new(), false)
    };
    let (codex_items, codex_auth) = if codex_installed {
        discover_codex_models()
    } else {
        (Vec::new(), false)
    };

    ProvidersSnapshot {
        providers: vec![
            ProviderStatus {
                id: "claude".into(),
                name: "Claude CLI".into(),
                kind: "cli_subscription".into(),
                installed: claude_installed,
                authenticated: claude_installed && claude_auth,
                models: claude_items.iter().map(|m| m.id.clone()).collect(),
                model_items: claude_items,
            },
            ProviderStatus {
                id: "agy".into(),
                name: "Antigravity CLI".into(),
                kind: "cli_subscription".into(),
                installed: agy_installed,
                authenticated: agy_installed && agy_auth,
                models: agy_items.iter().map(|m| m.id.clone()).collect(),
                model_items: agy_items,
            },
            ProviderStatus {
                id: "codex".into(),
                name: "Codex CLI".into(),
                kind: "cli_subscription".into(),
                installed: codex_installed,
                authenticated: codex_installed && codex_auth,
                models: codex_items.iter().map(|m| m.id.clone()).collect(),
                model_items: codex_items,
            },
        ],
        local_endpoints: Vec::new(),
    }
}

/// Probes localhost-only OpenAI-compatible runtimes (Ollama, LM Studio, llama.cpp, vLLM)
/// with short timeouts, SSRF loopback enforcement, and `sysinfo` RAM fit verdicts.
pub async fn detect_local_endpoints() -> Vec<LocalEndpointInfo> {
    let ram = detect_system_ram();
    let rec = ram_fit_recommendation(ram.total_ram_gb);
    let targets = [
        ("Ollama", "http://127.0.0.1:11434", "/api/tags"),
        ("LM Studio", "http://127.0.0.1:1234", "/v1/models"),
        ("llama.cpp", "http://127.0.0.1:8080", "/v1/models"),
        ("vLLM", "http://127.0.0.1:8000", "/v1/models"),
    ];

    if is_test_adapter_mode() {
        return targets
            .iter()
            .map(|(name, url, _)| LocalEndpointInfo {
                name: (*name).into(),
                url: (*url).into(),
                reachable: false,
                models: Vec::new(),
                ram_recommendation: rec.clone(),
            })
            .collect();
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(600))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new());

    let mut out = Vec::new();
    for (name, base_url, path) in targets {
        if !is_safe_local_endpoint_url(base_url) {
            continue;
        }
        let full = format!("{base_url}{path}");
        let mut reachable = false;
        let mut models = Vec::new();
        if let Ok(resp) = client.get(&full).send().await
            && resp.status().is_success()
        {
            reachable = true;
            if let Ok(v) = resp.json::<Value>().await {
                if let Some(arr) = v["models"].as_array() {
                    for m in arr {
                        if let Some(id) = m["name"].as_str().or(m["id"].as_str()) {
                            models.push(id.to_string());
                        }
                    }
                } else if let Some(arr) = v["data"].as_array() {
                    for m in arr {
                        if let Some(id) = m["id"].as_str() {
                            models.push(id.to_string());
                        }
                    }
                }
            }
        }
        out.push(LocalEndpointInfo {
            name: name.into(),
            url: base_url.into(),
            reachable,
            models,
            ram_recommendation: rec.clone(),
        });
    }
    out
}

/// Prepares an isolated `agy-home` directory with Windows NTFS junction / copy fallback
/// so Antigravity CLI plugins/auth sync cleanly on Windows as well as macOS/Linux.
pub fn prepare_agy_home(
    state_dir: &Path,
    real_home: Option<&Path>,
    inherit_plugins: bool,
) -> Result<PathBuf, String> {
    let agy_home = state_dir.join("agy-home");
    let gemini = agy_home.join(".gemini");
    let cfg = gemini.join("config");
    std::fs::create_dir_all(&cfg).map_err(|e| format!("create agy-home failed: {e}"))?;

    if let Some(rh) = real_home {
        let src_cfg = rh.join(".gemini").join("config");
        if src_cfg.exists() {
            for name in ["config.json", "settings.json"] {
                let s = src_cfg.join(name);
                let d = cfg.join(name);
                if s.is_file() && !d.exists() {
                    let _ = std::fs::copy(&s, &d);
                }
            }
            if inherit_plugins {
                let src_plugins = src_cfg.join("plugins");
                let dst_plugins = cfg.join("plugins");
                if src_plugins.is_dir() && !dst_plugins.exists() {
                    let _ = link_or_copy_dir(&src_plugins, &dst_plugins);
                }
            }
        }
    }
    Ok(agy_home)
}

/// Parses one Claude Code `stream-json` NDJSON line into zero or more `StreamEvent`s.
pub fn parse_claude_ndjson_line(
    v: &Value,
    emitted_delta: &mut bool,
    out: &mut Vec<StreamEvent>,
) {
    match v["type"].as_str().unwrap_or("") {
        "system" if v["subtype"].as_str() == Some("init") => {
            if let Some(sid) = v["session_id"].as_str().filter(|s| !s.is_empty()) {
                out.push(StreamEvent::Session(sid.to_string()));
            }
        }
        "stream_event" => {
            let ev = &v["event"];
            if ev["type"].as_str() == Some("content_block_delta")
                && ev["delta"]["type"].as_str() == Some("text_delta")
                && let Some(txt) = ev["delta"]["text"].as_str()
                && !txt.is_empty()
            {
                *emitted_delta = true;
                out.push(StreamEvent::Delta(txt.to_string()));
            }
        }
        "assistant" => {
            if let Some(sid) = v["session_id"].as_str().filter(|s| !s.is_empty()) {
                out.push(StreamEvent::Session(sid.to_string()));
            }
            for c in v["message"]["content"].as_array().into_iter().flatten() {
                match c["type"].as_str().unwrap_or("") {
                    "text" if !*emitted_delta => {
                        if let Some(t) = c["text"].as_str().filter(|s| !s.trim().is_empty()) {
                            *emitted_delta = true;
                            out.push(StreamEvent::Delta(t.to_string()));
                        }
                    }
                    "tool_use" => {
                        let name = c["name"].as_str().unwrap_or("tool").to_string();
                        let detail = compact_tool_detail(&c["input"]);
                        out.push(StreamEvent::Tool {
                            name,
                            detail,
                            status: "running".to_string(),
                        });
                    }
                    _ => {}
                }
            }
        }
        "result" => {
            let u = &v["usage"];
            let inp = u["input_tokens"].as_u64().unwrap_or(0)
                + u["cache_read_input_tokens"].as_u64().unwrap_or(0);
            let out_t = u["output_tokens"].as_u64().unwrap_or(0);
            if inp + out_t > 0 {
                out.push(StreamEvent::Usage {
                    input_tokens: inp,
                    output_tokens: out_t,
                });
            }
            if v["is_error"].as_bool() == Some(true) {
                let msg = v["result"].as_str().unwrap_or("Claude Code failed");
                out.push(StreamEvent::Error(msg.to_string()));
            } else if !*emitted_delta
                && let Some(txt) = v["result"].as_str().filter(|s| !s.trim().is_empty())
            {
                *emitted_delta = true;
                out.push(StreamEvent::Delta(txt.to_string()));
            }
        }
        "rate_limit_event" => {
            if let Some(rl) = crate::quota::parse_claude_rate_limits(&v["rate_limit_info"]) {
                out.push(StreamEvent::RateLimit(rl));
            }
        }
        _ => {}
    }
}

/// Parses one Antigravity CLI (`agy --output-format stream-json`) NDJSON line.
pub fn parse_agy_ndjson_line(v: &Value, emitted_delta: &mut bool, out: &mut Vec<StreamEvent>) {
    if let Some(cid) = v["conversation_id"].as_str().filter(|s| !s.is_empty()) {
        out.push(StreamEvent::Session(cid.to_string()));
    }
    match v["event"].as_str().unwrap_or("") {
        "step_update" => {
            let su = &v["step_update"];
            match su["step_type"].as_str().unwrap_or("") {
                "agent_response" => {
                    if let Some(delta) = su["text_delta"].as_str().filter(|s| !s.is_empty()) {
                        *emitted_delta = true;
                        out.push(StreamEvent::Delta(delta.to_string()));
                    }
                }
                "tool" => {
                    let name = su["tool_name"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .or_else(|| su["tool_info"]["name"].as_str())
                        .unwrap_or("");
                    if !name.is_empty() {
                        let status = if su["state"].as_str() == Some("DONE") {
                            "done"
                        } else {
                            "running"
                        };
                        out.push(StreamEvent::Tool {
                            name: name.to_string(),
                            detail: compact_tool_detail(&su["tool_info"]["parameters"]),
                            status: status.to_string(),
                        });
                    }
                }
                _ => {}
            }
        }
        "result" => {
            let r = &v["result"];
            let status = r["status"].as_str().unwrap_or("");
            if status == "SUCCESS"
                && !*emitted_delta
                && let Some(resp) = r["response"].as_str().filter(|s| !s.trim().is_empty())
            {
                *emitted_delta = true;
                out.push(StreamEvent::Delta(resp.to_string()));
            }
            let u = &r["usage"];
            let inp = u["input_tokens"].as_u64().unwrap_or(0);
            let out_t = u["output_tokens"].as_u64().unwrap_or(0);
            if inp + out_t > 0 {
                out.push(StreamEvent::Usage {
                    input_tokens: inp,
                    output_tokens: out_t,
                });
            }
            if !status.is_empty() && status != "SUCCESS" {
                let err = r["error"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("Antigravity CLI returned an error");
                out.push(StreamEvent::Error(err.to_string()));
            }
        }
        _ => {}
    }
}

/// Parses one Codex CLI (`codex exec --json`) NDJSON line.
pub fn parse_codex_ndjson_line(v: &Value, emitted_delta: &mut bool, out: &mut Vec<StreamEvent>) {
    let item = &v["item"];
    let kind = item["type"].as_str().unwrap_or("");
    match v["type"].as_str().unwrap_or("") {
        "thread.started" => {
            if let Some(tid) = v["thread_id"].as_str().filter(|s| !s.is_empty()) {
                out.push(StreamEvent::Session(tid.to_string()));
            }
        }
        "item.completed" if kind == "agent_message" => {
            if let Some(txt) = item["text"].as_str().filter(|s| !s.trim().is_empty()) {
                *emitted_delta = true;
                out.push(StreamEvent::Delta(txt.to_string()));
            }
        }
        "item.started" if kind == "command_execution" => {
            let detail = item["command"].as_str().unwrap_or("").chars().take(120).collect();
            out.push(StreamEvent::Tool {
                name: "shell".to_string(),
                detail,
                status: "running".to_string(),
            });
        }
        "item.started" if !kind.is_empty() && kind != "reasoning" => {
            out.push(StreamEvent::Tool {
                name: kind.to_string(),
                detail: compact_tool_detail(item),
                status: "running".to_string(),
            });
        }
        "turn.completed" => {
            let inp = v["usage"]["input_tokens"].as_u64().unwrap_or(0);
            let out_t = v["usage"]["output_tokens"].as_u64().unwrap_or(0);
            if inp + out_t > 0 {
                out.push(StreamEvent::Usage {
                    input_tokens: inp,
                    output_tokens: out_t,
                });
            }
        }
        "turn.failed" | "error" => {
            let msg = v["error"]["message"]
                .as_str()
                .or(v["message"].as_str())
                .unwrap_or("Codex failed");
            out.push(StreamEvent::Error(msg.to_string()));
        }
        _ => {}
    }
}

/// Parses one OpenAI-compatible SSE `data: {...}` line for local Ollama / LM Studio / llama.cpp streaming.
pub fn parse_openai_sse_line(line: &str) -> Option<String> {
    let trimmed = line.trim();
    let payload = trimmed.strip_prefix("data:")?.trim();
    if payload.is_empty() || payload == "[DONE]" {
        return None;
    }
    let v: Value = serde_json::from_str(payload).ok()?;
    v["choices"][0]["delta"]["content"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn compact_tool_detail(v: &Value) -> String {
    for k in ["CommandLine", "command", "Path", "path", "file_path", "query", "Uri"] {
        if let Some(s) = v[k].as_str().filter(|s| !s.trim().is_empty()) {
            return s.chars().take(120).collect();
        }
    }
    let raw = v.to_string();
    if raw == "null" || raw == "{}" {
        String::new()
    } else {
        raw.chars().take(120).collect()
    }
}

/// Real async line-by-line streaming adapter engine supporting `claude`, `agy`, `codex`,
/// local OpenAI-compatible SSE, and deterministic multi-chunk `VECTOCODE_TEST_ADAPTER=1`.
/// Respects cancellation via `cancel_rx` (kills child process immediately) and masks every chunk.
pub async fn run_prompt_stream(
    req: StreamRunRequest,
    masker: SecretMasker,
    tx: mpsc::Sender<StreamEvent>,
    mut cancel_rx: watch::Receiver<bool>,
) {
    let base = &req.base;
    if is_test_adapter_mode() {
        let masked_prompt = masker.mask(&base.prompt);
        let _ = tx
            .send(StreamEvent::Tool {
                name: "read_file".into(),
                detail: "workspace".into(),
                status: "running".into(),
            })
            .await;
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(18)) => {}
            _ = cancel_rx.changed() => {
                if *cancel_rx.borrow() { return; }
            }
        }
        let _ = tx
            .send(StreamEvent::Tool {
                name: "read_file".into(),
                detail: "workspace".into(),
                status: "done".into(),
            })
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
            let _ = tx.send(StreamEvent::Delta(safe_ch)).await;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(18)) => {}
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() { return; }
                }
            }
        }
        let tokens = ((base.prompt.len() + full.len()) / 4).max(32) as i64;
        let _ = tx
            .send(StreamEvent::Done {
                final_text: full,
                tokens_estimate: tokens,
            })
            .await;
        return;
    }

    // Local OpenAI-compatible SSE streaming (Ollama / LM Studio / llama.cpp)
    if base.provider == "local"
        || base.model.starts_with("ollama:")
        || base.model.starts_with("local:")
    {
        let endpoint = req
            .local_endpoint_url
            .clone()
            .unwrap_or_else(|| "http://127.0.0.1:11434".to_string());
        if !is_safe_local_endpoint_url(&endpoint) {
            let _ = tx
                .send(StreamEvent::Error(
                    "Local model endpoint must be localhost / 127.0.0.1 only.".into(),
                ))
                .await;
            return;
        }
        let model_name = base
            .model
            .trim_start_matches("ollama:")
            .trim_start_matches("local:")
            .to_string();
        let url = format!("{}/v1/chat/completions", endpoint.trim_end_matches('/'));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let resp = match client
            .post(&url)
            .json(&json!({
                "model": model_name,
                "stream": true,
                "messages": [{ "role": "user", "content": base.prompt }]
            }))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => {
                let _ = tx
                    .send(StreamEvent::Error(format!(
                        "Local model server returned HTTP {}",
                        r.status()
                    )))
                    .await;
                return;
            }
            Err(e) => {
                let _ = tx
                    .send(StreamEvent::Error(format!(
                        "Could not reach local model server at {endpoint}: {e}"
                    )))
                    .await;
                return;
            }
        };

        let mut stream = resp.bytes_stream();
        let mut buf = String::new();
        let mut full = String::new();
        loop {
            tokio::select! {
                _ = cancel_rx.changed() => {
                    if *cancel_rx.borrow() { return; }
                }
                next = stream.next() => {
                    match next {
                        Some(Ok(bytes)) => {
                            buf.push_str(&String::from_utf8_lossy(&bytes));
                            while let Some(pos) = buf.find('\n') {
                                let line = buf[..pos].to_string();
                                buf.drain(..=pos);
                                if let Some(delta) = parse_openai_sse_line(&line) {
                                    let safe = masker.mask(&delta);
                                    full.push_str(&safe);
                                    let _ = tx.send(StreamEvent::Delta(safe)).await;
                                }
                            }
                        }
                        Some(Err(e)) => {
                            let _ = tx.send(StreamEvent::Error(masker.mask(&e.to_string()))).await;
                            return;
                        }
                        None => break,
                    }
                }
            }
        }
        let tokens = ((base.prompt.len() + full.len()) / 4).max(24) as i64;
        let _ = tx
            .send(StreamEvent::Done {
                final_text: full,
                tokens_estimate: tokens,
            })
            .await;
        return;
    }

    // Native BYOA CLI NDJSON streaming (`claude`, `agy`, `codex`)
    let bin = match base.provider.as_str() {
        "agy" | "antigravity" => "agy",
        "codex" => "codex",
        _ => "claude",
    };

    let Some(mut cmd) = build_tokio_cli_command(bin) else {
        let fallback = masker.mask(&format!(
            "[{} | {} | {}] CLI '{}' is not installed on PATH. Sign in with `claude login`, `agy login`, or `codex login` (or select a local Ollama model).\n\nPrompt: {}",
            base.gear, base.model, base.shield_mode, bin, base.prompt
        ));
        let _ = tx.send(StreamEvent::Delta(fallback.clone())).await;
        let _ = tx
            .send(StreamEvent::Done {
                final_text: fallback,
                tokens_estimate: 32,
            })
            .await;
        return;
    };

    configure_tokio_cli_env(&mut cmd, &base.env_vars);
    cmd.current_dir(&base.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    match bin {
        "claude" => {
            cmd.args([
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--include-partial-messages",
            ]);
            if base.strict_mcp {
                cmd.arg("--strict-mcp-config");
            }
            if !base.inherit_cli {
                cmd.env("ENABLE_CLAUDEAI_MCP_SERVERS", "false");
            }
            if let Some(ref sid) = req.session_id
                && !sid.trim().is_empty()
            {
                cmd.args(["--resume", sid.trim()]);
            }
            apply_tokio_model_and_effort(&mut cmd, "claude", &base.model, &base.effort);
            cmd.args(["--", &base.prompt]);
        }
        "agy" => {
            if let Ok(agy_home) = prepare_agy_home(
                &req.state_dir,
                Some(&crate::db::home_dir()),
                base.inherit_cli,
            ) {
                // Only set isolated HOME on Unix; on Windows agy reads USERPROFILE natively
                #[cfg(unix)]
                cmd.env("HOME", agy_home);
                #[cfg(not(unix))]
                let _ = agy_home;
            }
            cmd.args([
                format!("--print={}", base.prompt),
                "--output-format".into(),
                "stream-json".into(),
                "--disable-slash-commands".into(),
            ]);
            apply_tokio_model_and_effort(&mut cmd, "agy", &base.model, &base.effort);
            if let Some(ref cid) = req.session_id
                && !cid.trim().is_empty()
                && !cid.starts_with('-')
            {
                cmd.args(["--conversation", cid.trim()]);
            }
        }
        "codex" => {
            cmd.arg("exec");
            if req.session_id.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                cmd.arg("resume");
            }
            cmd.args(["--json", "--skip-git-repo-check"]);
            if !base.inherit_cli {
                cmd.args(["-c", "features.apps=false"]);
            }
            apply_tokio_model_and_effort(&mut cmd, "codex", &base.model, &base.effort);
            cmd.arg("--");
            if let Some(ref cid) = req.session_id
                && !cid.trim().is_empty()
            {
                cmd.arg(cid.trim());
            }
            cmd.arg(&base.prompt);
        }
        _ => {}
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx
                .send(StreamEvent::Error(format!(
                    "Failed to spawn '{bin}' CLI: {e}"
                )))
                .await;
            return;
        }
    };

    let child_pid = child.id().unwrap_or(0);
    let Some(stdout) = child.stdout.take() else {
        if child_pid != 0 {
            kill_process_tree_by_pid_async(child_pid).await;
        }
        let _ = child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        let _ = tx
            .send(StreamEvent::Error(format!("No stdout pipe from '{bin}'")))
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
                    if child_pid != 0 {
                        kill_process_tree_by_pid_async(child_pid).await;
                    }
                    let _ = child.kill().await;
                    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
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
                                        let _ = tx.send(StreamEvent::Delta(safe)).await;
                                    }
                                    StreamEvent::Tool { name, detail, status } => {
                                        let _ = tx.send(StreamEvent::Tool {
                                            name,
                                            detail: masker.mask(&detail),
                                            status,
                                        }).await;
                                    }
                                    StreamEvent::Usage { input_tokens, output_tokens } => {
                                        tokens_est = (input_tokens + output_tokens) as i64;
                                        let _ = tx.send(StreamEvent::Usage { input_tokens, output_tokens }).await;
                                    }
                                    StreamEvent::Error(e) => {
                                        saw_error = true;
                                        let _ = tx.send(StreamEvent::Error(masker.mask(&e))).await;
                                    }
                                    other => {
                                        let _ = tx.send(other).await;
                                    }
                                }
                            }
                        } else {
                            // Plain text fallback line from CLI
                            let safe = masker.mask(trimmed);
                            if !full_text.is_empty() {
                                full_text.push('\n');
                            }
                            full_text.push_str(&safe);
                            let _ = tx.send(StreamEvent::Delta(format!("{safe}\n"))).await;
                        }
                    }
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
        }
    }

    let status = child.wait().await;
    if !saw_error && full_text.trim().is_empty() {
        let code_note = status
            .ok()
            .and_then(|s| s.code())
            .map(|c| format!("exit code {c}"))
            .unwrap_or_else(|| "no output".into());
        let _ = tx
            .send(StreamEvent::Error(format!(
                "CLI '{bin}' exited with {code_note} and produced no text output."
            )))
            .await;
        return;
    }

    if !saw_error {
        if tokens_est == 0 {
            tokens_est = ((base.prompt.len() + full_text.len()) / 4).max(24) as i64;
        }
        let _ = tx
            .send(StreamEvent::Done {
                final_text: full_text,
                tokens_estimate: tokens_est,
            })
            .await;
    }
}

/// Executes a prompt via the selected provider adapter.
/// In `VECTOCODE_TEST_ADAPTER=1` mode (or when CLI is unavailable in local dev),
/// returns a clean deterministic response without touching external APIs.
pub async fn run_prompt(req: &AdapterRunRequest) -> AdapterRunResponse {
    if is_test_adapter_mode() {
        let text = match req.gear.as_str() {
            "VectoFlow" => format!(
                "[VectoFlow | {} | {}] Planner reviewed request and handed off to Executor:\n1. Inspect active worktree\n2. Apply scoped changes safely\n3. Run verification checks\n\nPrompt received: {}",
                req.model, req.shield_mode, req.prompt
            ),
            "VectoHive" => format!(
                "[VectoHive | {} | {}] Coordinator posted brief to team board with disjoint folder leases and @verifier review gate.\n\nPrompt received: {}",
                req.model, req.shield_mode, req.prompt
            ),
            _ => format!(
                "[Quick | {} | {}] Completed single-pass response for: {}",
                req.model, req.shield_mode, req.prompt
            ),
        };
        let tokens = ((req.prompt.len() + text.len()) / 4).max(32) as i64;
        return AdapterRunResponse {
            text,
            tokens_estimate: tokens,
            provider: req.provider.clone(),
            model: req.model.clone(),
        };
    }

    // Attempt real unmodified BYOA CLI invocation with stripped conflicting API env vars
    let bin = match req.provider.as_str() {
        "agy" | "antigravity" => "agy",
        "codex" => "codex",
        _ => "claude",
    };

    if let Some(mut cmd) = build_tokio_cli_command(bin) {
        configure_tokio_cli_env(&mut cmd, &req.env_vars);
        cmd.current_dir(&req.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match bin {
            "claude" => {
                cmd.args(["-p", "--output-format", "text"]);
                if req.strict_mcp {
                    cmd.arg("--strict-mcp-config");
                }
                if !req.inherit_cli {
                    cmd.env("ENABLE_CLAUDEAI_MCP_SERVERS", "false");
                }
                apply_tokio_model_and_effort(&mut cmd, "claude", &req.model, &req.effort);
                cmd.args(["--", &req.prompt]);
            }
            "agy" => {
                cmd.args([
                    format!("--print={}", req.prompt),
                    "--output-format".into(),
                    "text".into(),
                ]);
                apply_tokio_model_and_effort(&mut cmd, "agy", &req.model, &req.effort);
            }
            "codex" => {
                cmd.args(["exec", "--skip-git-repo-check"]);
                if !req.inherit_cli {
                    cmd.args(["-c", "features.apps=false"]);
                }
                apply_tokio_model_and_effort(&mut cmd, "codex", &req.model, &req.effort);
                cmd.args(["--", &req.prompt]);
            }
            _ => {}
        }

        if let Ok(mut child) = cmd.spawn() {
            let child_pid = child.id().unwrap_or(0);
            let stdout = child.stdout.take();
            let read_fut = async move {
                if let Some(mut out) = stdout {
                    use tokio::io::AsyncReadExt;
                    let mut buf = Vec::new();
                    let _ = out.read_to_end(&mut buf).await;
                    buf
                } else {
                    Vec::new()
                }
            };
            let wait_fut = async {
                let (buf, st) = tokio::join!(read_fut, child.wait());
                (buf, st)
            };
            match tokio::time::timeout(Duration::from_secs(60), wait_fut).await {
                Ok((buf, Ok(status))) if status.success() => {
                    let text = String::from_utf8_lossy(&buf).trim().to_string();
                    if !text.is_empty() {
                        let tokens = ((req.prompt.len() + text.len()) / 4).max(32) as i64;
                        return AdapterRunResponse {
                            text,
                            tokens_estimate: tokens,
                            provider: req.provider.clone(),
                            model: req.model.clone(),
                        };
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    if child_pid != 0 {
                        kill_process_tree_by_pid_async(child_pid).await;
                    }
                    let _ = child.kill().await;
                    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                }
            }
        }
    }

    // Graceful local workbench response when CLI isn't signed in or offline
    let fallback = format!(
        "[{} | {} | {}] Ready in {}. Sign in with `claude login`, `agy login`, or `codex login` (or configure a local Ollama endpoint in Settings -> Providers) to run live model inference.\n\nCaptured prompt: {}",
        req.gear,
        req.model,
        req.shield_mode,
        req.cwd.file_name().and_then(|s| s.to_str()).unwrap_or("workspace"),
        req.prompt
    );
    let tokens = ((req.prompt.len() + fallback.len()) / 4).max(32) as i64;
    AdapterRunResponse {
        text: fallback,
        tokens_estimate: tokens,
        provider: req.provider.clone(),
        model: req.model.clone(),
    }
}

/// Real `/doctor` diagnostics checking Git, installed CLIs, Keychain vault,
/// `.worktreeinclude`, and setup script readiness.
pub fn run_doctor(
    vault: &SecretVault,
    settings: &ResolvedSettings,
    project_root: Option<&Path>,
) -> DoctorReport {
    let mut checks = Vec::new();

    match git_version() {
        Some(ver) => checks.push(DoctorCheck {
            id: "git".into(),
            label: "Git CLI".into(),
            status: "pass".into(),
            detail: ver,
        }),
        None => checks.push(DoctorCheck {
            id: "git".into(),
            label: "Git CLI".into(),
            status: "fail".into(),
            detail: "git was not found on PATH".into(),
        }),
    }

    for (id, label, bin) in [
        ("claude", "Claude CLI", "claude"),
        ("agy", "Antigravity CLI", "agy"),
        ("codex", "Codex CLI", "codex"),
    ] {
        let found = which_bin(bin);
        checks.push(DoctorCheck {
            id: id.into(),
            label: label.into(),
            status: if found { "pass" } else { "warn" }.into(),
            detail: if found {
                format!("{bin} CLI found on PATH")
            } else {
                format!("{bin} CLI not installed (optional BYOA provider)")
            },
        });
    }

    let secret_count = vault.list_secrets(None).map(|v| v.len()).unwrap_or(0);
    checks.push(DoctorCheck {
        id: "vault".into(),
        label: "Secrets Vault".into(),
        status: "pass".into(),
        detail: format!(
            "Active ({}, {} sealed secret(s), dynamic masking enabled)",
            vault.backend_kind(),
            secret_count
        ),
    });

    let ram = detect_system_ram();
    checks.push(DoctorCheck {
        id: "ram".into(),
        label: "Hardware & Heavy Build Cap".into(),
        status: "pass".into(),
        detail: format!(
            "{:.1} GB RAM ({:.1} GB free) | cap {} concurrent heavy builds",
            ram.total_ram_gb,
            ram.available_ram_gb,
            settings.effective["ramHeavyBuildCap"]
                .as_u64()
                .unwrap_or(ram.recommended_heavy_build_cap as u64)
        ),
    });

    if let Some(root) = project_root {
        let is_repo = is_git_repo(root);
        checks.push(DoctorCheck {
            id: "worktree_health".into(),
            label: "Git Worktree Health".into(),
            status: if is_repo { "pass" } else { "warn" }.into(),
            detail: if is_repo {
                "Active project is a valid Git repository ready for isolated worktrees".into()
            } else {
                "Active project folder is not initialized as a Git repository".into()
            },
        });
        let has_include = root.join(".worktreeinclude").exists();
        checks.push(DoctorCheck {
            id: "worktree_include".into(),
            label: ".worktreeinclude".into(),
            status: "pass".into(),
            detail: if has_include {
                ".worktreeinclude present in project root".into()
            } else {
                "Using default safe worktreeInclude rules (.env.example, .nvmrc, ...)".into()
            },
        });
    }

    let setup_hooks = settings.effective["hooks"]["Setup"]
        .as_array()
        .map(Vec::len)
        .unwrap_or(0);
    let hooks_disabled = settings.effective["hooks"]["disableAllHooks"]
        .as_bool()
        .unwrap_or(false);
    checks.push(DoctorCheck {
        id: "hooks".into(),
        label: "Lifecycle Hooks & Setup Scripts".into(),
        status: "pass".into(),
        detail: if hooks_disabled {
            "All hooks disabled via disableAllHooks".into()
        } else {
            format!("{setup_hooks} Setup hook(s) configured")
        },
    });

    let ok = !checks.iter().any(|c| c.status == "fail");
    DoctorReport { ok, checks }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_bin_path_works_without_spawning() {
        assert!(resolve_bin_path("git").is_some());
        assert!(resolve_bin_path("vectocode-definitely-missing-bin-xyz").is_none());
    }

    #[test]
    fn ssrf_guard_allows_only_loopback_and_agy_home_copies_safely() {
        assert!(is_safe_local_endpoint_url("http://127.0.0.1:11434"));
        assert!(is_safe_local_endpoint_url("http://localhost:1234"));
        assert!(!is_safe_local_endpoint_url("http://169.254.169.254/latest/meta-data"));
        assert!(!is_safe_local_endpoint_url("https://example.com"));
        assert!(!is_safe_local_endpoint_url("file:///etc/passwd"));

        let tmp = std::env::temp_dir().join(format!("vc-agy-home-{}", uuid::Uuid::new_v4()));
        let fake_home = tmp.join("home");
        let state = tmp.join("state");
        std::fs::create_dir_all(fake_home.join(".gemini/config/plugins/demo")).unwrap();
        std::fs::write(fake_home.join(".gemini/config/settings.json"), "{}").unwrap();
        std::fs::write(
            fake_home.join(".gemini/config/plugins/demo/plugin.json"),
            r#"{"name":"demo"}"#,
        )
        .unwrap();

        let prepared = prepare_agy_home(&state, Some(&fake_home), true).unwrap();
        assert!(prepared.join(".gemini/config/settings.json").exists());
        assert!(prepared.join(".gemini/config/plugins/demo/plugin.json").exists());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_claude_agy_codex_ndjson_and_openai_sse() {
        // Claude stream_event delta
        let mut emitted = false;
        let mut evs = Vec::new();
        parse_claude_ndjson_line(
            &json!({
                "type": "stream_event",
                "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": "hello " } }
            }),
            &mut emitted,
            &mut evs,
        );
        assert!(emitted);
        assert!(matches!(&evs[0], StreamEvent::Delta(s) if s == "hello "));

        // Agy step_update delta + tool
        let mut agy_emitted = false;
        let mut agy_evs = Vec::new();
        parse_agy_ndjson_line(
            &json!({
                "event": "step_update",
                "conversation_id": "conv_1",
                "step_update": { "step_type": "agent_response", "text_delta": "VECTOCODE_LIVE_OK", "state": "DONE" }
            }),
            &mut agy_emitted,
            &mut agy_evs,
        );
        assert!(agy_emitted);
        assert!(agy_evs.iter().any(|e| matches!(e, StreamEvent::Delta(s) if s == "VECTOCODE_LIVE_OK")));

        // Codex item.completed agent_message
        let mut cdx_emitted = false;
        let mut cdx_evs = Vec::new();
        parse_codex_ndjson_line(
            &json!({ "type": "item.completed", "item": { "type": "agent_message", "text": "codex ok" } }),
            &mut cdx_emitted,
            &mut cdx_evs,
        );
        assert!(cdx_emitted);
        assert!(matches!(&cdx_evs[0], StreamEvent::Delta(s) if s == "codex ok"));

        // OpenAI SSE line
        assert_eq!(
            parse_openai_sse_line(r#"data: {"choices":[{"delta":{"content":"hi"}}]}"#).as_deref(),
            Some("hi")
        );
        assert_eq!(parse_openai_sse_line("data: [DONE]"), None);

        // Claude rate_limit_event parsing
        let mut rl_emitted = false;
        let mut rl_evs = Vec::new();
        parse_claude_ndjson_line(
            &json!({
                "type": "rate_limit_event",
                "rate_limit_info": {
                    "status": "allowed_warning",
                    "rateLimitType": "five_hour",
                    "utilization": 0.55,
                    "resetsAt": 1794910200
                }
            }),
            &mut rl_emitted,
            &mut rl_evs,
        );
        assert!(rl_evs.iter().any(|e| matches!(
            e,
            StreamEvent::RateLimit(p) if p.five_hour_used_pct == Some(55.0)
        )));
    }

    #[test]
    fn parses_live_cli_models_and_strips_prefixes() {
        assert_eq!(strip_provider_prefix("agy:claude-opus-5-5-high"), "claude-opus-5-5-high");
        assert_eq!(strip_provider_prefix("codex:gpt-6.1-sol"), "gpt-6.1-sol");
        assert_eq!(strip_provider_prefix("ollama:qwen2.5-coder:7b"), "qwen2.5-coder:7b");
        assert_eq!(strip_provider_prefix("claude-opus-5-5"), "claude-opus-5-5");

        let agy_raw = "Fetching available models...\ngemini-4-neon-high\tGemini 4 Neon (High)\nclaude-opus-5-5-high\tClaude Opus 5.5 (High)\n";
        let agy = parse_agy_models_output(agy_raw);
        assert_eq!(agy.len(), 2);
        assert_eq!(agy[0].id, "agy:gemini-4-neon-high");
        assert_eq!(agy[0].label, "Gemini 4 Neon (High)");
        assert_eq!(agy[1].id, "agy:claude-opus-5-5-high");

        let codex_toml = "model = \"gpt-6.1-sol\"\n[projects.demo]\ntrust_level = \"trusted\"\n";
        let pref = parse_codex_configured_model(codex_toml);
        assert_eq!(pref.as_deref(), Some("gpt-6.1-sol"));

        let codex_cache = json!({
            "models": [
                { "slug": "gpt-6.2-sol", "display_name": "GPT-6.2-Sol", "visibility": "list" },
                { "slug": "gpt-hidden", "display_name": "Hidden", "visibility": "hide" },
                { "slug": "gpt-6.1-sol", "display_name": "GPT-6.1-Sol", "visibility": "list" }
            ]
        })
        .to_string();
        let cdx = parse_codex_models_cache(&codex_cache, pref.as_deref());
        assert_eq!(cdx.len(), 2);
        assert_eq!(cdx[0].id, "codex:gpt-6.1-sol");
        assert_eq!(cdx[1].id, "codex:gpt-6.2-sol");
    }

    #[test]
    fn cli_env_injects_vectocode_api_url_and_strips_vendor_keys() {
        let mut cmd = tokio::process::Command::new("git");
        configure_tokio_cli_env(&mut cmd, &[("CUSTOM_VAR".into(), "ok".into())]);
        let envs: std::collections::HashMap<String, Option<String>> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| (
                k.to_string_lossy().into_owned(),
                v.map(|val| val.to_string_lossy().into_owned()),
            ))
            .collect();
        assert_eq!(
            envs.get("VECTOCODE_API_URL").and_then(|v| v.as_deref()),
            Some(vectocode_api_url().as_str())
        );
        assert_eq!(envs.get("CUSTOM_VAR").and_then(|v| v.as_deref()), Some("ok"));
        assert_eq!(envs.get("ANTHROPIC_API_KEY"), Some(&None));
    }
}
