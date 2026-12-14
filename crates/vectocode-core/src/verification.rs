//! Local, revision-bound verification shared by all run modes.
//! Discover recipes without running them. Executing project code or requesting
//! an extra model call always requires a separate, scoped user decision.
use crate::db::{Db, DbResult};
use crate::evidence::{check_candidate, review_fingerprint};
use crate::git::execution_dir;
use crate::routing::Target;
use crate::vault::SecretMasker;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Check {
    kind: String,
    status: String,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exit_code: Option<i32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Review {
    status: String,
    reason: String,
    required: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    reviewer: Option<Target>,
}

impl Default for Review {
    fn default() -> Self {
        Self {
            status: "off".into(),
            reason: "Independent review was not requested.".into(),
            required: false,
            reviewer: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    run_id: String,
    worker: Option<String>,
    worktree: String,
    revision: Option<String>,
    freshness: String,
    checks: Vec<Check>,
    review: Review,
    diff_check: String,
    checked_at: String,
}

#[derive(Debug)]
struct Owner {
    project: String,
    thread: String,
    root: Option<PathBuf>,
    shield: String,
    status: String,
}

impl Owner {
    fn dir(&self, db: &Db, wt: &str) -> Option<PathBuf> {
        execution_dir(
            &db.data_dir,
            Some(&self.project),
            self.root.as_deref(),
            Some(wt),
        )
        .ok()
    }
}

fn setup(db: &Db) -> DbResult<()> {
    db.with(|c| {
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS run_checks(
            run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,
            worker TEXT NOT NULL DEFAULT '',
            baseline TEXT, report_json TEXT, review_json TEXT,
            PRIMARY KEY(run_id,worker));",
        )?;
        Ok(())
    })
}

fn owner(db: &Db, id: &str) -> Result<Owner, String> {
    db.with(|c| Ok(c.query_row("SELECT r.project_id,r.thread_id,p.path,t.shield_mode,r.status
        FROM runs r JOIN threads t ON r.thread_id=t.id AND r.project_id=t.project_id
        LEFT JOIN projects p ON p.id=r.project_id
        WHERE r.id=?1 AND t.archived=0 AND (p.archived=0 OR (r.project_id='default' AND p.id IS NULL))",[id],
        |r|Ok(Owner{project:r.get(0)?,thread:r.get(1)?,root:r.get::<_,Option<String>>(2)?.map(Into::into),shield:r.get(3)?,status:r.get(4)?}))?))
        .map_err(|_|"This run is unavailable. Open the current project and task.".into())
}

fn storage_error(_: impl std::fmt::Display) -> String {
    "Could not save or recover verification. Refresh the task.".into()
}

pub fn baseline(db: &Db, run_id: &str, worker: Option<&str>, cwd: &Path) {
    let before = review_fingerprint(cwd);
    if let Err(error)=setup(db).and_then(|()|db.with(|c|{
        c.execute("INSERT INTO run_checks(run_id,worker,baseline) VALUES(?1,?2,?3)
        ON CONFLICT(run_id,worker) DO UPDATE SET baseline=excluded.baseline WHERE baseline IS NULL AND report_json IS NULL",
        params![run_id,worker.unwrap_or_default(),before])?;
        Ok(())
    })){
        tracing::warn!(%error,"Verification baseline unavailable");
    }
}

pub fn request_review(db: &Db, run_id: &str, reviewer: Option<&Target>) -> Result<(), String> {
    let review = Review {
        status: "pending".into(),
        reason: "Confirm a fresh read-only review of the finished version.".into(),
        reviewer: reviewer.cloned(),
        required: false,
    };
    setup(db).and_then(|()|db.with(|c|{
        c.execute("INSERT INTO run_checks(run_id,worker,review_json) VALUES(?1,'',?2)
           ON CONFLICT(run_id,worker) DO UPDATE SET review_json=excluded.review_json WHERE review_json IS NULL",
           params![run_id,json!(review).to_string()])?;
        Ok(())
    })).map_err(storage_error)
}

pub async fn evaluate(
    db: &Db,
    run_id: &str,
    worker: Option<&str>,
    worktree: &str,
    cwd: &Path,
    base: Option<&str>,
    masker: &SecretMasker,
) {
    let git = check_candidate(cwd, base, masker).await;
    let db = db.clone();
    let (id, worker, wt, dir) = (
        run_id.to_owned(),
        worker.map(str::to_owned),
        worktree.to_owned(),
        cwd.to_owned(),
    );
    let masker = masker.clone();
    let result = tokio::task::spawn_blocking(move || {
        setup(&db)?;
        let key = worker.as_deref().unwrap_or_default();
        let baseline = db.with(|c| {
            Ok(c.query_row(
                "SELECT baseline FROM run_checks WHERE run_id=?1 AND worker=?2",
                params![id, key],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
        })?;
        let revision = review_fingerprint(&dir);
        let unchanged = revision.is_some() && baseline == revision;
        let mut checks = discover(&dir, unchanged, revision.is_some());
        if !unchanged {
            for rule in crate::vectocheck::rules(&dir, &masker) {
                let outcome = rule["status"].as_str().unwrap_or("unavailable");
                let path = rule["path"].as_str().unwrap_or("Project rule");
                checks.push(Check {
                    kind: "VectoCheck".into(),
                    status: if outcome == "verified" {
                        "passed"
                    } else if outcome == "refuted" {
                        "failed"
                    } else {
                        "blocked"
                    }
                    .into(),
                    reason: format!(
                        "{path} · {outcome}. Rule only. Open Code Review for the current evidence."
                    ),
                    command: None,
                    exit_code: None,
                });
            }
        }
        let report = Report {
            run_id: id.clone(),
            worker: worker.clone(),
            worktree: wt,
            revision,
            freshness: "current".into(),
            checks,
            review: Review::default(),
            diff_check: git.summary,
            checked_at: git.checked_at,
        };
        db.with(|c| {
            c.execute(
                "INSERT INTO run_checks(run_id,worker,report_json) VALUES(?1,?2,?3)
                ON CONFLICT(run_id,worker) DO UPDATE SET report_json=excluded.report_json",
                params![id, key, json!(report).to_string()],
            )?;
            Ok(())
        })
    })
    .await;
    if !matches!(result, Ok(Ok(()))) {
        tracing::warn!("Could not record verification evidence");
    }
}

fn load(db: &Db, id: &str) -> Result<Vec<Report>, String> {
    setup(db).map_err(storage_error)?;
    let rows=db.with(|c|{
        let mut stmt=c.prepare("SELECT report_json,review_json FROM run_checks WHERE run_id=?1 AND report_json IS NOT NULL ORDER BY worker")?;
        Ok(stmt.query_map([id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?)))?.collect::<Result<Vec<_>,_>>()?)
    }).map_err(storage_error)?;
    rows.into_iter()
        .map(|(report, review)| {
            let mut r: Report = serde_json::from_str(&report).map_err(storage_error)?;
            if let Some(raw) = review {
                r.review = serde_json::from_str(&raw).map_err(storage_error)?;
            }
            Ok(r)
        })
        .collect()
}

pub fn reports(db: &Db, id: &str) -> Result<Value, String> {
    let owner = owner(db, id)?;
    let mut rows = load(db, id)?;
    for r in &mut rows {
        let now = owner
            .dir(db, &r.worktree)
            .as_deref()
            .and_then(review_fingerprint);
        if now.is_none() || r.revision.is_none() || now != r.revision {
            r.freshness = if now.is_some() && r.revision.is_some() {
                "stale"
            } else {
                "unavailable"
            }
            .into();
            for c in &mut r.checks {
                c.command = None;
            }
        }
    }
    Ok(json!({"reports":rows}))
}

// Only recognized fixed commands can be launched. A manifest merely advertises
// an entry point. Its script is never interpreted by the workbench.
fn recipe(dir: &Path, kind: &str) -> Option<String> {
    let rust = crate::git::workspace_child(dir, "Cargo.toml")
        .ok()
        .is_some_and(|p| p.is_file());
    for prefix in ["", "ui/"] {
        let name = format!("{prefix}package.json");
        let Ok(path) = crate::git::workspace_child(dir, &name) else {
            continue;
        };
        if !path.is_file() || path.metadata().ok()?.len() > 512 * 1024 {
            continue;
        }
        let Some(data) = std::fs::read(&path)
            .ok()
            .and_then(|s| serde_json::from_slice::<Value>(&s).ok())
        else {
            continue;
        };
        let keys: &[&str] = match kind {
            "build" => &["build"],
            "lint" => &["lint", "typecheck"],
            "tests" => &["test:ci", "test"],
            "ui" => &["test:ui", "test:visual", "test:e2e"],
            "ux" => &["test:ux", "test:a11y"],
            _ => return None,
        };
        for name in keys {
            if data["scripts"][name]
                .as_str()
                .is_some_and(|v| !v.trim().is_empty())
            {
                let opt = if prefix.is_empty() {
                    ""
                } else {
                    "--prefix ui "
                };
                return Some(format!("npm {opt}run {name}"));
            }
        }
    }
    if !rust {
        return None;
    }
    match kind {
        "lint" => Some("cargo clippy --locked --offline --all-targets".into()),
        "build" => Some("cargo build --locked --offline".into()),
        "tests" => Some("cargo test --locked --offline".into()),
        _ => None,
    }
}

fn discover(dir: &Path, unchanged: bool, available: bool) -> Vec<Check> {
    ["lint","build","tests","ui","ux"].into_iter().map(|kind|{
        let mut command=None;
        let (status,reason)=if !available {
            ("blocked","Cannot identify this version safely. Check the working copy and files.")
        }else if unchanged{
            ("inapplicable","The working copy matches the pre-run snapshot. No file change was detected.")
        }else{
            command=recipe(dir,kind);
            if command.is_some(){
                ("pending","Review and confirm this project command before running it.")
            }else if kind=="ux"{
                ("pending","Check the affected user journey, keyboard access, recovery and wording. Record what you observed.")
            }else{
                ("blocked","No supported project check found. Add the missing recipe and verify the next candidate.")
            }
        };
        Check{kind:kind.into(),status:status.into(),reason:reason.into(),command,exit_code:None}
    }).collect()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Action {
    project_id: String,
    thread_id: String,
    worker: Option<String>,
    revision: String,
    action: String,
    #[serde(default)]
    confirmed: bool,
    kind: Option<String>,
    passed: Option<bool>,
    note: Option<String>,
    reviewer: Option<Target>,
}

use crate::orchestrator::HeavyBuildLimiter;
use crate::settings::SettingsStore;
use std::sync::{Arc, Mutex, OnceLock};
mod review;
pub use review::workspace_opinion;

fn action_guard(key: &str) -> Result<tokio::sync::OwnedMutexGuard<()>, String> {
    // Keep at most one active decision per checkout, including double clicks.
    type Active = std::collections::HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>;
    static BUSY: OnceLock<Mutex<Active>> = OnceLock::new();
    let mut live = BUSY
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    live.retain(|_, v| v.strong_count() > 0);
    let claim = live.get(key).and_then(|e| e.upgrade()).unwrap_or_default();
    live.insert(key.into(), Arc::downgrade(&claim));
    claim
        .try_lock_owned()
        .map_err(|_| "A check is already running here. Refresh its status.".into())
}

// Only checks already discovered by the workbench can enter a timed goal.
// Changing a test recipe or checkout requires another explicit review.
pub(crate) fn goal_checks(dir: &Path) -> Result<(Vec<String>, String), String> {
    use sha2::{Digest, Sha256};
    let tests = recipe(dir, "tests")
        .ok_or("Add a project test script or a Rust test suite before running a timed goal.")?;
    let checks: Vec<_> = [
        recipe(dir, "build"),
        Some(tests),
        recipe(dir, "ui"),
        recipe(dir, "ux"),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut hash = Sha256::new();

    hash.update(crate::evidence::head_commit(dir).ok_or_else(stale)?);
    hash.update(serde_json::json!(checks).to_string());
    for path in [
        "package.json",
        "ui/package.json",
        "Cargo.toml",
        "Cargo.lock",
        ".npmrc",
        "ui/.npmrc",
        ".cargo/config.toml",
    ] {
        if !dir.join(path).exists() {
            continue;
        }
        let file = crate::git::workspace_child(dir, path).map_err(|_| stale())?;
        if file.metadata().map_err(|_| stale())?.len() > 4 * 1024 * 1024 {
            return Err(stale());
        }
        hash.update(path);
        hash.update(Sha256::digest(std::fs::read(file).map_err(|_| stale())?));
    }
    Ok((checks, format!("{:x}", hash.finalize())))
}

fn execute(dir: &Path, command: &str, revision: &str) -> Result<(i32, u128), String> {
    execute_check(dir, command, revision, 120, || false).map(|(code, ms, _)| (code, ms))
}

pub(crate) fn execute_check(
    dir: &Path,
    command: &str,
    revision: &str,
    seconds: u64,
    stopped: impl Fn() -> bool,
) -> Result<(i32, u128, String), String> {
    let mut args = command.split_whitespace();
    let bin = args.next().ok_or("Missing project check.")?;
    let resolved = crate::adapters::resolve_bin_path(bin)
        .ok_or("The project tool could not be started or monitored. Check the installation.")?;
    #[cfg(windows)]
    let mut cmd = {
        let is_batch = resolved
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
        if is_batch {
            let mut c = std::process::Command::new("cmd.exe");
            c.arg("/D").arg("/C").arg(&resolved);
            c
        } else {
            std::process::Command::new(&resolved)
        }
    };
    #[cfg(not(windows))]
    let mut cmd = std::process::Command::new(&resolved);
    crate::adapters::no_window_std(&mut cmd);
    cmd.args(args)
        .current_dir(dir)
        .stdin(std::process::Stdio::null())
        .env_clear();
    // Do not bring API keys, project variables or vault entries into checks.
    for k in [
        "PATH",
        "SystemDrive",
        "SystemRoot",
        "WINDIR",
        "ComSpec",
        "PATHEXT",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "TMPDIR",
        "HOME",
        "USERPROFILE",
        "CARGO_HOME",
        "RUSTUP_HOME",
    ] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    cmd.env("CI", "true")
        .env("CARGO_NET_OFFLINE", "true")
        .env("npm_config_offline", "true")
        .env("npm_config_audit", "false")
        .env("npm_config_update_notifier", "false");
    if review_fingerprint(dir).as_deref() != Some(revision) {
        return Err(stale());
    }
    let start = std::time::Instant::now();
    if stopped() {
        return Err(stale());
    }
    let (code, out, err) = crate::git::wait_for_hook_until(cmd, seconds, stopped).map_err(|e| {
        if e.kind() == std::io::ErrorKind::TimedOut {
            "The check timed out or was stopped. Its outcome is unknown."
        } else {
            "The project tool could not be started or monitored. Check the installation."
        }
    })?;
    let mut tail: Vec<_> = out.chars().chain(err.chars()).rev().take(1200).collect();
    tail.reverse();
    Ok((
        code,
        start.elapsed().as_millis(),
        tail.into_iter().collect(),
    ))
}

fn stale() -> String {
    "This result or its working copy changed. Verify the current task before continuing.".into()
}

pub async fn decide(
    db: &Db,
    settings: &SettingsStore,
    masker: &SecretMasker,
    limiter: &HeavyBuildLimiter,
    id: &str,
    a: Action,
) -> Result<(), String> {
    if !a.confirmed || a.revision.is_empty() {
        return Err("Confirm the check on this exact version.".into());
    }
    let owner = owner(db, id)?;
    if owner.project != a.project_id || owner.thread != a.thread_id || owner.status != "completed" {
        return Err(stale());
    }
    let mut report = load(db, id)?
        .into_iter()
        .find(|r| r.worker == a.worker)
        .ok_or_else(stale)?;
    let dir = owner.dir(db, &report.worktree).ok_or_else(stale)?;
    let key = crate::evidence::checkout_key(&dir).ok_or_else(stale)?;
    let _guard = action_guard(&key)?;
    if report.revision.as_ref() != Some(&a.revision)
        || review_fingerprint(&dir).as_ref() != Some(&a.revision)
    {
        return Err(stale());
    }
    let busy=db.with(|c|Ok(c.query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE status='running' AND (checkout_key=?1 OR thread_id=?2))",params![key,owner.thread],|row|row.get::<_,bool>(0))?)).map_err(storage_error)?;
    if busy {
        return Err("Wait for the running task to finish before checking the files.".into());
    }
    let resolved = settings.resolve(Some(&owner.project), owner.root.as_deref());
    let cap = resolved.effective["ramHeavyBuildCap"]
        .as_u64()
        .unwrap_or(1)
        .clamp(1, u64::from(crate::settings::MAX_HEAVY_TASKS)) as u32;
    let _permit = limiter
        .try_acquire(cap)
        .ok_or("The build limit is busy. Try again after a running task finishes.")?;
    match a.action.as_str() {
        "run" => {
            let check = report
                .checks
                .iter_mut()
                .find(|r| Some(&r.kind) == a.kind.as_ref())
                .ok_or_else(stale)?;
            let command = check
                .command
                .clone()
                .ok_or("This check has no approved project command.")?;
            if recipe(&dir, &check.kind).as_deref() != Some(command.as_str()) {
                return Err(stale());
            }
            let locked = resolved
                .provenance
                .get("shieldMode")
                .is_some_and(|v| matches!(v.as_str(), "managed" | "cli"));
            if locked && resolved.effective["shieldMode"] == "Plan"
                || crate::commands::verification_blocked(
                    &command,
                    &owner.shield,
                    &resolved.effective["permissions"],
                )
            {
                return Err("Permissions block this project command.".into());
            }
            let candidate = dir.clone();
            let revision = a.revision.clone();
            let observed =
                tokio::task::spawn_blocking(move || execute(&candidate, &command, &revision))
                    .await
                    .map_err(|_| stale())?;
            match observed {
                Ok((code, duration)) => {
                    check.exit_code = Some(code);
                    if check.kind == "ux" && code == 0 {
                        check.status = "pending".into();
                        check.reason = format!(
                            "The automated UX command exited successfully in {duration} ms. Review the user experience before accepting it."
                        );
                    } else {
                        check.status = if code == 0 { "passed" } else { "failed" }.into();
                        check.reason = format!(
                            "The listed command exited with code {code} after {duration} ms. This records the command outcome only."
                        );
                    }
                }
                Err(reason) => {
                    check.exit_code = None;
                    check.status = "blocked".into();
                    check.reason = reason;
                }
            }
        }
        "ux" => {
            let check = report
                .checks
                .iter_mut()
                .find(|r| r.kind == "ux")
                .ok_or_else(stale)?;
            if check.status == "inapplicable"
                || check.command.is_some() && check.exit_code != Some(0)
            {
                return Err("Complete the user experience check first.".into());
            }
            let note = a
                .note
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty() && v.len() <= 1000)
                .ok_or("Describe the user journey you checked in up to 1000 characters.")?;
            check.status = if a.passed.ok_or("Choose an outcome.")? {
                "passed"
            } else {
                "failed"
            }
            .into();
            check.reason = format!("Manual review · {}", masker.mask(note));
        }
        "waive" | "review"
            if report.worker.is_none()
                && matches!(report.review.status.as_str(), "pending" | "failed") =>
        {
            if a.action == "waive" {
                if report.review.required {
                    return Err("This review is required.".into());
                }
                report.review.status = "waived".into();
                report.review.reason =
                    "You waived this optional review. No opinion was recorded.".into();
            } else {
                review::perform(db, &dir, &resolved, masker, &mut report, a.reviewer).await?;
            }
        }
        _ => return Err("This action is unavailable for the selected result.".into()),
    }
    let current = owner
        .dir(db, &report.worktree)
        .as_deref()
        .and_then(review_fingerprint);
    if current.as_ref() != Some(&a.revision) {
        return Err(stale());
    }
    report.checked_at = chrono::Utc::now().to_rfc3339();
    let review = if report.review.status != "off" {
        Some(json!(report.review).to_string())
    } else {
        None
    };
    let recorded = db
        .with(|c| {
            Ok(c.execute(
                "UPDATE run_checks SET report_json=?1,review_json=coalesce(?2,review_json)
        WHERE run_id=?3 AND worker=?4 AND json_extract(report_json,'$.revision')=?5",
                params![
                    json!(report).to_string(),
                    review,
                    id,
                    a.worker.as_deref().unwrap_or_default(),
                    a.revision
                ],
            )?)
        })
        .map_err(storage_error)?;
    if recorded != 1 {
        return Err(stale());
    }
    Ok(())
}

#[cfg(test)]
mod tests;
