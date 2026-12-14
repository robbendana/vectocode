use crate::db::{Db, now_ms};
use crate::settings::HookDefinition;
use crate::vault::SecretMasker;
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{Read, Write};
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
    #[serde(default)]
    pub untracked_count: usize,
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
    run_git_index(dir, args, None)
}

fn run_git_index(dir: &Path, args: &[&str], index: Option<&Path>) -> GitResult<String> {
    run_git_raw(dir, args, index, true)
}

fn run_git_respecting_autocrlf(dir: &Path, args: &[&str]) -> GitResult<String> {
    run_git_raw(dir, args, None, false)
}

fn run_git_raw(
    dir: &Path,
    args: &[&str],
    index: Option<&Path>,
    force_no_autocrlf: bool,
) -> GitResult<String> {
    let mut cmd = Command::new("git");
    crate::adapters::no_window_std(&mut cmd);
    if let Some(index) = index {
        cmd.env("GIT_INDEX_FILE", index);
    }
    cmd.arg("-c").arg("diff.external=");
    if force_no_autocrlf {
        cmd.arg("-c").arg("core.autocrlf=false");
    }
    let out = cmd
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
    dir.is_dir()
        && run_git(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|s| s.trim() == "true")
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

// Registration only discovers worktrees. A missing mount or a folder name
// alone cannot establish that a checkout or its private files are disposable.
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

    let raw = run_git(repo_root, &["worktree", "list", "--porcelain", "-z"])?;
    let mut results = Vec::new();
    let mut cur_path: Option<String> = None;
    let mut cur_branch: Option<String> = None;
    let mut cur_locked = false;
    // A registered project can itself be a linked checkout. Its "main"
    // entry must describe the folder where actions actually run.
    let root = run_git(repo_root, &["rev-parse", "--show-toplevel"])?;
    let root = root.trim_end_matches(['\r', '\n']);

    let flush = |results: &mut Vec<WorktreeInfo>,
                 path: &mut Option<String>,
                 branch: &mut Option<String>,
                 locked: &mut bool| {
        if let Some(p) = path.take() {
            let is_main = p == root;
            let br = branch.take().unwrap_or_else(|| {
                if is_main {
                    "main".into()
                } else {
                    "detached".into()
                }
            });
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

    for trimmed in raw.split_terminator('\0') {
        if trimmed.is_empty() {
            flush(
                &mut results,
                &mut cur_path,
                &mut cur_branch,
                &mut cur_locked,
            );
        } else if let Some(p) = trimmed.strip_prefix("worktree ") {
            flush(
                &mut results,
                &mut cur_path,
                &mut cur_branch,
                &mut cur_locked,
            );
            cur_path = Some(p.to_string());
        } else if let Some(b) = trimmed.strip_prefix("branch ") {
            let clean = b.trim().strip_prefix("refs/heads/").unwrap_or(b.trim());
            cur_branch = Some(clean.to_string());
        } else if trimmed == "locked" || trimmed.starts_with("locked ") {
            cur_locked = true;
        }
    }
    flush(
        &mut results,
        &mut cur_path,
        &mut cur_branch,
        &mut cur_locked,
    );

    results.sort_by_key(|w| !w.is_main);
    Ok(results)
}

/// Execution always targets a resolved checkout or the explicit project-free folder.
/// Losing a checkout must never redirect writes into another folder.
pub fn execution_dir(
    data_dir: &Path,
    project_id: Option<&str>,
    root: Option<&Path>,
    worktree: Option<&str>,
) -> GitResult<PathBuf> {
    let dir = match root {
        Some(path) => resolve_worktree_path(path, worktree)?,
        None if crate::db::normalize_project_id(project_id) == "default"
            && matches!(worktree.unwrap_or("main").trim(), "" | "main" | "wt_main") =>
        {
            crate::db::general_workspace_dir(data_dir)
        }
        None => {
            return Err(GitError::Invalid(
                "The selected project folder is unavailable.".into(),
            ));
        }
    };
    if !dir.is_dir() {
        return Err(GitError::Invalid(
            "The selected worktree folder is unavailable.".into(),
        ));
    }
    Ok(dir)
}

pub fn resolve_worktree_path(repo_root: &Path, worktree: Option<&str>) -> GitResult<PathBuf> {
    let wt_req = worktree.unwrap_or("main").trim();
    if wt_req.is_empty() || wt_req == "main" || wt_req == "wt_main" {
        return Ok(repo_root.to_path_buf());
    }
    let mut matches = list_worktrees(repo_root)?
        .into_iter()
        .filter(|w| w.name == wt_req || w.id == wt_req || (!w.is_main && w.branch == wt_req));
    if let Some(w) = matches.next() {
        if matches.next().is_some() {
            return Err(GitError::Invalid(
                "More than one worktree matches. Choose its branch.".into(),
            ));
        }
        let path = PathBuf::from(w.path);
        validate_checkout(repo_root, &path)?;
        return Ok(path);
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
    if !valid_worktree_name(name) || matches!(name, "main" | "wt_main") {
        return Err(GitError::Invalid(
            "Worktree name must use letters, digits, hyphens, or underscores (1-48 chars).".into(),
        ));
    }
    checkout_root(repo_root)?;

    let branch = format!("worktree/{name}");
    std::fs::create_dir_all(worktrees_base)?;
    let wt_dir = worktrees_base.join(name);
    if wt_dir.try_exists()? || wt_dir.is_symlink() {
        return Err(GitError::Invalid(format!(
            "Worktree '{name}' already exists."
        )));
    }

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

    if branch_exists {
        run_git(repo_root, &["worktree", "add", "--quiet", &wt_str, &branch])
    } else {
        run_git(
            repo_root,
            &["worktree", "add", "--quiet", "-b", &branch, &wt_str, base],
        )
    }?;

    // Copy safe .worktreeinclude files
    let copied_includes = copy_worktree_includes(repo_root, &wt_dir, include_patterns);

    // Link or copy sharedCachePaths
    let _ = link_shared_cache_paths(repo_root, &wt_dir, shared_cache_paths);

    // A blocked hook may already have written files. Only Git may remove
    // the checkout, and only after we have checked for unsaved work.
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
                let cleanup = cleanup_blocked_worktree(repo_root, &wt_dir);
                return Err(GitError::HookBlocked(format!(
                    "WorktreeCreate hook blocked creation: {err_msg}{cleanup}"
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
                    let cleanup = cleanup_blocked_worktree(repo_root, &wt_dir);
                    return Err(GitError::HookBlocked(format!(
                        "Setup hook blocked worktree creation: {err_msg}{cleanup}"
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
    if wt.locked || wt.branch != format!("worktree/{target}") || wt_path.is_symlink() {
        return Err(GitError::Invalid(
            "Only an unlocked safe copy can be removed.".into(),
        ));
    }
    validate_checkout(repo_root, &wt_path)?;
    visible_index(&wt_path)?;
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

    remove_clean_checkout(repo_root, &wt_path)?;
    Ok(hook_results)
}

fn cleanup_blocked_worktree(root: &Path, dir: &Path) -> String {
    match remove_clean_checkout(root, dir) {
        Ok(()) => String::new(),
        Err(reason) => format!(" The worktree was kept. {reason}"),
    }
}

fn remove_clean_checkout(root: &Path, dir: &Path) -> GitResult<()> {
    validate_checkout(root, dir)?;
    visible_index(dir)?;
    // Git's normal safety check ignores ignored files. Permit only unchanged
    // copies explicitly listed in .worktreeinclude that still exist at source.
    let status = run_git(
        dir,
        &[
            "status",
            "--porcelain",
            "-z",
            "--ignored",
            "--untracked-files=all",
            "--ignore-submodules=none",
        ],
    )?;
    let includes = worktree_patterns(root, &[]);
    for item in status.split_terminator('\0') {
        if let Some(rel) = item.strip_prefix("!! ")
            && includes.iter().any(|pattern| pattern == rel)
            && !is_forbidden_secret_path(rel)
            && let Ok(source) = workspace_child(root, rel)
            && let Ok(copy) = workspace_child(dir, rel)
            && source.is_file()
            && copy.is_file()
            && source.metadata()?.len() <= 1024 * 1024
            && std::fs::read(source)? == std::fs::read(copy)?
        {
            continue;
        }
        return Err(GitError::Invalid(
            "The worktree has local changes or extra files. Save or move them before removing it."
                .into(),
        ));
    }
    // Keep the branch, including any unpublished commits. Never fall back to
    // recursive filesystem removal if Git refuses (locked, busy, dirty, etc.).
    run_git(root, &["worktree", "remove", "--", &dir.to_string_lossy()])?;
    Ok(())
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
        || matches!(
            file_name,
            "id_rsa" | "id_ed25519" | "id_ecdsa" | "vault.key"
        )
    {
        return true;
    }
    false
}

fn worktree_patterns(repo_root: &Path, extra_patterns: &[String]) -> Vec<String> {
    let mut patterns: Vec<String> = extra_patterns.to_vec();
    let include_file = repo_root.join(".worktreeinclude");
    if !include_file.is_symlink()
        && let Ok(raw) = std::fs::read_to_string(&include_file)
    {
        for line in raw.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !trimmed.starts_with('#') {
                patterns.push(trimmed.to_string());
            }
        }
    }

    patterns
}

/// Copies safe files listed in `.worktreeinclude` and `worktreeInclude` settings.
pub fn copy_worktree_includes(
    repo_root: &Path,
    wt_dir: &Path,
    extra_patterns: &[String],
) -> Vec<String> {
    let patterns = worktree_patterns(repo_root, extra_patterns);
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
        let (Ok(src), Ok(dst)) = (
            workspace_child(repo_root, &rel),
            workspace_child(wt_dir, &rel),
        ) else {
            continue;
        };
        if !src.exists() || dst.exists() {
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
        let (Ok(src), Ok(dst)) = (
            workspace_child(repo_root, &rel),
            workspace_child(wt_dir, &rel),
        ) else {
            continue;
        };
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
        if name.eq_ignore_ascii_case(std::ffi::OsStr::new(".git"))
            || is_forbidden_secret_path(&name.to_string_lossy())
        {
            continue;
        }
        let s = entry.path();
        let d = dst.join(&name);
        if d.is_symlink() {
            continue;
        }
        if unavailable_or_linked(&entry.metadata()?) {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_dir() {
            copy_dir_safe(&s, &d)?;
        } else if ft.is_file() && !d.exists() {
            std::fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

/// Setup scripts have their own noninteractive interpreter. An interactive
/// PowerShell session does not change the syntax of a Windows setup script.
fn hook_interpreter(windows: bool, command: &str) -> Command {
    let (shell, flag) = if windows { ("cmd", "/C") } else { ("sh", "-c") };
    let mut cmd = Command::new(shell);
    cmd.args([flag, command]).stdin(Stdio::null());
    cmd
}

/// Runs a lifecycle hook command in `cwd` with merged env vars. Exit code 2 blocks.
pub fn run_hook_command(
    cwd: &Path,
    event: &str,
    command: &str,
    env_vars: &[(String, String)],
    timeout_secs: u64,
    masker: &SecretMasker,
) -> HookRunResult {
    let mut cmd = hook_interpreter(cfg!(windows), command);
    crate::adapters::no_window_std(&mut cmd);
    cmd.current_dir(cwd).env("VECTOCODE_HOOK_EVENT", event);
    for (k, v) in env_vars {
        cmd.env(k, v);
    }

    let (exit_code, stdout, stderr, timed_out) = match wait_for_hook(cmd, timeout_secs) {
        Ok((code, stdout, stderr)) => (code, masker.mask(&stdout), masker.mask(&stderr), false),
        Err(error) => {
            let timeout = error.kind() == std::io::ErrorKind::TimedOut;
            let detail = if timeout {
                format!(
                    "Command exceeded {timeout_secs} seconds. Check for partial changes before retrying."
                )
            } else {
                format!("Command failed: {error}")
            };
            (
                if timeout { 124 } else { 1 },
                String::new(),
                masker.mask(&detail),
                timeout,
            )
        }
    };
    let output = match (stdout.is_empty(), stderr.is_empty()) {
        (_, true) => stdout.clone(),
        (true, _) => stderr.clone(),
        _ => format!("{stdout}\n{stderr}"),
    };
    HookRunResult {
        event: event.to_owned(),
        command: masker.mask(command),
        exit_code,
        blocked: exit_code == 2 || timed_out,
        stdout,
        stderr,
        output,
    }
}

pub(crate) fn wait_for_hook(cmd: Command, seconds: u64) -> std::io::Result<(i32, String, String)> {
    wait_for_hook_until(cmd, seconds, || false)
}

pub(crate) fn wait_for_hook_until(
    mut cmd: Command,
    seconds: u64,
    stopped: impl Fn() -> bool,
) -> std::io::Result<(i32, String, String)> {
    use std::time::{Duration, Instant};
    fn read_output(mut pipe: impl Read) -> std::io::Result<String> {
        const LIMIT: u64 = 4 * 1024 * 1024;
        let mut bytes = Vec::new();
        pipe.by_ref().take(LIMIT).read_to_end(&mut bytes)?;
        // Continue draining both pipes so a verbose process cannot deadlock.
        if std::io::copy(&mut pipe, &mut std::io::sink())? != 0 {
            bytes.extend_from_slice(b"\n[Output truncated]");
        }
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
    let mut child = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let start = Instant::now();
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let out = std::thread::spawn(move || read_output(stdout));
    let err = std::thread::spawn(move || read_output(stderr));
    loop {
        let status = child.try_wait()?;
        if let Some(status) = status
            && out.is_finished()
            && err.is_finished()
        {
            let read_error = |_| std::io::Error::other("Reading command output failed.");
            return Ok((
                status.code().unwrap_or(1),
                out.join().map_err(read_error)??,
                err.join().map_err(read_error)??,
            ));
        }
        if stopped() || start.elapsed() >= Duration::from_secs(seconds) {
            // A background program can keep a pipe open after its parent
            // exits. Never target a process ID after reaping that child.
            if status.is_none() {
                crate::adapters::kill_process_tree_by_pid(child.id());
                let _ = child.kill();
                let _ = child.wait();
            }
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A temporary index lets Git compare the files we actually captured before
/// updating them, without staging the user's untracked files in their checkout.
struct CheckpointIndex {
    path: PathBuf,
}

impl Drop for CheckpointIndex {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

struct Snapshot<'a> {
    dir: &'a Path,
    index: CheckpointIndex,
    head: Option<String>,
    staged: String,
    files: String,
}

fn checkout_root(dir: &Path) -> GitResult<()> {
    if !is_git_repo(dir)
        || !run_git(dir, &["rev-parse", "--show-prefix"])?
            .trim()
            .is_empty()
    {
        return Err(GitError::Invalid(
            "Open the root of a Git worktree first.".into(),
        ));
    }
    Ok(())
}

fn checkpoint_thread(thread: &str) -> GitResult<&str> {
    if thread.is_empty()
        || !thread
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
    {
        return Err(GitError::Invalid("Invalid checkpoint owner.".into()));
    }
    Ok(thread)
}

fn validate_checkout(root: &Path, dir: &Path) -> GitResult<()> {
    checkout_root(dir)?;
    let common_dir = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    if unavailable_or_linked(&std::fs::symlink_metadata(dir)?)
        || run_git(root, &common_dir)? != run_git(dir, &common_dir)?
    {
        return Err(GitError::Invalid(
            "The worktree no longer belongs to this project.".into(),
        ));
    }
    Ok(())
}

pub(crate) fn visible_index(dir: &Path) -> GitResult<()> {
    // Git status can report a clean copy despite local edits on paths marked
    // skip-worktree or assume-unchanged. Never delete or replace these files.
    if run_git(dir, &["ls-files", "-v", "-z"])?
        .split_terminator('\0')
        .any(|entry| !entry.starts_with("H "))
    {
        return Err(GitError::Invalid(
            "Git is hiding changes in this checkout. Make every file visible before continuing."
                .into(),
        ));
    }
    check_case_aliases(dir, None)
}

// Check the checkout's Git setting rather than assuming every macOS or
// Windows volume folds case. Consider parent directories as well as leaves.
fn check_case_aliases(dir: &Path, target: Option<&str>) -> GitResult<()> {
    let default = if cfg!(windows) { "true" } else { "false" };
    if run_git(
        dir,
        &[
            "config",
            "--bool",
            "--default",
            default,
            "--get",
            "core.ignorecase",
        ],
    )?
    .trim()
        != "true"
    {
        return Ok(());
    }
    let current = run_git(
        dir,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )?;
    let incoming = match target {
        Some(tree) => run_git(dir, &["ls-tree", "-r", "--name-only", "-z", tree])?,
        None => String::new(),
    };
    let mut seen = std::collections::HashMap::new();
    for path in current
        .split_terminator('\0')
        .chain(incoming.split_terminator('\0'))
    {
        if path.contains('\u{fffd}') {
            return Err(GitError::Invalid(
                "Git cannot identify every file on this drive.".into(),
            ));
        }
        for end in path
            .match_indices('/')
            .map(|(i, _)| i)
            .chain(std::iter::once(path.len()))
        {
            let name = &path[..end];
            if seen
                .insert(name.to_lowercase(), name)
                .is_some_and(|previous| previous != name)
            {
                return Err(GitError::Invalid(
                    "Two paths differ only by letter case. Resolve the names on a case-sensitive drive first.".into(),
                ));
            }
        }
    }
    Ok(())
}

impl<'a> Snapshot<'a> {
    fn capture(dir: &'a Path) -> GitResult<Self> {
        checkout_root(dir)?;
        let head = crate::evidence::head_commit(dir);
        // An unmerged index cannot be represented by one tree. Never continue
        // after a partial or failed read/add, even in a brand new repository.
        let staged = run_git(dir, &["write-tree"])?.trim().to_owned();
        visible_index(dir)?;
        let others = run_git(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        if others.contains('\u{fffd}') {
            return Err(GitError::Invalid(
                "Cannot safely identify every new file.".into(),
            ));
        }
        // Backups are automatic. Never add a previously untracked key or
        // environment file to local Git history, even without a .gitignore.
        let protected: Vec<_> = others
            .split_terminator('\0')
            .filter(|path| is_forbidden_secret_path(path))
            .map(|path| format!(":(exclude,literal){path}"))
            .collect();
        let index = CheckpointIndex {
            path: std::env::temp_dir().join(format!("vc-idx-{}", uuid::Uuid::new_v4())),
        };
        let git = |args: &[&str]| run_git_index(dir, args, Some(&index.path));
        git(&["read-tree", &staged])?;
        let mut add = vec!["add", "-A", "--", "."];
        add.extend(protected.iter().map(String::as_str));
        git(&add)?;
        let files = git(&["write-tree"])?.trim().to_owned();
        Ok(Self {
            dir,
            index,
            head,
            staged,
            files,
        })
    }

    fn commit(&self, tree: &str, parent: Option<&str>, message: &str) -> GitResult<String> {
        let mut args = vec![
            "-c",
            "user.name=VectoCode",
            "-c",
            "user.email=vectocode@local",
            "commit-tree",
            tree,
        ];
        if let Some(parent) = parent {
            args.extend(["-p", parent]);
        }
        args.extend(["-m", message]);
        Ok(run_git(self.dir, &args)?.trim().to_owned())
    }

    fn publish(&self, thread: &str, turn: i64, message: &str) -> GitResult<(String, String)> {
        let thread = checkpoint_thread(thread)?;
        let reference = format!("refs/vectocode/checkpoints/{thread}/{turn}");
        // Keep both versions of a partially staged file reachable from one ref.
        let staged = self.commit(&self.staged, self.head.as_deref(), "VectoCode staging area")?;
        let sha = self.commit(&self.files, Some(&staged), message)?;
        // A simultaneous save or an older ref must never be overwritten.
        run_git(
            self.dir,
            &["update-ref", "--no-deref", &reference, &sha, ""],
        )?;
        Ok((reference, sha))
    }

    fn prepare_restore(&self, target: &str) -> GitResult<()> {
        check_case_aliases(self.dir, Some(target))?;
        let changes = run_git(
            self.dir,
            &[
                "diff",
                "--no-renames",
                "--no-ext-diff",
                "--no-textconv",
                "--name-status",
                "--diff-filter=AD",
                "-z",
                &self.files,
                target,
                "--",
            ],
        )?;
        let others = run_git(
            self.dir,
            &["ls-files", "--others", "--exclude-standard", "-z"],
        )?;
        if changes.contains('\u{fffd}') || others.contains('\u{fffd}') {
            return Err(GitError::Invalid(
                "Cannot safely identify every file in this checkout.".into(),
            ));
        }
        let untracked: HashSet<_> = others.split_terminator('\0').collect();
        let mut keep = Vec::new();
        let mut paths = changes.split_terminator('\0');
        while let Some(kind) = paths.next() {
            let path = paths
                .next()
                .ok_or_else(|| GitError::Invalid("Incomplete Git file list.".into()))?;
            if kind == "D" && untracked.contains(path) {
                keep.push(path);
            } else if kind == "A" {
                // Git may silently replace ignored files or directories when
                // checking out a tree. Missing from the index does not mean free.
                check_new_path(self.dir, path)?;
            }
        }
        let git = |args: &[&str]| run_git_index(self.dir, args, Some(&self.index.path));
        for chunk in keep.chunks(32) {
            let mut args = vec!["update-index", "--force-remove", "--"];
            args.extend_from_slice(chunk);
            git(&args)?;
        }
        git(&[
            "read-tree",
            "-n",
            "-m",
            "-u",
            "--no-recurse-submodules",
            target,
        ])?;
        Ok(())
    }

    fn restore(&self, target: &str, legacy: bool) -> GitResult<()> {
        let staging = if legacy {
            self.head.clone()
        } else {
            let saved_base = run_git(self.dir, &["rev-parse", "--verify", &format!("{target}^^")])
                .ok()
                .map(|s| s.trim().to_owned());
            if saved_base == self.head {
                Some(format!("{target}^1"))
            } else {
                // Never stage a reversal of intervening commits.
                self.head.clone()
            }
        };
        if let Some(staging) = &staging {
            run_git(
                self.dir,
                &["rev-parse", "--verify", &format!("{staging}^{{tree}}")],
            )?;
        }
        if self.head != crate::evidence::head_commit(self.dir)
            || run_git(self.dir, &["write-tree"])?.trim() != self.staged
        {
            return Err(GitError::Invalid(
                "The checkout changed during rewind. Try again.".into(),
            ));
        }
        run_git_index(
            self.dir,
            &["read-tree", "-m", "-u", "--no-recurse-submodules", target],
            Some(&self.index.path),
        )?;
        if let Some(staging) = staging {
            run_git(self.dir, &["read-tree", &staging])?;
        } else {
            run_git(self.dir, &["read-tree", "--empty"])?;
        }
        Ok(())
    }
}

fn check_new_path(dir: &Path, rel: &str) -> GitResult<()> {
    let mut path = dir.to_owned();
    if is_safe_relative_path(rel) {
        for component in Path::new(rel).components() {
            path.push(component);
            match std::fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e.into()),
                Ok(meta) if meta.is_dir() && !unavailable_or_linked(&meta) => {}
                Ok(_) => break,
            }
        }
    }
    Err(GitError::Invalid(format!(
        "Restoring '{rel}' would overwrite an existing file or folder. Move it first."
    )))
}

/// A project-scoped checkpoint as displayed by both Changes and /rewind.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedCheckpoint {
    pub id: String,
    #[serde(rename = "ref")]
    pub reference: String,
    pub sha: String,
    pub message: String,
    pub created_at: String,
    pub legacy: bool,
}

pub struct Checkpoints<'a> {
    db: &'a Db,
    project: &'a str,
    dir: PathBuf,
    key: String,
}

fn checkpoint_db_error(error: crate::db::DbError) -> GitError {
    GitError::CommandFailed(format!("Could not access checkpoints: {error}"))
}

impl<'a> Checkpoints<'a> {
    pub fn open(
        db: &'a Db,
        project: &'a str,
        root: &Path,
        worktree: Option<&str>,
    ) -> GitResult<Self> {
        let dir = resolve_worktree_path(root, worktree)?;
        checkout_root(&dir)?;
        let key = crate::evidence::checkout_key(&dir)
            .ok_or_else(|| GitError::Invalid("Cannot identify this checkout.".into()))?;
        Ok(Self {
            db,
            project,
            dir,
            key,
        })
    }

    fn query(&self, selector: Option<&str>) -> GitResult<Vec<SavedCheckpoint>> {
        self.db.with(|c| {
            let mut stmt = c.prepare(
                "SELECT c.id, c.ref_name, c.commit_sha, c.label, c.created_at, c.checkout_key IS NULL
                 FROM checkpoints c LEFT JOIN threads t ON t.id = c.thread_id
                 WHERE COALESCE(c.project_id, t.project_id, c.thread_id) = ?1
                   AND (c.checkout_key = ?2 OR c.checkout_key IS NULL)
                   AND (?3 IS NULL OR c.id = ?3 OR c.ref_name = ?3)
                 ORDER BY c.created_at DESC, c.rowid DESC LIMIT 50",
            )?;
            let rows = stmt.query_map(params![self.project, self.key, selector], |r| {
                Ok(SavedCheckpoint {
                    id: r.get(0)?,
                    reference: r.get(1)?,
                    sha: r.get(2)?,
                    message: r.get(3)?,
                    created_at: DateTime::from_timestamp_millis(r.get(4)?)
                        .unwrap_or_else(Utc::now).to_rfc3339(),
                    legacy: r.get(5)?,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        }).map_err(checkpoint_db_error)
    }

    pub fn list(&self) -> GitResult<Vec<SavedCheckpoint>> {
        self.query(None)
    }

    pub fn find(&self, selector: &str) -> GitResult<Option<SavedCheckpoint>> {
        let mut choices = self.query(Some(selector))?;
        if choices.len() > 1 {
            return Err(GitError::Invalid(
                "Select the checkpoint by its unique ID.".into(),
            ));
        }
        Ok(choices.pop())
    }

    pub fn save(&self, thread: Option<&str>, message: Option<&str>) -> GitResult<SavedCheckpoint> {
        let thread = thread.map(str::trim).filter(|s| !s.is_empty());
        if let Some(thread) = thread {
            let valid =
                self.db
                    .with(|c| {
                        Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads WHERE project_id = ?1 AND id = ?2)",
                params![self.project, thread], |r| r.get::<_, bool>(0),
            )?)
                    })
                    .map_err(checkpoint_db_error)?;
            if !valid {
                return Err(GitError::Invalid("Choose a thread in this project.".into()));
            }
        }
        let snapshot = Snapshot::capture(&self.dir)?;
        self.record(&snapshot, thread.unwrap_or(self.project), message)
    }

    fn record(
        &self,
        snapshot: &Snapshot<'_>,
        thread: &str,
        message: Option<&str>,
    ) -> GitResult<SavedCheckpoint> {
        if crate::evidence::checkout_key(&self.dir).as_deref() != Some(&self.key) {
            return Err(GitError::Invalid(
                "The checkout changed while saving. Try again.".into(),
            ));
        }
        let turn: i64 = self
            .db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT COALESCE(MAX(turn), 0) + 1 FROM checkpoints WHERE thread_id = ?1",
                    [thread],
                    |r| r.get(0),
                )?)
            })
            .map_err(checkpoint_db_error)?;
        // A process interruption between publishing the Git ref and saving
        // the database row must not block every subsequent save.
        let owner = checkpoint_thread(thread)?;
        let last_ref = run_git(
            &self.dir,
            &[
                "for-each-ref",
                "--sort=-version:refname",
                "--count=1",
                "--format=%(refname)",
                &format!("refs/vectocode/checkpoints/{owner}/"),
            ],
        )?;
        let last_turn = last_ref
            .trim()
            .rsplit('/')
            .next()
            .and_then(|n| n.parse::<i64>().ok())
            .unwrap_or(0);
        let turn = turn.max(last_turn.saturating_add(1));
        let message = message
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Checkpoint #{turn}"));
        let (reference, sha) = snapshot.publish(thread, turn, &message)?;
        let id = format!("ckpt_{}", uuid::Uuid::new_v4().simple());
        let now = now_ms();
        self.db.with(|c| {
            c.execute(
                "INSERT INTO checkpoints (id, project_id, checkout_key, thread_id, turn, ref_name, commit_sha, label, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![id, self.project, self.key, thread, turn, reference, sha, message, now],
            )?;
            Ok(())
        }).map_err(checkpoint_db_error)?;
        Ok(SavedCheckpoint {
            id,
            reference,
            sha,
            message,
            created_at: DateTime::from_timestamp_millis(now)
                .unwrap_or_else(Utc::now)
                .to_rfc3339(),
            legacy: false,
        })
    }

    /// Re-resolve the selection here so callers cannot supply an arbitrary Git ref.
    pub fn rewind(&self, selector: &str) -> GitResult<(SavedCheckpoint, SavedCheckpoint)> {
        let target = self
            .find(selector)?
            .ok_or_else(|| GitError::Invalid("Checkpoint not found in this checkout.".into()))?;
        if !target.reference.starts_with("refs/vectocode/checkpoints/")
            || run_git(
                &self.dir,
                &["show-ref", "--verify", "--hash", &target.reference],
            )?
            .trim()
                != target.sha
        {
            return Err(GitError::Invalid(
                "The checkpoint reference has changed.".into(),
            ));
        }
        ensure_checkout_idle(self.db, self.project, &self.dir)?;
        let snapshot = Snapshot::capture(&self.dir)?;
        snapshot.prepare_restore(&target.sha)?;
        let message = format!(
            "Before rewind · {}",
            Utc::now().format("%Y-%m-%d %H:%M:%S UTC")
        );
        let recovery = self.record(&snapshot, self.project, Some(&message))?;
        restore_with_recovery(&snapshot, &target, &recovery)?;
        Ok((target, recovery))
    }
}

fn restore_with_recovery(
    snapshot: &Snapshot<'_>,
    target: &SavedCheckpoint,
    recovery: &SavedCheckpoint,
) -> GitResult<()> {
    snapshot.restore(&target.sha, target.legacy).map_err(|error| GitError::CommandFailed(
        format!("Restore stopped. Some files may have changed. Check the folder and staging area before retrying. Your previous work is saved in {} ({}). {error}", recovery.message, recovery.id),
    ))
}

pub fn ensure_checkout_idle(db: &Db, project: &str, dir: &Path) -> GitResult<()> {
    let key = crate::evidence::checkout_key(dir)
        .ok_or_else(|| GitError::Invalid("Cannot identify this checkout.".into()))?;
    let busy = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE status = 'running'
           AND (checkout_key = ?1 OR (project_id = ?2 AND checkout_key IS NULL)))",
                params![key, project],
                |r| r.get::<_, bool>(0),
            )?)
        })
        .map_err(checkpoint_db_error)?;
    if busy {
        return Err(GitError::Invalid(
            "Wait for the active run to finish before changing this checkout.".into(),
        ));
    }
    Ok(())
}

/// Runs `git diff --no-ext-diff -c diff.external=` respecting repo/user `core.autocrlf`
/// and parses unified hunks.
pub fn get_diff(
    wt_dir: &Path,
    worktree_name: &str,
    masker: &SecretMasker,
) -> GitResult<DiffReport> {
    if !is_git_repo(wt_dir) {
        return Err(GitError::Invalid(
            "Changes are unavailable. Open a Git project first.".into(),
        ));
    }
    check_case_aliases(wt_dir, None)?;
    let unstaged_raw = diff_text(wt_dir, false, ".")?;
    let staged_raw = diff_text(wt_dir, true, ".")?;
    let untracked_count = run_git(
        wt_dir,
        &[
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
        ],
    )?
    .split_terminator('\0')
    .count();

    let mut files = parse_unified_diff(&unstaged_raw, false);
    let staged_files = parse_unified_diff(&staged_raw, true);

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

    // A tracked environment file can contain private values that have never
    // been registered in the vault. Preserve the change count, never its text.
    for (index, file) in files.iter_mut().enumerate() {
        if is_forbidden_secret_path(file.path.trim_end_matches('"')) {
            file.path = format!("Protected file {}", index + 1);
            file.status = "protected".into();
            file.hunks.clear();
            continue;
        }
        file.path = masker.mask(&file.path);
        for hunk in &mut file.hunks {
            hunk.header = masker.mask(&hunk.header);
            hunk.patch = masker.mask(&hunk.patch);
        }
    }
    Ok(DiffReport {
        worktree: worktree_name.to_string(),
        base: "HEAD".to_string(),
        files,
        untracked_count,
    })
}

fn diff_text(dir: &Path, staged: bool, path: &str) -> GitResult<String> {
    let mut args = vec![
        "--literal-pathspecs",
        "-c",
        "core.quotePath=false",
        "diff",
        "--relative",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--no-renames",
        "--unified=3",
        "--src-prefix=a/",
        "--dst-prefix=b/",
    ];
    if staged {
        args.push("--cached");
    }
    args.extend(["--", path]);
    run_git_respecting_autocrlf(dir, &args)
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
            patch_parts.append(cur_hunk_lines);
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

    // Keep any carriage return that belongs to the file, not the patch format.
    for line in raw.split_terminator('\n') {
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
                .strip_prefix("a/")
                .and_then(|pair| {
                    pair.match_indices(" b/").find_map(|(at, _)| {
                        let (a, b) = pair.split_at(at);
                        (a == &b[3..]).then_some(a)
                    })
                })
                .unwrap_or(rest)
                .to_owned();
            cur_path = Some(path);
            cur_header_lines.push(line.to_string());
        } else if line.starts_with("new file mode") {
            cur_status = "added".to_string();
            cur_header_lines.push(line.to_string());
        } else if line.starts_with("deleted file mode") {
            cur_status = "deleted".to_string();
            cur_header_lines.push(line.to_string());
        } else if line.starts_with("Binary files ") {
            cur_status = "binary".to_string();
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
            if line.starts_with('+') {
                cur_added += 1;
            } else if line.starts_with('-') {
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

/// Resolve the exact patch again on the selected path. A stale, redacted or
/// multi-file payload must never be written back to the checkout or its index.
fn current_hunk(dir: &Path, path: &str, patch: &str, staged: bool) -> GitResult<String> {
    if path.is_empty() || is_forbidden_secret_path(path) {
        return Err(GitError::Forbidden("Choose an editable file.".into()));
    }
    check_case_aliases(dir, None)?;
    workspace_child(dir, path)?;
    let raw = diff_text(dir, staged, path)?;
    if !raw.contains('\u{fffd}') {
        let patch = patch.strip_suffix('\n').unwrap_or(patch);
        for file in parse_unified_diff(&raw, staged) {
            if file.path != path {
                continue;
            }
            for hunk in file.hunks {
                let current = hunk.patch.strip_suffix('\n').unwrap_or(&hunk.patch);
                if current == patch
                    || current
                        .split_once("\n@@ ")
                        .is_some_and(|(_, body)| patch.strip_prefix("@@ ") == Some(body))
                {
                    return Ok(hunk.patch);
                }
            }
        }
    }
    Err(GitError::Invalid(
        "This section changed or contains protected text. Refresh Changes and check the file."
            .into(),
    ))
}

pub fn stage_hunk(wt_dir: &Path, path: &str, patch: &str) -> GitResult<()> {
    let current = current_hunk(wt_dir, path, patch, false)?;
    run_git_with_stdin(
        wt_dir,
        &["apply", "--cached", "--whitespace=nowarn", "-"],
        &current,
        false,
    )
}

pub fn unstage_hunk(wt_dir: &Path, path: &str, patch: &str) -> GitResult<()> {
    let current = current_hunk(wt_dir, path, patch, true)?;
    run_git_with_stdin(
        wt_dir,
        &["apply", "--cached", "-R", "--whitespace=nowarn", "-"],
        &current,
        false,
    )
}

pub fn revert_hunk(wt_dir: &Path, path: &str, patch: &str) -> GitResult<()> {
    let current = current_hunk(wt_dir, path, patch, false)?;
    // Preserve an existing LF-only file on Windows repos with core.autocrlf=true:
    // if the working-tree file currently contains LF without CRLF, disable autocrlf
    // during reverse apply so reverting a hunk never converts LF lines into CRLF.
    let preserve_lf = workspace_child(wt_dir, path)
        .ok()
        .and_then(|p| std::fs::read(p).ok())
        .is_some_and(|bytes| bytes.contains(&b'\n') && !bytes.windows(2).any(|w| w == b"\r\n"));
    run_git_with_stdin(
        wt_dir,
        &["apply", "-R", "--whitespace=nowarn", "-"],
        &current,
        preserve_lf,
    )
}

fn run_git_with_stdin(
    dir: &Path,
    args: &[&str],
    input: &str,
    force_no_autocrlf: bool,
) -> GitResult<()> {
    let mut cmd = Command::new("git");
    crate::adapters::no_window_std(&mut cmd);
    cmd.arg("-c").arg("diff.external=");
    if force_no_autocrlf {
        cmd.arg("-c").arg("core.autocrlf=false");
    }
    let mut child = cmd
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
            Component::Normal(os) if os.eq_ignore_ascii_case(std::ffi::OsStr::new(".git")) => {
                return false;
            }
            _ => {}
        }
    }
    true
}

#[cfg(any(windows, test))]
fn unavailable_windows_file(attributes: u32) -> bool {
    // Reparse points include junctions. Offline and recall attributes can
    // represent cloud placeholders whose bytes are unavailable locally.
    const REPARSE_OR_OFFLINE: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
    attributes & REPARSE_OR_OFFLINE != 0
}

fn unavailable_or_linked(metadata: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if unavailable_windows_file(metadata.file_attributes()) {
            return true;
        }
    }
    metadata.is_symlink()
}

/// Resolve a workspace child without following links into another checkout,
/// a protected file, or a shared cache. Missing suffixes are allowed for copies.
pub(crate) fn workspace_child(root: &Path, rel: &str) -> GitResult<PathBuf> {
    if !is_safe_relative_path(rel) {
        return Err(GitError::Forbidden("Path traversal is not allowed.".into()));
    }
    let mut path = root.to_owned();
    for component in Path::new(rel).components() {
        path.push(component);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if unavailable_or_linked(&meta) => {
                return Err(GitError::Forbidden(
                    "This path goes through a link or an offline file.".into(),
                ));
            }
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
    }
    Ok(path)
}

/// Build an immutable tree for Fleet integration. Keep both the real index
/// and working files intact, including changes that have yet to be staged.
pub(crate) fn candidate_tree(dir: &Path) -> GitResult<String> {
    Ok(Snapshot::capture(dir)?.files)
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
    let target = workspace_child(wt_dir, &rel)?;
    if !target.exists() || !target.is_dir() {
        return Err(GitError::Invalid(format!("Folder '{rel}' does not exist.")));
    }

    let mut entries = Vec::new();
    let mut candidate_paths = Vec::new();
    for item in std::fs::read_dir(&target)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case(".git") || unavailable_or_linked(&item.metadata()?) {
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
    if respect_gitignore
        && is_git_repo(wt_dir)
        && let Ok(out) = run_git(
            wt_dir,
            &["ls-files", "--cached", "--others", "--exclude-standard"],
        )
    {
        return out
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !is_forbidden_secret_path(s))
            .take(limit)
            .map(str::to_string)
            .collect();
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
        if name.eq_ignore_ascii_case(".git")
            || name == "node_modules"
            || name == "target"
            || entry.metadata().map_or(true, |m| unavailable_or_linked(&m))
        {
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
    let target = workspace_child(wt_dir, &rel)?;
    if !target.exists() || !target.is_file() {
        return Err(GitError::Invalid(format!("File '{rel}' was not found.")));
    }
    let meta = std::fs::metadata(&target)?;
    let size = meta.len();
    let max_bytes = 512 * 1024usize;
    // Never load an entire build or video to produce a bounded chat preview.
    use std::io::Read;
    let mut raw_bytes = Vec::new();
    std::fs::File::open(&target)?
        .take(max_bytes as u64)
        .read_to_end(&mut raw_bytes)?;
    let slice = raw_bytes.as_slice();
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
        std::fs::write(
            dir.join("README.md"),
            "# Test Repo\nline 1\nline 2\nline 3\n",
        )
        .unwrap();
        std::fs::write(dir.join(".gitignore"), "ignored.log\n.env.example\n.env\n").unwrap();
        std::fs::write(dir.join("ignored.log"), "secret log").unwrap();
        std::fs::write(dir.join(".env.example"), "APP_MODE=demo\n").unwrap();
        std::fs::write(dir.join(".env"), "REAL_SECRET=do-not-copy\n").unwrap();
        std::fs::write(dir.join(".worktreeinclude"), ".env.example\n.env\n").unwrap();
        run_git(
            &dir,
            &["add", "README.md", ".gitignore", ".worktreeinclude"],
        )
        .unwrap();
        run_git(&dir, &["commit", "-m", "init"]).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn hook_timeout_blocks_followup_and_masks_the_command_and_output() {
        let dir = init_temp_repo("vc-hook-time");
        let mask = SecretMasker::new();
        mask.add_secret("fixture-for-masking");
        let output = run_hook_command(
            &dir,
            "ShellCommand",
            "echo fixture-for-masking",
            &[],
            5,
            &mask,
        );
        assert_eq!(output.exit_code, 0);
        assert!(
            !serde_json::to_string(&output)
                .unwrap()
                .contains("fixture-for-masking")
        );
        let timeout =
            run_hook_command(&dir, "Setup", "sleep 3 && echo late > after", &[], 1, &mask);
        assert_eq!(timeout.exit_code, 124);
        assert!(timeout.blocked && timeout.output.contains("partial changes"));
        assert!(!dir.join("after").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn linked_project_selection_and_stale_worktree_labels_never_redirect_edits() {
        let repo = init_temp_repo("vc-linked");
        let sibling = repo.with_file_name(format!("linked project {}", uuid::Uuid::new_v4()));
        let name = sibling.to_str().unwrap();
        run_git(&repo, &["worktree", "add", "-b", "worktree/fix", name]).unwrap();
        let listing = list_worktrees(&sibling).unwrap();
        assert_eq!(listing[0].name, "main");
        assert_eq!(listing[0].branch, "worktree/fix");
        assert_eq!(PathBuf::from(&listing[0].path), sibling);
        assert_eq!(resolve_worktree_path(&sibling, None).unwrap(), sibling);
        run_git(&repo, &["worktree", "remove", name]).unwrap();
        run_git(&repo, &["switch", "-c", "fix"]).unwrap();
        assert!(resolve_worktree_path(&repo, Some("fix")).is_err());
        assert_eq!(resolve_worktree_path(&repo, Some("main")).unwrap(), repo);
        std::fs::remove_dir_all(&repo).unwrap();
    }

    #[test]
    fn interrupted_restore_identifies_a_reusable_safety_save() {
        let root = init_temp_repo("vc-locked-rewind");
        let db = Db::open_in_memory(&root).unwrap();
        let store = Checkpoints::open(&db, "project", &root, None).unwrap();
        let target = store.save(None, None).unwrap();
        let readme = root.join("README.md");
        std::fs::write(&readme, "keep these changes").unwrap();
        let snapshot = Snapshot::capture(&root).unwrap();
        snapshot.prepare_restore(&target.sha).unwrap();
        let backup = store
            .record(&snapshot, "project", Some("Before rewind"))
            .unwrap();
        let lock = root.join(".git/index.lock");
        std::fs::write(&lock, "busy").unwrap();
        let problem = restore_with_recovery(&snapshot, &target, &backup)
            .unwrap_err()
            .to_string();
        assert!(problem.contains("Some files may have changed"));
        assert!(problem.contains(&backup.id));
        assert_eq!(std::fs::read_to_string(&lock).unwrap(), "busy");
        std::fs::remove_file(&lock).unwrap();
        store.rewind(&backup.id).unwrap();
        assert_eq!(
            std::fs::read_to_string(readme).unwrap(),
            "keep these changes"
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn later_commits_are_not_undone_in_the_index_and_existing_turns_cannot_be_overwritten() {
        let root = init_temp_repo("vc-later");
        let db = Db::open_in_memory(&root).unwrap();
        let store = Checkpoints::open(&db, "project", &root, None).unwrap();
        let readme = root.join("README.md");
        std::fs::write(&readme, "early").unwrap();
        let target = store.save(None, None).unwrap();
        std::fs::write(&readme, "later").unwrap();
        run_git(&root, &["add", "README.md"]).unwrap();
        run_git(&root, &["commit", "-m", "Independent commit"]).unwrap();
        let later = crate::evidence::head_commit(&root);
        assert!(
            Snapshot::capture(&root)
                .unwrap()
                .publish("project", 1, "race")
                .is_err()
        );
        assert_eq!(
            run_git(&root, &["rev-parse", &target.reference])
                .unwrap()
                .trim(),
            target.sha
        );
        store.rewind(&target.id).unwrap();
        assert_eq!(crate::evidence::head_commit(&root), later);
        assert_eq!(std::fs::read_to_string(readme).unwrap(), "early");
        assert!(run_git(&root, &["diff", "--cached"]).unwrap().is_empty());
        assert_eq!(run_git(&root, &["show", ":README.md"]).unwrap(), "later");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn setup_hooks_select_the_noninteractive_platform_interpreter() {
        for (windows, shell, flag) in [(true, "cmd", "/C"), (false, "sh", "-c")] {
            let script = "echo sample with spaces";
            let cmd = hook_interpreter(windows, script);
            assert_eq!(cmd.get_program(), shell);
            assert_eq!(cmd.get_args().collect::<Vec<_>>(), [flag, script]);
        }
        #[cfg(unix)]
        {
            let result = hook_interpreter(false, "if read line; then exit 1; else exit 0; fi")
                .status()
                .unwrap();
            assert!(result.success());
        }
    }

    #[test]
    fn folded_case_conflicts_and_offline_file_attributes_are_rejected() {
        for attribute in [0x400, 0x1000, 0x40000, 0x400000] {
            assert!(unavailable_windows_file(attribute | 0x20));
        }
        assert!(!unavailable_windows_file(0x20));
        let root = init_temp_repo("vc-folded");
        let sha = run_git(&root, &["rev-parse", "HEAD:README.md"]).unwrap();
        // A second index entry can exist even on a drive unable to create
        // both names. Do not rely on the host's actual case sensitivity.
        run_git(&root, &["config", "core.ignorecase", "false"]).unwrap();
        run_git(
            &root,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{},readme.md", sha.trim()),
            ],
        )
        .unwrap();
        run_git(&root, &["config", "core.ignorecase", "true"]).unwrap();
        assert!(
            get_diff(&root, "main", &SecretMasker::new())
                .unwrap_err()
                .to_string()
                .contains("letter case")
        );
        assert!(stage_hunk(&root, "README.md", "@@").is_err());
        assert!(Snapshot::capture(&root).is_err());
        assert!(revert_hunk(&root, ".env", "@@").is_err());
        assert!(execution_dir(&root, Some("missing"), None, Some("main")).is_err());
        assert!(execution_dir(&root, Some("project"), Some(&root), Some("missing")).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn setup_failure_preserves_written_files_and_ambiguous_or_replaced_copies_are_rejected() {
        let root = init_temp_repo("vc-copies");
        let base = std::env::temp_dir().join(format!("vc-base-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&base).unwrap();
        let create = |name: &str, hooks: &[HookDefinition]| {
            create_worktree(
                &root,
                &base,
                name,
                None,
                &[],
                &[],
                &[],
                hooks,
                false,
                &[],
                &SecretMasker::new(),
                true,
            )
        };
        std::os::unix::fs::symlink(base.join("absent"), base.join("link")).unwrap();
        assert!(create("link", &[]).is_err());
        let blocked = HookDefinition {
            matcher: "*".into(),
            command: "echo saved > result.txt; exit 2".into(),
            timeout_secs: 5,
            enabled: true,
        };
        assert!(
            create("blocked", &[blocked])
                .unwrap_err()
                .to_string()
                .contains("kept")
        );
        assert_eq!(
            std::fs::read_to_string(base.join("blocked/result.txt"))
                .unwrap()
                .trim(),
            "saved"
        );
        assert!(create("blocked", &[]).is_err());
        create("first", &[]).unwrap();
        create("wt_first", &[]).unwrap();
        assert!(resolve_worktree_path(&root, Some("wt_first")).is_err());
        std::fs::rename(base.join("first"), base.join("moved")).unwrap();
        let replacement = init_temp_repo("vc-unrelated");
        std::fs::rename(replacement, base.join("first")).unwrap();
        assert!(resolve_worktree_path(&root, Some("worktree/first")).is_err());
        assert!(base.join("first/README.md").is_file());
        std::fs::remove_dir_all(base).unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn verbose_and_detached_hook_output_cannot_hold_an_invocation_open() {
        let dir = init_temp_repo("vc-hook-io");
        let mask = SecretMasker::new();
        let noisy = run_hook_command(
            &dir,
            "Setup",
            "head -c 4200000 /dev/zero; head -c 4200000 /dev/zero >&2",
            &[],
            15,
            &mask,
        );
        assert_eq!(noisy.exit_code, 0);
        assert!(noisy.stdout.ends_with("[Output truncated]"));
        assert!(noisy.stderr.ends_with("[Output truncated]"));
        let detached = run_hook_command(&dir, "Setup", "sleep 2 & exit 0", &[], 1, &mask);
        assert_eq!(detached.exit_code, 124);
        assert!(detached.blocked);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn protected_and_binary_changes_are_counted_without_offering_a_text_patch() {
        let dir = init_temp_repo("vc-protected-diff");
        std::fs::write(dir.join(".env.staging"), "TEST=private-fixture-text").unwrap();
        std::fs::write(dir.join("sample.bin"), [0, 1, 3, 7]).unwrap();
        run_git(&dir, &["add", "-f", "--", ".env.staging", "sample.bin"]).unwrap();
        let report = get_diff(&dir, "main", &SecretMasker::new()).unwrap();
        let serialized = serde_json::to_string(&report).unwrap();
        assert!(!serialized.contains("private-fixture-text"));
        assert!(!serialized.contains(".env.staging"));
        assert_eq!(report.files.len(), 2);
        assert!(report.files.iter().any(|f| f.status == "protected"));
        assert!(report.files.iter().any(|f| f.status == "binary"));
        assert!(report.files.iter().all(|f| f.hunks.is_empty()));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hunk_actions_validate_the_path_preserve_crlf_and_separate_stage_from_discard() {
        let dir = init_temp_repo("vc-live-hunk");
        let path = "café b/line test.txt";
        std::fs::create_dir(dir.join("café b")).unwrap();
        std::fs::write(dir.join(path), b"first\r\nlast\r\n").unwrap();
        run_git(&dir, &["add", path]).unwrap();
        run_git(&dir, &["commit", "-m", "CRLF fixture"]).unwrap();
        let edit = b"first\r\n+++ inserted\r\nlast\r\n";
        std::fs::write(dir.join(path), edit).unwrap();
        std::fs::write(dir.join("note.md"), "new file").unwrap();
        let report = get_diff(&dir, "main", &SecretMasker::new()).unwrap();
        assert_eq!(report.untracked_count, 1);
        assert_eq!(report.files[0].path, path);
        assert_eq!(report.files[0].added, 1);
        let patch = &report.files[0].hunks[0].patch;
        assert!(stage_hunk(&dir, "README.md", patch).is_err());
        assert!(stage_hunk(&dir, path, &patch.repeat(2)).is_err());
        assert!(stage_hunk(&dir, path, &patch.replace("inserted", "***")).is_err());
        stage_hunk(&dir, path, patch).unwrap();
        assert!(revert_hunk(&dir, path, patch).is_err());
        let staged = get_diff(&dir, "main", &SecretMasker::new()).unwrap();
        let kept = &staged.files[0].hunks[0];
        assert!(kept.staged);
        unstage_hunk(&dir, path, &kept.patch).unwrap();
        assert_eq!(std::fs::read(dir.join(path)).unwrap(), edit);
        std::fs::write(dir.join(path), "intervening change").unwrap();
        assert!(revert_hunk(&dir, path, patch).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join(path)).unwrap(),
            "intervening change"
        );
        std::fs::write(dir.join(path), edit).unwrap();
        revert_hunk(&dir, path, patch).unwrap();
        assert_eq!(std::fs::read(dir.join(path)).unwrap(), b"first\r\nlast\r\n");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn autocrlf_true_repo_reports_only_changed_lines_and_preserves_crlf_on_hunk_actions() {
        let dir = init_temp_repo("vc-autocrlf-true");
        run_git(&dir, &["config", "core.autocrlf", "true"]).unwrap();
        let file = dir.join("app.js");
        std::fs::write(&file, b"// demo\r\n").unwrap();
        // Stage and commit respecting core.autocrlf=true (LF stored in index, CRLF on disk).
        run_git_respecting_autocrlf(&dir, &["add", "app.js"]).unwrap();
        run_git_respecting_autocrlf(&dir, &["commit", "-m", "Initial autocrlf"]).unwrap();

        let edited = b"// demo\r\ndebugger;\r\nconst ok = true;\r\n";
        std::fs::write(&file, edited).unwrap();

        let report = get_diff(&dir, "main", &SecretMasker::new()).unwrap();
        assert_eq!(report.files.len(), 1);
        assert_eq!(report.files[0].path, "app.js");
        assert_eq!(
            report.files[0].added, 2,
            "untouched CRLF line must not be reported as changed"
        );
        assert_eq!(report.files[0].removed, 0);

        let patch = report.files[0].hunks[0].patch.clone();
        stage_hunk(&dir, "app.js", &patch).unwrap();
        let staged = get_diff(&dir, "main", &SecretMasker::new()).unwrap();
        assert_eq!(staged.files[0].added, 2);
        assert!(staged.files[0].hunks[0].staged);

        unstage_hunk(&dir, "app.js", &staged.files[0].hunks[0].patch).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), edited);

        revert_hunk(&dir, "app.js", &patch).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"// demo\r\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rewind_preserves_unrelated_files_and_restores_both_staged_and_working_versions() {
        let repo = init_temp_repo("vc-rewind");
        let db = Db::open_in_memory(&repo).unwrap();
        let store = Checkpoints::open(&db, "proj_a", &repo, None).unwrap();
        let write = |path: &str, text: &str| std::fs::write(repo.join(path), text).unwrap();
        let read = |path: &str| std::fs::read_to_string(repo.join(path)).unwrap();
        let head = run_git(&repo, &["rev-parse", "HEAD"]).unwrap();
        write("README.md", "staged original");
        run_git(&repo, &["add", "README.md"]).unwrap();
        write("README.md", "working original");
        write("earlier.txt", "before");
        let checkpoint = store.save(None, Some("First")).unwrap();
        assert_eq!(
            run_git(&repo, &["show", ":README.md"]).unwrap(),
            "staged original"
        );
        write("README.md", "staged later");
        run_git(&repo, &["add", "README.md"]).unwrap();
        write("README.md", "working later");
        write("earlier.txt", "after");
        write("ignored.log", "preserve ignored");
        write("private.pem", "untracked protected file");
        write("new notes.txt", "preserve new");
        std::fs::create_dir(repo.join("after")).unwrap();
        write("after/mine.txt", "preserve nested");
        let (_, recovery) = store.rewind(&checkpoint.id).unwrap();
        assert_eq!(store.list().unwrap()[0].id, recovery.id);
        assert_eq!(read("README.md"), "working original");
        assert_eq!(read("earlier.txt"), "before");
        assert_eq!(read("ignored.log"), "preserve ignored");
        assert_eq!(read("private.pem"), "untracked protected file");
        assert!(
            !run_git(&repo, &["ls-tree", "-r", "--name-only", &recovery.sha])
                .unwrap()
                .contains("private.pem")
        );
        assert_eq!(read("new notes.txt"), "preserve new");
        assert_eq!(read("after/mine.txt"), "preserve nested");
        assert_eq!(
            run_git(&repo, &["show", ":README.md"]).unwrap(),
            "staged original"
        );
        store.rewind(&recovery.id).unwrap();
        assert_eq!(read("README.md"), "working later");
        assert_eq!(read("earlier.txt"), "after");
        assert_eq!(
            run_git(&repo, &["show", ":README.md"]).unwrap(),
            "staged later"
        );
        assert_eq!(run_git(&repo, &["rev-parse", "HEAD"]).unwrap(), head);
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn rewind_blocks_ignored_collisions_missing_or_changed_refs_and_failed_backups() {
        let repo = init_temp_repo("vc-rewind-stop");
        let db = Db::open_in_memory(&repo).unwrap();
        let store = Checkpoints::open(&db, "proj_a", &repo, None).unwrap();
        let readme = repo.join("README.md");
        let conflict = repo.join("scratch");
        std::fs::write(&conflict, "earlier").unwrap();
        let checkpoint = store.save(None, None).unwrap();
        std::fs::write(&readme, "later").unwrap();
        std::fs::write(repo.join(".gitignore"), "scratch\n.env\nignored.log\n").unwrap();
        std::fs::write(&conflict, "private").unwrap();
        assert!(store.rewind(&checkpoint.id).is_err());
        assert_eq!(std::fs::read_to_string(&conflict).unwrap(), "private");
        std::fs::remove_file(&conflict).unwrap();
        std::fs::create_dir(&conflict).unwrap();
        std::fs::write(conflict.join("private"), "mine").unwrap();
        assert!(store.rewind(&checkpoint.id).is_err());
        assert!(conflict.join("private").exists());
        std::fs::remove_dir_all(&conflict).unwrap();
        db.with(|c| {
            c.execute_batch(
                "CREATE TRIGGER stop_recovery BEFORE INSERT ON checkpoints
                            BEGIN SELECT RAISE(ABORT, 'simulated write failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
        assert!(
            store
                .rewind(&checkpoint.id)
                .unwrap_err()
                .to_string()
                .contains("simulated write failure")
        );
        run_git(&repo, &["update-ref", &checkpoint.reference, "HEAD"]).unwrap();
        assert!(
            store
                .rewind(&checkpoint.id)
                .unwrap_err()
                .to_string()
                .contains("reference has changed")
        );
        run_git(&repo, &["update-ref", "-d", &checkpoint.reference]).unwrap();
        assert!(store.rewind(&checkpoint.id).is_err());
        assert_eq!(std::fs::read_to_string(readme).unwrap(), "later");
        assert_eq!(store.list().unwrap().len(), 1);
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn failed_indexing_and_active_runs_leave_the_checkout_alone() {
        let repo = init_temp_repo("vc-safe-failures");
        let db = Db::open_in_memory(&repo).unwrap();
        let store = Checkpoints::open(&db, "proj_a", &repo, None).unwrap();
        let saved = store.save(None, None).unwrap();
        let readme = repo.join("README.md");
        std::fs::write(&readme, "changed").unwrap();
        run_git(&repo, &["update-index", "--skip-worktree", "README.md"]).unwrap();
        assert!(store.save(None, None).is_err());
        assert!(store.rewind(&saved.id).is_err());
        run_git(&repo, &["update-index", "--no-skip-worktree", "README.md"]).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO runs (id, project_id, thread_id, started_at, status, checkout_key)
                       VALUES ('r1','proj_a','thr',1,'running',?1)",
                [&store.key],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(
            store
                .rewind(&saved.id)
                .unwrap_err()
                .to_string()
                .contains("active run")
        );
        assert_eq!(std::fs::read_to_string(readme).unwrap(), "changed");
        assert_eq!(store.list().unwrap().len(), 1);
        // Recover after a crash left a Git ref but no matching database row.
        run_git(
            &repo,
            &["update-ref", "refs/vectocode/checkpoints/proj_a/2", "HEAD"],
        )
        .unwrap();
        let next = store.save(None, None).unwrap();
        assert_eq!(next.reference, "refs/vectocode/checkpoints/proj_a/3");
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn old_checkpoints_remain_recoverable_only_in_their_project() {
        let repo = init_temp_repo("vc-legacy-checkpoint");
        let db = Db::open_in_memory(&repo).unwrap();
        let sha = crate::evidence::head_commit(&repo).unwrap();
        let reference = "refs/vectocode/checkpoints/thr_1/1";
        run_git(&repo, &["update-ref", reference, &sha]).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, created_at, updated_at)
                        VALUES ('thr_1','proj_old','Earlier',0,0)",
                [],
            )?;
            c.execute(
                "INSERT INTO checkpoints (id,thread_id,turn,ref_name,commit_sha,label,created_at)
                        VALUES ('old','thr_1',1,?1,?2,'Before upgrade',0)",
                params![reference, sha],
            )?;
            Ok(())
        })
        .unwrap();
        let other = Checkpoints::open(&db, "proj_new", &repo, None).unwrap();
        assert!(other.list().unwrap().is_empty());
        assert!(other.rewind(reference).is_err());
        assert!(other.save(Some("thr_1"), None).is_err());
        let store = Checkpoints::open(&db, "proj_old", &repo, None).unwrap();
        assert!(store.list().unwrap()[0].legacy);
        std::fs::write(repo.join("README.md"), "later").unwrap();
        let (_, backup) = store.rewind("old").unwrap();
        assert!(
            std::fs::read_to_string(repo.join("README.md"))
                .unwrap()
                .contains("Test Repo")
        );
        store.rewind(&backup.id).unwrap();
        assert_eq!(
            std::fs::read_to_string(repo.join("README.md")).unwrap(),
            "later"
        );
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn removing_a_safe_copy_refuses_local_or_ignored_work_and_keeps_committed_history() {
        let repo = init_temp_repo("vc-remove");
        let base = repo
            .parent()
            .unwrap()
            .join(format!("vc-copy-{}", uuid::Uuid::new_v4()));
        let masker = SecretMasker::new();
        let (wt, _, _) = create_worktree(
            &repo,
            &base,
            "feature",
            None,
            &[],
            &[],
            &[],
            &[],
            true,
            &[],
            &masker,
            false,
        )
        .unwrap();
        let dir = PathBuf::from(&wt.path);
        let remove = || remove_worktree(&repo, &wt.id, &[], true, &[], &masker);
        assert!(remove_worktree(&repo, "main", &[], true, &[], &masker).is_err());
        std::fs::write(dir.join("ignored.log"), "mine").unwrap();
        assert!(remove().is_err());
        assert!(dir.join("ignored.log").exists());
        std::fs::remove_file(dir.join("ignored.log")).unwrap();
        std::fs::write(dir.join("new.txt"), "mine").unwrap();
        assert!(remove().is_err());
        run_git(&dir, &["add", "new.txt"]).unwrap();
        assert!(remove().is_err());
        run_git(&dir, &["commit", "-m", "save work"]).unwrap();
        run_git(&repo, &["worktree", "lock", &wt.path]).unwrap();
        assert!(remove().is_err());
        assert!(dir.join("new.txt").exists());
        run_git(&repo, &["worktree", "unlock", &wt.path]).unwrap();
        run_git(&dir, &["update-index", "--assume-unchanged", "new.txt"]).unwrap();
        std::fs::write(dir.join("new.txt"), "hidden work").unwrap();
        assert!(remove().is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("new.txt")).unwrap(),
            "hidden work"
        );
        std::fs::write(dir.join("new.txt"), "mine").unwrap();
        run_git(&dir, &["update-index", "--no-assume-unchanged", "new.txt"]).unwrap();
        remove().unwrap();
        assert_eq!(
            run_git(&repo, &["show", "worktree/feature:new.txt"]).unwrap(),
            "mine"
        );
        std::fs::remove_dir_all(base).unwrap();
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn file_access_and_worktree_copy_do_not_follow_links() {
        use std::os::unix::fs::symlink;
        let repo = init_temp_repo("vc-links");
        let src = repo.join("src");
        let dst = repo.join("dst");
        std::fs::create_dir(&src).unwrap();
        std::fs::create_dir(&dst).unwrap();
        symlink(&repo, src.join("outside")).unwrap();
        symlink(&repo, dst.join("linked")).unwrap();
        std::fs::write(src.join("linked"), "mine").unwrap();
        assert!(list_files(&src, "outside", false).is_err());
        assert!(read_file_content(&src, "outside/README.md", &SecretMasker::new()).is_err());
        let patterns = vec!["outside/README.md".into(), "linked".into()];
        assert!(copy_worktree_includes(&src, &dst, &patterns).is_empty());
        assert!(link_shared_cache_paths(&src, &dst, &patterns).is_empty());
        assert!(!dst.join("outside").exists());
        assert!(dst.join("linked").is_symlink());
        std::fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn worktree_includes_hooks_diff_hunk_and_checkpoint_rewind() {
        let repo = init_temp_repo("vc-git-test");
        let wt_base = repo
            .parent()
            .unwrap()
            .join(format!("vc-wts-{}", uuid::Uuid::new_v4()));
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
        let db = Db::open_in_memory(&wt_base).unwrap();
        let store = Checkpoints::open(&db, "proj_1", &repo, Some(&wt.name)).unwrap();
        let snapshot = store.save(None, Some("before edit")).unwrap();
        assert_eq!(snapshot.reference, "refs/vectocode/checkpoints/proj_1/1");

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
        store.rewind(&snapshot.reference).unwrap();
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
