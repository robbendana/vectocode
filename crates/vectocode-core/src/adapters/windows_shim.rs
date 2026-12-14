//! Cross-platform CLI binary resolution, Windows `.cmd`/`.bat` shim unwrapping,
//! console-window suppression, process-tree termination, and environment hygiene.
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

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

pub(super) fn configure_tokio_cli_env(
    cmd: &mut tokio::process::Command,
    env_vars: &[(String, String)],
) {
    for (k, v) in env_vars {
        // Connector approvals refer to the signed-in CLI's real home. A
        // project environment must not redirect discovery to another account.
        if matches!(
            k.to_ascii_uppercase().as_str(),
            "HOME"
                | "USERPROFILE"
                | "CODEX_HOME"
                | "CLAUDE_CONFIG_DIR"
                | "GEMINI_CLI_HOME"
                | "AGY_HOME"
                | "XDG_CONFIG_HOME"
                | "ENABLE_CLAUDEAI_MCP_SERVERS"
        ) {
            continue;
        }
        cmd.env(k, v);
    }
    // Project and vault variables must not switch a native CLI onto API billing.
    strip_env(cmd);
    cmd.env("VECTOCODE_API_URL", vectocode_api_url());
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
        if let Err(error) = cmd
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            tracing::warn!(pid, %error, "Failed to run taskkill for child process tree");
        }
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
    if let Err(error) = tokio::task::spawn_blocking(move || kill_process_tree_by_pid(pid)).await {
        tracing::warn!(pid, %error, "Process-tree termination task did not complete");
    }
}

const CODEX_BIN_CACHE_TTL: Duration = Duration::from_secs(300);
const CODEX_PROBE_TIMEOUT: Duration = Duration::from_millis(1500);

struct CodexBinCache {
    path_env: Option<OsString>,
    resolved: Option<PathBuf>,
    checked_at: Instant,
}

static CODEX_BIN_CACHE: OnceLock<Mutex<Option<CodexBinCache>>> = OnceLock::new();

/// Parses a semantic version prefix (`major.minor.patch`, ignoring optional
/// `-prerelease`/`+build` suffixes or a 4th numeric component).
pub(crate) fn parse_semver_tuple(raw: &str) -> Option<(u32, u32, u32)> {
    let trimmed = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .trim_end_matches([',', ';', ')', ']', '.']);
    let core = trimmed.split(['-', '+']).next()?.trim();
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next()?.parse::<u32>().ok()?;
    let patch = parts.next()?.parse::<u32>().ok()?;
    for extra in parts {
        if extra.parse::<u32>().is_err() {
            return None;
        }
    }
    Some((major, minor, patch))
}

/// Parses `codex-cli <major>.<minor>.<patch>` from `codex --version` output.
pub(crate) fn parse_codex_cli_semver(output: &str) -> Option<(u32, u32, u32)> {
    for line in output.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(idx) = lower.find("codex-cli") else {
            continue;
        };
        let rest = line[idx + "codex-cli".len()..].trim_start();
        let token = rest.split_whitespace().next().unwrap_or("");
        if let Some(ver) = parse_semver_tuple(token) {
            return Some(ver);
        }
    }
    None
}

fn run_command_capture_with_timeout(
    cmd: &mut Command,
    timeout: Duration,
) -> Option<(bool, String, String)> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let out_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut reader) = stdout
            && let Err(error) = reader.read_to_end(&mut buf)
        {
            tracing::debug!(%error, "Failed reading probe stdout");
        }
        buf
    });
    let err_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut reader) = stderr
            && let Err(error) = reader.read_to_end(&mut buf)
        {
            tracing::debug!(%error, "Failed reading probe stderr");
        }
        buf
    });
    let deadline = Instant::now() + timeout;
    let exited_ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let pid = child.id();
                    if let Err(error) = child.kill() {
                        tracing::debug!(pid, %error, "Failed killing timed-out probe process");
                    }
                    kill_process_tree_by_pid(pid);
                    if let Err(error) = child.wait() {
                        tracing::debug!(pid, %error, "Failed reaping timed-out probe process");
                    }
                    break false;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(error) => {
                tracing::debug!(%error, "Failed waiting on probe process");
                break false;
            }
        }
    };
    let out_bytes = out_handle.join().unwrap_or_default();
    let err_bytes = err_handle.join().unwrap_or_default();
    Some((
        exited_ok,
        String::from_utf8_lossy(&out_bytes).into_owned(),
        String::from_utf8_lossy(&err_bytes).into_owned(),
    ))
}

fn build_std_command_for_path(resolved: &Path) -> Command {
    #[cfg(windows)]
    {
        let is_batch = resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_batch {
            if let Some((direct_exe, prefix_args)) = resolve_windows_cmd_shim(resolved) {
                let mut cmd = Command::new(direct_exe);
                no_window_std(&mut cmd);
                cmd.args(prefix_args);
                return cmd;
            }
            let mut cmd = Command::new("cmd.exe");
            no_window_std(&mut cmd);
            cmd.arg("/C").arg(resolved);
            return cmd;
        }
    }
    let mut cmd = Command::new(resolved);
    no_window_std(&mut cmd);
    cmd
}

fn probe_codex_version(path: &Path) -> Option<(u32, u32, u32)> {
    let mut cmd = build_std_command_for_path(path);
    cmd.arg("--version");
    let (ok, stdout, stderr) = run_command_capture_with_timeout(&mut cmd, CODEX_PROBE_TIMEOUT)?;
    if !ok {
        return None;
    }
    parse_codex_cli_semver(&stdout).or_else(|| parse_codex_cli_semver(&stderr))
}

#[cfg(windows)]
fn reg_exe_path() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR")) {
        let candidate = PathBuf::from(root).join("System32").join("reg.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("reg.exe")
}

#[cfg(windows)]
fn parse_reg_codex_package_keys(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| {
            let lower = line.to_ascii_lowercase();
            lower.starts_with("hkey_") && lower.contains("openai.codex_")
        })
        .map(str::to_string)
        .collect()
}

#[cfg(windows)]
fn parse_reg_package_root_folder(stdout: &str) -> Option<PathBuf> {
    for line in stdout.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(name_pos) = lower.find("packagerootfolder") else {
            continue;
        };
        let after_name = &line[name_pos + "packagerootfolder".len()..];
        let after_lower = after_name.to_ascii_lowercase();
        let value = if let Some(pos) = after_lower.find("reg_expand_sz") {
            after_name[pos + "reg_expand_sz".len()..].trim()
        } else if let Some(pos) = after_lower.find("reg_sz") {
            after_name[pos + "reg_sz".len()..].trim()
        } else {
            continue;
        };
        if !value.is_empty() {
            return Some(PathBuf::from(value));
        }
    }
    None
}

fn select_highest_semver_candidate(mut candidates: Vec<PathBuf>) -> Option<PathBuf> {
    if candidates.is_empty() {
        return None;
    }
    if candidates.len() == 1 {
        return candidates.pop();
    }
    let mut best: Option<(Option<(u32, u32, u32)>, PathBuf)> = None;
    for candidate in candidates {
        let ver = probe_codex_version(&candidate);
        let replace = match &best {
            None => true,
            Some((best_ver, best_path)) => match (ver, *best_ver) {
                (Some(v), Some(bv)) => v > bv,
                (Some(_), None) => true,
                (None, Some(_)) => false,
                (None, None) => candidate > *best_path,
            },
        };
        if replace {
            best = Some((ver, candidate));
        }
    }
    best.map(|(_, path)| path)
}

/// Discovers a Codex CLI binary bundled inside Codex Desktop (e.g. Windows
/// MSIX AppModel package registry lookup or macOS `Codex.app`), never listing
/// restricted OS directories directly.
fn discover_bundled_codex_bin() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let reg = reg_exe_path();
        let mut list_cmd = Command::new(&reg);
        no_window_std(&mut list_cmd);
        list_cmd.args([
            "query",
            r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
            "/f",
            "OpenAI.Codex_",
            "/k",
        ]);
        let (ok, list_out, _) =
            run_command_capture_with_timeout(&mut list_cmd, CODEX_PROBE_TIMEOUT)?;
        if !ok {
            return None;
        }
        let mut candidates = Vec::new();
        for key in parse_reg_codex_package_keys(&list_out) {
            let mut val_cmd = Command::new(&reg);
            no_window_std(&mut val_cmd);
            val_cmd.args(["query", &key, "/v", "PackageRootFolder"]);
            let Some((val_ok, val_out, _)) =
                run_command_capture_with_timeout(&mut val_cmd, CODEX_PROBE_TIMEOUT)
            else {
                continue;
            };
            if !val_ok {
                continue;
            }
            if let Some(root) = parse_reg_package_root_folder(&val_out) {
                let candidate = root.join("app").join("resources").join("codex.exe");
                if candidate.is_file() && !candidates.contains(&candidate) {
                    candidates.push(candidate);
                }
            }
        }
        select_highest_semver_candidate(candidates)
    }
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut candidates = Vec::new();
        let locations = [
            PathBuf::from("/Applications/Codex.app/Contents/Resources/codex"),
            crate::db::home_dir().join("Applications/Codex.app/Contents/Resources/codex"),
        ];
        for candidate in locations {
            let executable = candidate.is_file()
                && std::fs::metadata(&candidate)
                    .is_ok_and(|meta| (meta.permissions().mode() & 0o111) != 0);
            if executable && !candidates.contains(&candidate) {
                candidates.push(candidate);
            }
        }
        select_highest_semver_candidate(candidates)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        None
    }
}

fn normalize_path_for_prefix_check(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    #[cfg(windows)]
    {
        stripped
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        stripped.trim_end_matches('/').to_string()
    }
}

fn path_has_dir_prefix(path: &Path, dir: &Path) -> bool {
    let norm_path = normalize_path_for_prefix_check(path);
    let norm_dir = normalize_path_for_prefix_check(dir);
    if norm_dir.is_empty() {
        return false;
    }
    #[cfg(windows)]
    let sep = '\\';
    #[cfg(not(windows))]
    let sep = '/';
    norm_path == norm_dir
        || norm_path
            .strip_prefix(&norm_dir)
            .is_some_and(|rest| rest.starts_with(sep))
}

fn is_inside_temp_dir(path: &Path) -> bool {
    let tmp = std::env::temp_dir();
    if path_has_dir_prefix(path, &tmp) {
        return true;
    }
    if let (Ok(canon_path), Ok(canon_tmp)) = (std::fs::canonicalize(path), std::fs::canonicalize(&tmp)) {
        return path_has_dir_prefix(&canon_path, &canon_tmp);
    }
    false
}

fn select_preferred_codex_bin(
    path_candidate: PathBuf,
    path_ver: Option<(u32, u32, u32)>,
    bundled: PathBuf,
    bundled_ver: Option<(u32, u32, u32)>,
) -> PathBuf {
    match (path_ver, bundled_ver) {
        (Some(pv), Some(bv)) if bv > pv => bundled,
        _ => path_candidate,
    }
}

fn resolve_codex_bin_path(path_candidate: Option<PathBuf>) -> Option<PathBuf> {
    if super::is_test_adapter_mode()
        || std::env::var_os("VECTOCODE_SKIP_BUNDLED_CLI_DISCOVERY").is_some()
        || path_candidate.as_deref().is_some_and(is_inside_temp_dir)
    {
        return path_candidate;
    }

    let path_env = std::env::var_os("PATH");
    let cache = CODEX_BIN_CACHE.get_or_init(|| Mutex::new(None));
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(entry) = guard.as_ref()
        && entry.path_env == path_env
        && entry.checked_at.elapsed() < CODEX_BIN_CACHE_TTL
        && entry.resolved.as_deref().is_none_or(|p| p.is_file())
    {
        return entry.resolved.clone();
    }

    let resolved = match (path_candidate, discover_bundled_codex_bin()) {
        (None, Some(bundled)) => Some(bundled),
        (Some(p), Some(bundled)) if p == bundled => Some(p),
        (Some(p), Some(bundled)) => {
            let path_ver = probe_codex_version(&p);
            let bundled_ver = probe_codex_version(&bundled);
            Some(select_preferred_codex_bin(p, path_ver, bundled, bundled_ver))
        }
        (path_candidate, None) => path_candidate,
    };

    *guard = Some(CodexBinCache {
        path_env,
        resolved: resolved.clone(),
        checked_at: Instant::now(),
    });
    resolved
}

pub fn which_bin(bin: &str) -> bool {
    resolve_bin_path(bin).is_some()
}

/// Resolves a CLI binary on PATH (and prefers a newer Codex Desktop bundled
/// `codex` binary when `bin == "codex"` outside test/temp-dir stubs).
pub fn resolve_bin_path(bin: &str) -> Option<PathBuf> {
    let trimmed = bin.trim();
    if trimmed.is_empty() {
        return None;
    }
    let path_candidate = resolve_bin_on_path(trimmed);
    if trimmed.eq_ignore_ascii_case("codex") {
        return resolve_codex_bin_path(path_candidate);
    }
    path_candidate
}

fn resolve_bin_on_path(trimmed: &str) -> Option<PathBuf> {

    let check_candidate = |p: &Path| -> bool {
        if !p.is_file() {
            return false;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).is_ok_and(|meta| (meta.permissions().mode() & 0o111) != 0)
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

#[cfg(windows)]
fn resolve_windows_cmd_shim(shim: &Path) -> Option<(PathBuf, Vec<String>)> {
    let dir = shim.parent()?;
    let content = std::fs::read_to_string(shim).ok()?;
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(pos) = trimmed.find("%dp0%\\") {
            let tail = &trimmed[pos + 6..];
            let end = tail
                .find('"')
                .or_else(|| tail.find(' '))
                .unwrap_or(tail.len());
            let rel = &tail[..end];
            if rel.is_empty() || rel.contains("..") {
                continue;
            }
            let target = dir.join(rel);
            if !target.is_file() {
                continue;
            }
            if target
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            {
                return Some((target, Vec::new()));
            }
            if target
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "js" | "mjs" | "cjs"))
                && let Some(node) = resolve_bin_path("node")
            {
                return Some((node, vec![target.to_string_lossy().into_owned()]));
            }
        }
    }
    None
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
            if let Some((direct_exe, prefix_args)) = resolve_windows_cmd_shim(&resolved) {
                let mut cmd = tokio::process::Command::new(direct_exe);
                no_window_tokio(&mut cmd);
                cmd.kill_on_drop(true);
                cmd.args(prefix_args);
                return Some(cmd);
            }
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

pub(super) fn build_std_cli_command(bin: &str) -> Option<Command> {
    let resolved = resolve_bin_path(bin)?;
    Some(build_std_command_for_path(&resolved))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_codex_cli_semver_handles_versions_and_rejects_non_codex() {
        assert_eq!(parse_codex_cli_semver("codex-cli 0.172.0\r\n"), Some((0, 172, 0)));
        assert_eq!(parse_codex_cli_semver("codex-cli 0.177.4\n"), Some((0, 177, 4)));
        assert_eq!(
            parse_codex_cli_semver("banner line\ncodex-cli v1.2.3-beta.1\n"),
            Some((1, 2, 3))
        );
        assert_eq!(parse_codex_cli_semver("fake-stub 9.9.9"), None);
        assert_eq!(parse_codex_cli_semver("codex-cli invalid"), None);
        assert_eq!(parse_codex_cli_semver(""), None);
    }

    #[test]
    fn codex_version_preference_requires_both_valid_and_strictly_newer_bundled() {
        let path_bin = PathBuf::from("path-codex");
        let bundled_bin = PathBuf::from("bundled-codex");

        assert_eq!(
            select_preferred_codex_bin(
                path_bin.clone(),
                Some((0, 172, 0)),
                bundled_bin.clone(),
                Some((0, 177, 4))
            ),
            bundled_bin
        );
        assert_eq!(
            select_preferred_codex_bin(
                path_bin.clone(),
                Some((0, 177, 4)),
                bundled_bin.clone(),
                Some((0, 177, 4))
            ),
            path_bin
        );
        assert_eq!(
            select_preferred_codex_bin(
                path_bin.clone(),
                Some((0, 178, 0)),
                bundled_bin.clone(),
                Some((0, 177, 4))
            ),
            path_bin
        );
        assert_eq!(
            select_preferred_codex_bin(
                path_bin.clone(),
                None,
                bundled_bin.clone(),
                Some((0, 177, 4))
            ),
            path_bin
        );
        assert_eq!(
            select_preferred_codex_bin(
                path_bin.clone(),
                Some((0, 172, 0)),
                bundled_bin,
                None
            ),
            path_bin
        );
    }

    #[test]
    fn codex_temp_dir_test_stub_bypasses_bundled_discovery() {
        let dir = std::env::temp_dir().join(format!("vc-codex-stub-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join(if cfg!(windows) { "codex.cmd" } else { "codex" });
        std::fs::write(&stub, "@echo codex-cli 0.0.1\r\n").unwrap();

        assert!(is_inside_temp_dir(&stub));
        assert_eq!(resolve_codex_bin_path(Some(stub.clone())), Some(stub));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn parse_reg_output_extracts_codex_package_keys_and_root_folder() {
        let list_out = "\r\nHKEY_CURRENT_USER\\Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages\\OpenAI.Codex_1.2.3.0_x64__syntheticpkg\r\nEnd of search: 1 match(es) found.\r\n";
        let keys = parse_reg_codex_package_keys(list_out);
        assert_eq!(keys.len(), 1);
        assert!(keys[0].ends_with("OpenAI.Codex_1.2.3.0_x64__syntheticpkg"));

        let val_out = "\r\nHKEY_CURRENT_USER\\...\\OpenAI.Codex_1.2.3.0_x64__syntheticpkg\r\n    PackageRootFolder    REG_SZ    C:\\Program Files\\WindowsApps\\OpenAI.Codex_1.2.3.0_x64__syntheticpkg\r\n";
        assert_eq!(
            parse_reg_package_root_folder(val_out),
            Some(PathBuf::from(
                r"C:\Program Files\WindowsApps\OpenAI.Codex_1.2.3.0_x64__syntheticpkg"
            ))
        );
    }

    #[test]
    fn resolve_bin_path_works_without_spawning() {
        assert!(resolve_bin_path("git").is_some());
        assert!(resolve_bin_path("vectocode-definitely-missing-bin-xyz").is_none());
    }

    #[test]
    fn cli_env_injects_vectocode_api_url_and_strips_vendor_keys() {
        let mut cmd = tokio::process::Command::new("git");
        configure_tokio_cli_env(
            &mut cmd,
            &[
                ("CUSTOM_VAR".into(), "ok".into()),
                ("ANTHROPIC_API_KEY".into(), "fixture".into()),
                ("OPENAI_API_KEY".into(), "fixture".into()),
            ],
        );
        let envs: std::collections::HashMap<String, Option<String>> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|val| val.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            envs.get("VECTOCODE_API_URL").and_then(|v| v.as_deref()),
            Some(vectocode_api_url().as_str())
        );
        assert_eq!(
            envs.get("CUSTOM_VAR").and_then(|v| v.as_deref()),
            Some("ok")
        );
        assert_eq!(envs.get("ANTHROPIC_API_KEY"), Some(&None));
    }
}
