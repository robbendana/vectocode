use crate::settings::HookDefinition;
use crate::vault::SecretMasker;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum GitError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    HookBlocked(String),
    #[error("{0}")]
    CommandFailed(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type GitResult<T> = Result<T, GitError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeInfo {
    pub id: String,
    pub name: String,
    pub branch: String,
    pub path: String,
    pub is_main: bool,
    pub locked: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HookRunResult {
    pub event: String,
    pub command: String,
    pub exit_code: i32,
    pub blocked: bool,
    pub stdout: String,
    pub stderr: String,
    pub output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub path: String,
    pub content: String,
    pub binary: bool,
    pub size: u64,
    pub redacted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffHunk {
    pub id: String,
    pub header: String,
    pub patch: String,
    pub staged: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffFile {
    pub path: String,
    pub status: String,
    pub added: usize,
    pub removed: usize,
    pub hunks: Vec<DiffHunk>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiffReport {
    pub worktree: String,
    pub base: String,
    pub files: Vec<DiffFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeDryCheck {
    pub clean: bool,
    pub conflicts: Vec<String>,
    pub detail: String,
}

pub fn valid_worktree_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && !name.starts_with('-')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn run_git(dir: &Path, args: &[&str]) -> GitResult<String> {
    let mut cmd = Command::new("git");
    crate::adapters::no_window_std(&mut cmd);
    let out = cmd
        .arg("-c")
        .arg("diff.external=")
        .arg("-c")
        .arg("core.autocrlf=false")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| GitError::CommandFailed(format!("Failed to start git: {e}")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        Err(GitError::CommandFailed(if !stderr.is_empty() {
            stderr
        } else {
            stdout
        }))
    }
}

pub fn git_version() -> Option<String> {
    let mut cmd = Command::new("git");
    crate::adapters::no_window_std(&mut cmd);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

pub fn is_git_repo(dir: &Path) -> bool {
    dir.exists() && run_git(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok()
}

pub fn default_branch_for(dir: &Path) -> String {
    if let Ok(b) = run_git(dir, &["rev-parse", "--abbrev-ref", "HEAD"]) {
        let trimmed = b.trim();
        if !trimmed.is_empty() && trimmed != "HEAD" {
            return trimmed.to_string();
        }
    }
    "main".to_string()
}

/// Startup orphan worktree sweep: clears stale worktree metadata and leftover preparing dirs.
pub fn sweep_orphan_worktrees(repo_root: &Path) -> Vec<String> {
    let mut cleaned = Vec::new();
    if !is_git_repo(repo_root) {
        return cleaned;
    }
    for stale_dir in [".orca-preparing", ".vectocode-preparing"] {
        let p = repo_root.join(stale_dir);
        if p.exists() && std::fs::remove_dir_all(&p).is_ok() {
            cleaned.push(stale_dir.to_string());
        }
    }
    if run_git(repo_root, &["worktree", "prune", "--expire", "now"]).is_ok() {
        cleaned.push("git-worktree-prune".to_string());
    }
    cleaned
}

pub fn list_worktrees(repo_root: &Path) -> GitResult<Vec<WorktreeInfo>> {
    if !is_git_repo(repo_root) {
        return Ok(vec![WorktreeInfo {
            id: "wt_main".to_string(),
            name: "main".to_string(),
            branch: "main".to_string(),
            path: normalize_path_str(repo_root),
            is_main: true,
            locked: false,
            created_at: Utc::now().to_rfc3339(),
        }]);
    }

    let raw = run_git(repo_root, &["worktree", "list", "--porcelain"])?;
    let mut results = Vec::new();
    let mut cur_path: Option<String> = None;
    let mut cur_branch: Option<String> = None;
    let mut cur_locked = false;

    let flush = |results: &mut Vec<WorktreeInfo>,
                 path: &mut Option<String>,
                 branch: &mut Option<String>,
                 locked: &mut bool| {
        if let Some(p) = path.take() {
            let is_main = results.is_empty();
            let br = branch
                .take()
                .unwrap_or_else(|| if is_main { "main".into() } else { "detached".into() });
            let name = if is_main {
                "main".to_string()
            } else {
                br.strip_prefix("worktree/")
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        Path::new(&p)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("worktree")
                            .to_string()
                    })
            };
            let id = if is_main {
                "wt_main".to_string()
            } else {
                format!("wt_{name}")
            };
            results.push(WorktreeInfo {
                id,
                name,
                branch: br,
                path: p.replace('\\', "/"),
                is_main,
                locked: *locked,
                created_at: Utc::now().to_rfc3339(),
            });
            *locked = false;
        }
    };

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut results, &mut cur_path, &mut cur_branch, &mut cur_locked);
        } else if let Some(p) = trimmed.strip_prefix("worktree ") {
            flush(&mut results, &mut cur_path, &mut cur_branch, &mut cur_locked);
            cur_path = Some(p.trim().to_string());
        } else if let Some(b) = trimmed.strip_prefix("branch ") {
            let clean = b.trim().strip_prefix("refs/heads/").unwrap_or(b.trim());
            cur_branch = Some(clean.to_string());
        } else if trimmed == "locked" || trimmed.starts_with("locked ") {
            cur_locked = true;
        }
    }
    flush(&mut results, &mut cur_path, &mut cur_branch, &mut cur_locked);

    Ok(results)
}

pub fn resolve_worktree_path(repo_root: &Path, worktree: Option<&str>) -> GitResult<PathBuf> {
    let wt_req = worktree.unwrap_or("main").trim();
    if wt_req.is_empty() || wt_req == "main" || wt_req == "wt_main" {
        return Ok(repo_root.to_path_buf());
    }
    let list = list_worktrees(repo_root)?;
    for w in list {
        if w.name == wt_req || w.id == wt_req || w.branch == wt_req {
            return Ok(PathBuf::from(w.path));
        }
    }
    Err(GitError::Invalid(format!(
        "Worktree '{wt_req}' was not found for this project."
    )))
}

#[allow(clippy::too_many_arguments)]
pub fn create_worktree(
    repo_root: &Path,
    worktrees_base: &Path,
    name: &str,
    base_branch: Option<&str>,
    include_patterns: &[String],
    shared_cache_paths: &[String],
    create_hooks: &[HookDefinition],
    setup_hooks: &[HookDefinition],
    disable_all_hooks: bool,
    env_vars: &[(String, String)],
    masker: &SecretMasker,
    run_setup: bool,
) -> GitResult<(WorktreeInfo, Vec<String>, Vec<HookRunResult>)> {
    let name = name.trim();
    if !valid_worktree_name(name) {
        return Err(GitError::Invalid(
            "Worktree name must use letters, digits, hyphens, or underscores (1-48 chars).".into(),
        ));
    }
    if !is_git_repo(repo_root) {
        return Err(GitError::Invalid(
            "Project directory is not a Git repository.".into(),
        ));
    }

    let branch = format!("worktree/{name}");
    std::fs::create_dir_all(worktrees_base)?;
    let wt_dir = worktrees_base.join(name);
    if wt_dir.exists() {
        return Err(GitError::Invalid(format!(
            "Worktree '{name}' already exists."
        )));
    }

    let _ = run_git(repo_root, &["worktree", "prune"]);
    let base = base_branch
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");
    let wt_str = wt_dir.to_string_lossy().to_string();

    let branch_exists = run_git(
        repo_root,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .is_ok();

    let add_res = if branch_exists {
        run_git(repo_root, &["worktree", "add", "--quiet", &wt_str, &branch])
    } else {
        run_git(
            repo_root,
            &["worktree", "add", "--quiet", "-b", &branch, &wt_str, base],
        )
    };

    if let Err(e) = add_res {
        let _ = std::fs::remove_dir_all(&wt_dir);
        let _ = run_git(repo_root, &["worktree", "prune"]);
        return Err(e);
    }

    // Copy safe .worktreeinclude files
    let copied_includes = copy_worktree_includes(repo_root, &wt_dir, include_patterns);

    // Link or copy sharedCachePaths
    let _ = link_shared_cache_paths(repo_root, &wt_dir, shared_cache_paths);

    // Run lifecycle hooks (exit 2 blocks and cleans up worktree)
    let mut hook_results = Vec::new();
    if !disable_all_hooks {
        for hook in create_hooks.iter().filter(|h| h.enabled) {
            let res = run_hook_command(
                &wt_dir,
                "WorktreeCreate",
                &hook.command,
                env_vars,
                hook.timeout_secs,
                masker,
            );
            let blocked = res.blocked;
            let err_msg = if res.stderr.trim().is_empty() {
                res.stdout.clone()
            } else {
                res.stderr.clone()
            };
            hook_results.push(res);
            if blocked {
                let _ = run_git(repo_root, &["worktree", "remove", "--force", &wt_str]);
                let _ = std::fs::remove_dir_all(&wt_dir);
                let _ = run_git(repo_root, &["branch", "-D", &branch]);
                return Err(GitError::HookBlocked(format!(
                    "WorktreeCreate hook blocked creation: {err_msg}"
                )));
            }
        }
        if run_setup {
            for hook in setup_hooks.iter().filter(|h| h.enabled) {
                let res = run_hook_command(
                    &wt_dir,
                    "Setup",
                    &hook.command,
                    env_vars,
                    hook.timeout_secs,
                    masker,
                );
                let blocked = res.blocked;
                let err_msg = if res.stderr.trim().is_empty() {
                    res.stdout.clone()
                } else {
                    res.stderr.clone()
                };
                hook_results.push(res);
                if blocked {
                    let _ = run_git(repo_root, &["worktree", "remove", "--force", &wt_str]);
                    let _ = std::fs::remove_dir_all(&wt_dir);
                    let _ = run_git(repo_root, &["branch", "-D", &branch]);
                    return Err(GitError::HookBlocked(format!(
                        "Setup hook blocked worktree creation: {err_msg}"
                    )));
                }
            }
        }
    }

    let info = WorktreeInfo {
        id: format!("wt_{name}"),
        name: name.to_string(),
        branch,
        path: normalize_path_str(&wt_dir),
        is_main: false,
        locked: false,
        created_at: Utc::now().to_rfc3339(),
    };
    Ok((info, copied_includes, hook_results))
}

pub fn remove_worktree(
    repo_root: &Path,
    wt_id_or_name: &str,
    remove_hooks: &[HookDefinition],
    disable_all_hooks: bool,
    env_vars: &[(String, String)],
    masker: &SecretMasker,
) -> GitResult<Vec<HookRunResult>> {
    let target = wt_id_or_name
        .trim()
        .strip_prefix("wt_")
        .unwrap_or(wt_id_or_name.trim());
    if target == "main" || target.is_empty() {
        return Err(GitError::Invalid(
            "Cannot remove the main repository worktree.".into(),
        ));
    }

    let list = list_worktrees(repo_root)?;
    let Some(wt) = list
        .into_iter()
        .find(|w| !w.is_main && (w.name == target || w.id == wt_id_or_name))
    else {
        return Err(GitError::Invalid(format!(
            "Worktree '{wt_id_or_name}' not found."
        )));
    };

    let wt_path = PathBuf::from(&wt.path);
    let mut hook_results = Vec::new();
    if !disable_all_hooks && wt_path.exists() {
        for hook in remove_hooks.iter().filter(|h| h.enabled) {
            let res = run_hook_command(
                &wt_path,
                "WorktreeRemove",
                &hook.command,
                env_vars,
                hook.timeout_secs,
                masker,
            );
            let blocked = res.blocked;
            let err_msg = res.stderr.clone();
            hook_results.push(res);
            if blocked {
                return Err(GitError::HookBlocked(format!(
                    "WorktreeRemove hook blocked removal: {err_msg}"
                )));
            }
        }
    }

    let _ = run_git(repo_root, &["worktree", "remove", "--force", &wt.path]);
    if wt_path.exists() {
        let _ = std::fs::remove_dir_all(&wt_path);
    }
    let _ = run_git(repo_root, &["worktree", "prune"]);
    if wt.branch.starts_with("worktree/") {
        let _ = run_git(repo_root, &["branch", "-D", &wt.branch]);
    }
    Ok(hook_results)
}

/// Rejects secret files like `.env`, `.env.local`, `.pem`, `.key`, private SSH keys.
/// Allows safe template files like `.env.example`, `.env.sample`, `.env.template`.
pub fn is_forbidden_secret_path(rel_path: &str) -> bool {
    let norm = rel_path.replace('\\', "/").to_ascii_lowercase();
    let file_name = norm.rsplit('/').next().unwrap_or(&norm);
    if matches!(
        file_name,
        ".env.example" | ".env.sample" | ".env.template" | "env.example"
    ) {
        return false;
    }
    if file_name == ".env" || file_name.starts_with(".env.") {
        return true;
    }
    if file_name.ends_with(".pem")
        || file_name.ends_with(".key")
        || file_name.ends_with(".p12")
        || file_name.ends_with(".pfx")
        || matches!(file_name, "id_rsa" | "id_ed25519" | "id_ecdsa" | "vault.key")
    {
        return true;
    }
    false
}

/// Copies safe gitignored files listed in `.worktreeinclude` and `worktreeInclude` settings
/// into a newly created worktree. Never copies secret files or traverses outside repo_root.
pub fn copy_worktree_includes(
    repo_root: &Path,
    wt_dir: &Path,
    extra_patterns: &[String],
) -> Vec<String> {
    let mut patterns: Vec<String> = extra_patterns.to_vec();
    let include_file = repo_root.join(".worktreeinclude");
    if let Ok(raw) = std::fs::read_to_string(&include_file) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                patterns.push(trimmed.to_string());
            }
        }
    }

    let mut seen = HashSet::new();
    let mut copied = Vec::new();
    for raw_rel in patterns {
        let rel = raw_rel.trim().replace('\\', "/");
        if rel.is_empty() || !seen.insert(rel.clone()) {
            continue;
        }
        if !is_safe_relative_path(&rel) || is_forbidden_secret_path(&rel) {
            continue;
        }
        let src = repo_root.join(&rel);
        let dst = wt_dir.join(&rel);
        if !src.exists() {
            continue;
        }
        if src.is_file() {
            if let Some(parent) = dst.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if std::fs::copy(&src, &dst).is_ok() {
                copied.push(rel);
            }
        } else if src.is_dir() && copy_dir_safe(&src, &dst).is_ok() {
            copied.push(rel);
        }
    }
    copied
}

/// Shares configured cache/dependency paths using Windows NTFS directory junctions
/// (or symlinks on Unix), falling back to safe copy if junction creation fails.
pub fn link_shared_cache_paths(
    repo_root: &Path,
    wt_dir: &Path,
    cache_paths: &[String],
) -> Vec<String> {
    let mut linked = Vec::new();
    for raw_rel in cache_paths {
        let rel = raw_rel.trim().replace('\\', "/");
        if rel.is_empty() || !is_safe_relative_path(&rel) || is_forbidden_secret_path(&rel) {
            continue;
        }
        let src = repo_root.join(&rel);
        let dst = wt_dir.join(&rel);
        if !src.exists() || dst.exists() {
            continue;
        }
        if let Some(parent) = dst.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if link_or_copy_dir(&src, &dst).is_ok() {
            linked.push(rel);
        }
    }
    linked
}

#[cfg(windows)]
fn win_mklink_path(p: &Path, must_exist: bool) -> String {
    let candidate = if must_exist {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    } else if let (Some(parent), Some(name)) = (p.parent(), p.file_name())
        && let Ok(canon_parent) = std::fs::canonicalize(parent)
    {
        canon_parent.join(name)
    } else {
        p.to_path_buf()
    };
    let s = candidate.to_string_lossy().replace('/', "\\");
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_string()
}

pub fn link_or_copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_file() {
        std::fs::copy(src, dst)?;
        return Ok(());
    }
    #[cfg(windows)]
    {
        let dst_arg = win_mklink_path(dst, false);
        let src_arg = win_mklink_path(src, true);
        let mut cmd = Command::new("cmd");
        crate::adapters::no_window_std(&mut cmd);
        let status = cmd
            .args(["/C", "mklink", "/J", &dst_arg, &src_arg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if status.is_ok_and(|s| s.success()) {
            return Ok(());
        }
        copy_dir_safe(src, dst)
    }
    #[cfg(unix)]
    {
        if std::os::unix::fs::symlink(src, dst).is_ok() {
            return Ok(());
        }
        copy_dir_safe(src, dst)
    }
    #[cfg(not(any(windows, unix)))]
    {
        copy_dir_safe(src, dst)
    }
}

pub fn copy_dir_safe(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let name = entry.file_name();
        if name == ".git" {
            continue;
        }
        let s = entry.path();
        let d = dst.join(&name);
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_dir_safe(&s, &d)?;
        } else if ft.is_file() && !is_forbidden_secret_path(&name.to_string_lossy()) {
            std::fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

/// Runs a lifecycle hook command in `cwd` with merged env vars. Exit code 2 blocks.
pub fn run_hook_command(
    cwd: &Path,
    event: &str,
    command: &str,
    env_vars: &[(String, String)],
    _timeout_secs: u64,
    masker: &SecretMasker,
) -> HookRunResult {
    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", command]);
        c
    } else {
        let mut c = Command::new("sh");
        c.args(["-c", command]);
        c
    };
    crate::adapters::no_window_std(&mut cmd);
    cmd.current_dir(cwd)
        .stdin(Stdio::null())
        .env("VECTOCODE_HOOK_EVENT", event);
    for (k, v) in env_vars {
        cmd.env(k, v);
    }

    match cmd.output() {
        Ok(out) => {
            let code = out.status.code().unwrap_or(1);
            let stdout = masker.mask(&String::from_utf8_lossy(&out.stdout));
            let stderr = masker.mask(&String::from_utf8_lossy(&out.stderr));
            let combined = if stderr.is_empty() {
                stdout.clone()
            } else if stdout.is_empty() {
                stderr.clone()
            } else {
                format!("{stdout}\n{stderr}")
            };
            HookRunResult {
                event: event.to_string(),
                command: command.to_string(),
                exit_code: code,
                blocked: code == 2,
                stdout,
                stderr,
                output: combined,
            }
        }
        Err(e) => HookRunResult {
            event: event.to_string(),
            command: command.to_string(),
            exit_code: 1,
            blocked: false,
            stdout: String::new(),
            stderr: format!("Hook failed to start: {e}"),
            output: format!("Hook failed to start: {e}"),
        },
    }
}

/// Creates a snapshot commit ref at `refs/vectocode/checkpoints/<thread_id>/<turn>`
/// using a temporary git index so the user's real staging area is never disturbed.
pub fn create_checkpoint_ref(
    wt_dir: &Path,
    thread_id: &str,
    turn: i64,
    message: &str,
) -> GitResult<(String, String)> {
    let safe_tid: String = thread_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let ref_name = format!("refs/vectocode/checkpoints/{safe_tid}/{turn}");

    let tmp_idx = std::env::temp_dir().join(format!("vc-idx-{}.tmp", uuid::Uuid::new_v4()));
    let run_with_idx = |args: &[&str]| -> GitResult<String> {
        let mut cmd = Command::new("git");
        crate::adapters::no_window_std(&mut cmd);
        let out = cmd
            .arg("-c")
            .arg("diff.external=")
            .arg("-c")
            .arg("core.autocrlf=false")
            .args(args)
            .current_dir(wt_dir)
            .env("GIT_INDEX_FILE", &tmp_idx)
            .stdin(Stdio::null())
            .output()
            .map_err(|e| GitError::CommandFailed(format!("git failed: {e}")))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(GitError::CommandFailed(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ))
        }
    };

    let head_sha = run_git(wt_dir, &["rev-parse", "HEAD"]).ok().map(|s| s.trim().to_string());
    if let Some(ref h) = head_sha {
        let _ = run_with_idx(&["read-tree", h]);
    }
    let _ = run_with_idx(&["add", "-A"]);
    let tree_sha = run_with_idx(&["write-tree"])?.trim().to_string();
    let _ = std::fs::remove_file(&tmp_idx);

    let msg = if message.trim().is_empty() {
        format!("VectoCode checkpoint turn {turn}")
    } else {
        message.trim().to_string()
    };

    let mut commit_cmd = Command::new("git");
    crate::adapters::no_window_std(&mut commit_cmd);
    commit_cmd
        .args(["-c", "user.name=VectoCode", "-c", "user.email=vectocode@local"])
        .arg("commit-tree")
        .arg(&tree_sha);
    if let Some(ref h) = head_sha {
        commit_cmd.args(["-p", h]);
    }
    commit_cmd
        .args(["-m", &msg])
        .current_dir(wt_dir)
        .stdin(Stdio::null());
    let out = commit_cmd
        .output()
        .map_err(|e| GitError::CommandFailed(format!("git commit-tree failed: {e}")))?;
    if !out.status.success() {
        return Err(GitError::CommandFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    let commit_sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    run_git(wt_dir, &["update-ref", &ref_name, &commit_sha])?;
    Ok((ref_name, commit_sha))
}

/// Safely restores tracked + untracked snapshot state from a checkpoint ref.
pub fn rewind_to_ref(wt_dir: &Path, ref_name: &str) -> GitResult<()> {
    // Verify ref exists first
    let sha = run_git(wt_dir, &["rev-parse", "--verify", ref_name])?
        .trim()
        .to_string();
    // Reset working tree to exact tree of checkpoint snapshot
    run_git(wt_dir, &["read-tree", "--reset", "-u", &sha])?;
    let _ = run_git(wt_dir, &["clean", "-fd"]);
    // Restore index to HEAD so diff still accurately reflects changes relative to HEAD
    if let Ok(head) = run_git(wt_dir, &["rev-parse", "HEAD"]) {
        let _ = run_git(wt_dir, &["reset", "--mixed", head.trim()]);
    }
    Ok(())
}

/// Runs `git diff --no-ext-diff -c diff.external= -c core.autocrlf=false` and parses unified hunks.
pub fn get_diff(wt_dir: &Path, worktree_name: &str, masker: &SecretMasker) -> GitResult<DiffReport> {
    if !is_git_repo(wt_dir) {
        return Ok(DiffReport {
            worktree: worktree_name.to_string(),
            base: "HEAD".to_string(),
            files: Vec::new(),
        });
    }

    let unstaged_raw = run_git(wt_dir, &["diff", "--no-ext-diff", "--unified=3"]).unwrap_or_default();
    let staged_raw =
        run_git(wt_dir, &["diff", "--cached", "--no-ext-diff", "--unified=3"]).unwrap_or_default();

    let mut files = parse_unified_diff(&masker.mask(&unstaged_raw), false);
    let staged_files = parse_unified_diff(&masker.mask(&staged_raw), true);

    for sf in staged_files {
        if let Some(existing) = files.iter_mut().find(|f| f.path == sf.path) {
            let offset = existing.hunks.len();
            for (idx, mut h) in sf.hunks.into_iter().enumerate() {
                h.id = format!("hunk_{}", offset + idx);
                existing.hunks.push(h);
            }
            existing.added += sf.added;
            existing.removed += sf.removed;
        } else {
            files.push(sf);
        }
    }

    Ok(DiffReport {
        worktree: worktree_name.to_string(),
        base: "HEAD".to_string(),
        files,
    })
}

pub fn parse_unified_diff(raw: &str, staged: bool) -> Vec<DiffFile> {
    let mut files: Vec<DiffFile> = Vec::new();
    let mut cur_path: Option<String> = None;
    let mut cur_status = "modified".to_string();
    let mut cur_header_lines: Vec<String> = Vec::new();
    let mut cur_hunks: Vec<DiffHunk> = Vec::new();
    let mut cur_hunk_header: Option<String> = None;
    let mut cur_hunk_lines: Vec<String> = Vec::new();
    let mut cur_added: usize = 0;
    let mut cur_removed: usize = 0;

    let flush_hunk = |cur_header_lines: &[String],
                      cur_hunks: &mut Vec<DiffHunk>,
                      cur_hunk_header: &mut Option<String>,
                      cur_hunk_lines: &mut Vec<String>| {
        if let Some(hdr) = cur_hunk_header.take() {
            let mut patch_parts = Vec::new();
            for hl in cur_header_lines {
                patch_parts.push(hl.clone());
            }
            patch_parts.push(hdr.clone());
            patch_parts.extend(cur_hunk_lines.drain(..));
            let mut patch = patch_parts.join("\n");
            patch.push('\n');
            let idx = cur_hunks.len();
            cur_hunks.push(DiffHunk {
                id: format!("hunk_{idx}"),
                header: hdr,
                patch,
                staged,
            });
        }
    };

    let flush_file = |files: &mut Vec<DiffFile>,
                      cur_path: &mut Option<String>,
                      cur_status: &mut String,
                      cur_header_lines: &mut Vec<String>,
                      cur_hunks: &mut Vec<DiffHunk>,
                      cur_hunk_header: &mut Option<String>,
                      cur_hunk_lines: &mut Vec<String>,
                      cur_added: &mut usize,
                      cur_removed: &mut usize| {
        flush_hunk(cur_header_lines, cur_hunks, cur_hunk_header, cur_hunk_lines);
        if let Some(p) = cur_path.take() {
            files.push(DiffFile {
                path: p,
                status: std::mem::replace(cur_status, "modified".to_string()),
                added: *cur_added,
                removed: *cur_removed,
                hunks: std::mem::take(cur_hunks),
            });
            cur_header_lines.clear();
            *cur_added = 0;
            *cur_removed = 0;
        }
    };

    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush_file(
                &mut files,
                &mut cur_path,
                &mut cur_status,
                &mut cur_header_lines,
                &mut cur_hunks,
                &mut cur_hunk_header,
                &mut cur_hunk_lines,
                &mut cur_added,
                &mut cur_removed,
            );
            let path = rest
                .split(" b/")
                .nth(1)
                .unwrap_or(rest)
                .trim_matches('"')
                .to_string();
            cur_path = Some(path);
            cur_header_lines.push(line.to_string());
        } else if line.starts_with("new file mode") {
            cur_status = "added".to_string();
            cur_header_lines.push(line.to_string());
        } else if line.starts_with("deleted file mode") {
            cur_status = "deleted".to_string();
            cur_header_lines.push(line.to_string());
        } else if (line.starts_with("--- ") || line.starts_with("+++ "))
            && cur_hunk_header.is_none()
        {
            cur_header_lines.push(line.to_string());
        } else if line.starts_with("@@ ") {
            flush_hunk(
                &cur_header_lines,
                &mut cur_hunks,
                &mut cur_hunk_header,
                &mut cur_hunk_lines,
            );
            cur_hunk_header = Some(line.to_string());
        } else if cur_hunk_header.is_some() {
            if line.starts_with('+') && !line.starts_with("+++") {
                cur_added += 1;
            } else if line.starts_with('-') && !line.starts_with("---") {
                cur_removed += 1;
            }
            cur_hunk_lines.push(line.to_string());
        }
    }

    flush_file(
        &mut files,
        &mut cur_path,
        &mut cur_status,
        &mut cur_header_lines,
        &mut cur_hunks,
        &mut cur_hunk_header,
        &mut cur_hunk_lines,
        &mut cur_added,
        &mut cur_removed,
    );

    files
}

fn ensure_full_patch(path: &str, patch: &str) -> String {
    let trimmed = patch.trim_start();
    let mut full = if trimmed.starts_with("diff --git") || trimmed.starts_with("--- ") {
        patch.to_string()
    } else {
        format!("--- a/{path}\n+++ b/{path}\n{patch}")
    };
    if !full.ends_with('\n') {
        full.push('\n');
    }
    full
}

pub fn stage_hunk(wt_dir: &Path, path: &str, patch: &str) -> GitResult<()> {
    if !is_safe_relative_path(path) {
        return Err(GitError::Forbidden("Invalid relative file path.".into()));
    }
    let full_patch = ensure_full_patch(path, patch);
    run_git_with_stdin(
        wt_dir,
        &["apply", "--cached", "--unidiff-zero", "-"],
        &full_patch,
    )
}

pub fn revert_hunk(wt_dir: &Path, path: &str, patch: &str) -> GitResult<()> {
    if !is_safe_relative_path(path) {
        return Err(GitError::Forbidden("Invalid relative file path.".into()));
    }
    let full_patch = ensure_full_patch(path, patch);
    run_git_with_stdin(
        wt_dir,
        &["apply", "-R", "--unidiff-zero", "-"],
        &full_patch,
    )
}

fn run_git_with_stdin(dir: &Path, args: &[&str], input: &str) -> GitResult<()> {
    let mut cmd = Command::new("git");
    crate::adapters::no_window_std(&mut cmd);
    let mut child = cmd
        .arg("-c")
        .arg("diff.external=")
        .arg("-c")
        .arg("core.autocrlf=false")
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| GitError::CommandFailed(format!("Failed to start git: {e}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if out.status.success() {
        Ok(())
    } else {
        Err(GitError::CommandFailed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

pub fn merge_tree_dry_check(
    repo_root: &Path,
    base_branch: &str,
    head_branch: &str,
) -> GitResult<MergeDryCheck> {
    let mut cmd = Command::new("git");
    crate::adapters::no_window_std(&mut cmd);
    let out = cmd
        .args(["merge-tree", "--write-tree", base_branch, head_branch])
        .current_dir(repo_root)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| GitError::CommandFailed(format!("git merge-tree failed: {e}")))?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if out.status.success() {
        Ok(MergeDryCheck {
            clean: true,
            conflicts: Vec::new(),
            detail: "Clean dry merge with zero conflicts.".into(),
        })
    } else {
        let conflicts: Vec<String> = stdout
            .lines()
            .filter(|l| l.contains("CONFLICT"))
            .map(str::to_string)
            .collect();
        Ok(MergeDryCheck {
            clean: false,
            conflicts,
            detail: if !stderr.trim().is_empty() {
                stderr.trim().to_string()
            } else {
                "Merge conflicts detected in dry check.".into()
            },
        })
    }
}

pub fn is_safe_relative_path(rel: &str) -> bool {
    if rel.is_empty() {
        return true;
    }
    let p = Path::new(rel);
    if p.is_absolute() {
        return false;
    }
    for comp in p.components() {
        match comp {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
            Component::Normal(os) if os == ".git" => return false,
            _ => {}
        }
    }
    true
}

pub fn list_files(
    wt_dir: &Path,
    rel_path: &str,
    respect_gitignore: bool,
) -> GitResult<Vec<FileEntry>> {
    let rel = rel_path.trim().trim_start_matches('/').replace('\\', "/");
    if !is_safe_relative_path(&rel) {
        return Err(GitError::Forbidden("Path traversal is not allowed.".into()));
    }
    let target = if rel.is_empty() {
        wt_dir.to_path_buf()
    } else {
        wt_dir.join(&rel)
    };
    if !target.exists() || !target.is_dir() {
        return Err(GitError::Invalid(format!(
            "Folder '{rel}' does not exist."
        )));
    }

    let mut entries = Vec::new();
    let mut candidate_paths = Vec::new();
    for item in std::fs::read_dir(&target)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().to_string();
        if name == ".git" {
            continue;
        }
        let child_rel = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        let meta = item.metadata()?;
        let kind = if meta.is_dir() { "dir" } else { "file" };
        let size = if meta.is_file() { meta.len() } else { 0 };
        candidate_paths.push(child_rel.clone());
        entries.push(FileEntry {
            name,
            path: child_rel,
            kind: kind.to_string(),
            size,
        });
    }

    if respect_gitignore && is_git_repo(wt_dir) && !candidate_paths.is_empty() {
        let ignored = git_ignored_set(wt_dir, &candidate_paths);
        entries.retain(|e| !ignored.contains(&e.path));
    }

    entries.sort_by(|a, b| {
        let dir_ord = (b.kind == "dir").cmp(&(a.kind == "dir"));
        dir_ord.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

/// Lists all workspace files recursively (bounded, respecting `respectGitignore`),
/// used for `@file` smart mentions and `/init` scanning.
pub fn list_workspace_files_recursive(
    wt_dir: &Path,
    respect_gitignore: bool,
    limit: usize,
) -> Vec<String> {
    if respect_gitignore && is_git_repo(wt_dir) {
        if let Ok(out) = run_git(
            wt_dir,
            &["ls-files", "--cached", "--others", "--exclude-standard"],
        ) {
            return out
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_forbidden_secret_path(s))
                .take(limit)
                .map(str::to_string)
                .collect();
        }
    }

    let mut out = Vec::new();
    collect_files_rec(wt_dir, wt_dir, &mut out, limit);
    out
}

fn collect_files_rec(root: &Path, cur: &Path, out: &mut Vec<String>, limit: usize) {
    if out.len() >= limit {
        return;
    }
    let Ok(rd) = std::fs::read_dir(cur) else {
        return;
    };
    let mut items: Vec<_> = rd.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for entry in items {
        if out.len() >= limit {
            return;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name == ".git" || name == "node_modules" || name == "target" {
            continue;
        }
        let p = entry.path();
        if p.is_dir() {
            collect_files_rec(root, &p, out, limit);
        } else if p.is_file()
            && let Ok(rel) = p.strip_prefix(root)
        {
            let s = rel.to_string_lossy().replace('\\', "/");
            if !is_forbidden_secret_path(&s) {
                out.push(s);
            }
        }
    }
}

fn git_ignored_set(wt_dir: &Path, paths: &[String]) -> HashSet<String> {
    let mut cmd = Command::new("git");
    crate::adapters::no_window_std(&mut cmd);
    let mut child = match cmd
        .args(["check-ignore", "--stdin"])
        .current_dir(wt_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return HashSet::new(),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let joined = paths.join("\n") + "\n";
        let _ = stdin.write_all(joined.as_bytes());
    }
    let Ok(out) = child.wait_with_output() else {
        return HashSet::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().trim_end_matches('/').replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect()
}

pub fn read_file_content(
    wt_dir: &Path,
    rel_path: &str,
    masker: &SecretMasker,
) -> GitResult<FileContent> {
    let rel = rel_path.trim().trim_start_matches('/').replace('\\', "/");
    if rel.is_empty() || !is_safe_relative_path(&rel) {
        return Err(GitError::Forbidden("Path traversal is not allowed.".into()));
    }
    if is_forbidden_secret_path(&rel) {
        return Err(GitError::Forbidden(format!(
            "Reading secret file '{rel}' is blocked by Safety Shield."
        )));
    }
    let target = wt_dir.join(&rel);
    if !target.exists() || !target.is_file() {
        return Err(GitError::Invalid(format!("File '{rel}' was not found.")));
    }
    let meta = std::fs::metadata(&target)?;
    let size = meta.len();
    let max_bytes = 512 * 1024usize;
    let raw_bytes = std::fs::read(&target)?;
    let slice = if raw_bytes.len() > max_bytes {
        &raw_bytes[..max_bytes]
    } else {
        &raw_bytes[..]
    };
    let binary = slice.iter().take(4096).any(|&b| b == 0);
    if binary {
        return Ok(FileContent {
            path: rel,
            content: String::new(),
            binary: true,
            size,
            redacted: false,
        });
    }
    let raw_text = String::from_utf8_lossy(slice).into_owned();
    let masked = masker.mask(&raw_text);
    let redacted = masked != raw_text;
    Ok(FileContent {
        path: rel,
        content: masked,
        binary: false,
        size,
        redacted,
    })
}

pub fn normalize_path_str(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_temp_repo(prefix: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("{prefix}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        run_git(&dir, &["init", "-b", "main"]).unwrap();
        run_git(&dir, &["config", "user.name", "Test User"]).unwrap();
        run_git(&dir, &["config", "user.email", "test@local"]).unwrap();
        std::fs::write(dir.join("README.md"), "# Test Repo\nline 1\nline 2\nline 3\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "ignored.log\n.env.example\n.env\n").unwrap();
        std::fs::write(dir.join("ignored.log"), "secret log").unwrap();
        std::fs::write(dir.join(".env.example"), "APP_MODE=demo\n").unwrap();
        std::fs::write(dir.join(".env"), "REAL_SECRET=do-not-copy\n").unwrap();
        std::fs::write(dir.join(".worktreeinclude"), ".env.example\n.env\n").unwrap();
        run_git(&dir, &["add", "README.md", ".gitignore", ".worktreeinclude"]).unwrap();
        run_git(&dir, &["commit", "-m", "init"]).unwrap();
        dir
    }

    #[test]
    fn worktree_includes_hooks_diff_hunk_and_checkpoint_rewind() {
        let repo = init_temp_repo("vc-git-test");
        let wt_base = repo.parent().unwrap().join(format!("vc-wts-{}", uuid::Uuid::new_v4()));
        let masker = SecretMasker::new();

        // Hook exit 2 blocks creation cleanly
        let blocking_hook = vec![HookDefinition {
            matcher: "*".into(),
            command: "exit 2".into(),
            timeout_secs: 10,
            enabled: true,
        }];
        let blocked = create_worktree(
            &repo,
            &wt_base,
            "blocked-wt",
            Some("main"),
            &[],
            &[],
            &blocking_hook,
            &[],
            false,
            &[],
            &masker,
            false,
        );
        assert!(matches!(blocked, Err(GitError::HookBlocked(_))));
        assert!(!wt_base.join("blocked-wt").exists());

        // Create real worktree with .worktreeinclude + Setup hook
        let setup_hook = vec![HookDefinition {
            matcher: "*".into(),
            command: "echo setup-ok".into(),
            timeout_secs: 10,
            enabled: true,
        }];
        let (wt, copied, hooks) = create_worktree(
            &repo,
            &wt_base,
            "feat-1",
            Some("main"),
            &[".env.example".into()],
            &[],
            &[],
            &setup_hook,
            false,
            &[("VC_DEMO".into(), "1".into())],
            &masker,
            true,
        )
        .unwrap();
        assert_eq!(wt.branch, "worktree/feat-1");
        assert!(copied.contains(&".env.example".to_string()));
        assert!(!copied.contains(&".env".to_string()));
        let wt_path = PathBuf::from(&wt.path);
        assert!(wt_path.join(".env.example").exists());
        assert!(!wt_path.join(".env").exists());
        assert_eq!(hooks.len(), 1);
        assert_eq!(hooks[0].exit_code, 0);

        // Checkpoint turn 1 before edits
        let (ref1, _sha1) = create_checkpoint_ref(&wt_path, "thr_1", 1, "before edit").unwrap();
        assert_eq!(ref1, "refs/vectocode/checkpoints/thr_1/1");

        // Edit file -> verify diff hunk parsing + stage + revert
        std::fs::write(
            wt_path.join("README.md"),
            "# Test Repo\nline 1 modified\nline 2\nline 3\n",
        )
        .unwrap();
        let diff = get_diff(&wt_path, &wt.name, &masker).unwrap();
        assert_eq!(diff.files.len(), 1);
        assert_eq!(diff.files[0].path, "README.md");
        assert_eq!(diff.files[0].hunks.len(), 1);

        let hunk_patch = diff.files[0].hunks[0].patch.clone();
        stage_hunk(&wt_path, "README.md", &hunk_patch).unwrap();
        let diff_after_stage = get_diff(&wt_path, &wt.name, &masker).unwrap();
        assert!(diff_after_stage.files[0].hunks.iter().any(|h| h.staged));

        // Rewind to checkpoint 1 restores original content
        rewind_to_ref(&wt_path, &ref1).unwrap();
        let restored = std::fs::read_to_string(wt_path.join("README.md")).unwrap();
        assert!(restored.contains("line 1\n"));
        assert!(!restored.contains("modified"));

        // respectGitignore hides ignored.log
        let files_filtered = list_files(&repo, "", true).unwrap();
        assert!(!files_filtered.iter().any(|f| f.name == "ignored.log"));
        let files_all = list_files(&repo, "", false).unwrap();
        assert!(files_all.iter().any(|f| f.name == "ignored.log"));

        // Secret file read blocked
        assert!(matches!(
            read_file_content(&repo, ".env", &masker),
            Err(GitError::Forbidden(_))
        ));
        // Path traversal blocked
        assert!(matches!(
            read_file_content(&repo, "../secret.txt", &masker),
            Err(GitError::Forbidden(_))
        ));

        // Remove worktree cleanly
        remove_worktree(&repo, &wt.id, &[], false, &[], &masker).unwrap();
        assert!(!wt_path.exists());

        let _ = std::fs::remove_dir_all(&wt_base);
        let _ = std::fs::remove_dir_all(&repo);
    }
}
