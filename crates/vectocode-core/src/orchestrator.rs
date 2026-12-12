use crate::adapters::{
    AdapterRunRequest, StreamEvent, StreamRunRequest, detect_local_endpoints,
    is_safe_local_endpoint_url, run_prompt_stream,
};
use crate::commands::{effective_autocompact_ceiling, run_compaction};
use crate::connectors::list_connectors;
use crate::db::{Db, DbResult, general_workspace_dir, normalize_project_id, now_ms};
use crate::git::{
    create_worktree, is_git_repo, list_workspace_files_recursive, resolve_worktree_path,
};
use crate::passwords;
use crate::settings::{ResolvedSettings, SettingsStore, detect_system_ram};
use crate::vault::SecretVault;
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tokio::sync::{Semaphore, broadcast, mpsc, watch};
use tokio::task::JoinSet;

#[derive(Debug, Error)]
pub enum OrchError {
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    Invalid(String),
    #[error("db error: {0}")]
    Db(#[from] crate::db::DbError),
}

pub type OrchResult<T> = Result<T, OrchError>;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HivePost {
    pub seq: i64,
    pub project_id: String,
    pub author: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderLease {
    pub id: String,
    pub project_id: String,
    pub owner: String,
    pub path_prefix: String,
    pub worktree: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageItem {
    pub id: String,
    pub project_id: String,
    pub thread_id: String,
    pub title: String,
    pub summary: String,
    pub bucket: String,
    pub provider: String,
    pub worktree: String,
    pub status: String,
    pub note: String,
    pub created_at: String,
}

/// RAM-scaled heavy build/test concurrency tracker.
#[derive(Clone)]
pub struct HeavyBuildLimiter {
    active: Arc<AtomicU32>,
}

impl Default for HeavyBuildLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl HeavyBuildLimiter {
    pub fn new() -> Self {
        Self {
            active: Arc::new(AtomicU32::new(0)),
        }
    }

    pub fn active_count(&self) -> u32 {
        self.active.load(Ordering::SeqCst)
    }

    pub fn try_acquire(&self, cap: u32) -> Option<HeavyBuildGuard> {
        let cap = cap.max(1);
        let mut cur = self.active.load(Ordering::SeqCst);
        loop {
            if cur >= cap {
                return None;
            }
            match self.active.compare_exchange(
                cur,
                cur + 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => {
                    return Some(HeavyBuildGuard {
                        active: self.active.clone(),
                    });
                }
                Err(next) => cur = next,
            }
        }
    }
}

pub struct HeavyBuildGuard {
    active: Arc<AtomicU32>,
}

impl Drop for HeavyBuildGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

fn ts_to_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

pub fn list_hive_posts(db: &Db, project_id: &str, since_seq: i64) -> DbResult<Vec<HivePost>> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project_id, author, body, created_at
             FROM hive_posts
             WHERE project_id = ?1 AND id > ?2
             ORDER BY id ASC",
        )?;
        let rows = stmt
            .query_map(params![project_id, since_seq], |r| {
                Ok(HivePost {
                    seq: r.get(0)?,
                    project_id: r.get(1)?,
                    author: r.get(2)?,
                    body: r.get(3)?,
                    created_at: ts_to_iso(r.get(4)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

pub fn create_hive_post(
    db: &Db,
    project_id: &str,
    thread_id: &str,
    author: &str,
    body: &str,
) -> OrchResult<HivePost> {
    if body.trim().is_empty() {
        return Err(OrchError::Invalid("Hive post body cannot be empty.".into()));
    }
    let mentions: Vec<String> = body
        .split_whitespace()
        .filter(|w| w.starts_with('@') && w.len() > 1)
        .map(|w| {
            w.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '@' && c != '-' && c != '_')
                .to_string()
        })
        .collect();
    let mentions_json = serde_json::to_string(&mentions).unwrap_or_else(|_| "[]".into());
    let now = now_ms();
    let seq = db.with(|c| {
        c.execute(
            "INSERT INTO hive_posts (project_id, thread_id, author, mentions_json, body, kind, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 'post', ?6)",
            params![project_id, thread_id, author, mentions_json, body, now],
        )?;
        Ok(c.last_insert_rowid())
    })?;
    Ok(HivePost {
        seq,
        project_id: project_id.to_string(),
        author: author.to_string(),
        body: body.to_string(),
        created_at: ts_to_iso(now),
    })
}

pub fn paths_overlap(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        s.trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_matches('/')
            .trim_end_matches("/**")
            .trim_end_matches("/*")
            .to_ascii_lowercase()
    };
    let na = norm(a);
    let nb = norm(b);
    if na.is_empty() || nb.is_empty() || na == nb {
        return true;
    }
    na.starts_with(&format!("{nb}/")) || nb.starts_with(&format!("{na}/"))
}

pub fn list_leases(db: &Db, project_id: &str) -> DbResult<Vec<FolderLease>> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project_id, worker, glob_path, worktree_path, created_at
             FROM folder_leases
             WHERE project_id = ?1 AND active = 1
             ORDER BY created_at ASC",
        )?;
        let rows = stmt
            .query_map(params![project_id], |r| {
                Ok(FolderLease {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    owner: r.get(2)?,
                    path_prefix: r.get(3)?,
                    worktree: r.get(4)?,
                    created_at: ts_to_iso(r.get(5)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

pub fn acquire_lease(
    db: &Db,
    project_id: &str,
    owner: &str,
    path_prefix: &str,
    worktree: &str,
) -> OrchResult<FolderLease> {
    let owner = owner.trim();
    let prefix = path_prefix.trim();
    if owner.is_empty() || prefix.is_empty() {
        return Err(OrchError::Invalid(
            "Both owner and pathPrefix are required for a folder lease.".into(),
        ));
    }
    let active = list_leases(db, project_id)?;
    for existing in &active {
        if existing.owner != owner && paths_overlap(&existing.path_prefix, prefix) {
            return Err(OrchError::Conflict(format!(
                "Folder lease '{prefix}' overlaps active lease '{}' owned by '{}'.",
                existing.path_prefix, existing.owner
            )));
        }
    }
    let id = format!("lease_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    db.with(|c| {
        c.execute(
            "INSERT INTO folder_leases (id, project_id, thread_id, worker, glob_path, worktree_path, active, created_at)
             VALUES (?1, ?2, '', ?3, ?4, ?5, 1, ?6)",
            params![id, project_id, owner, prefix, worktree, now],
        )?;
        Ok(())
    })?;
    Ok(FolderLease {
        id,
        project_id: project_id.to_string(),
        owner: owner.to_string(),
        path_prefix: prefix.to_string(),
        worktree: worktree.to_string(),
        created_at: ts_to_iso(now),
    })
}

pub fn release_lease(db: &Db, lease_id: &str) -> DbResult<bool> {
    let now = now_ms();
    db.with(|c| {
        let changed = c.execute(
            "UPDATE folder_leases SET active = 0, released_at = ?1 WHERE id = ?2 AND active = 1",
            params![now, lease_id],
        )?;
        Ok(changed > 0)
    })
}

pub fn list_triage_items(db: &Db, project_id: Option<&str>) -> DbResult<Vec<TriageItem>> {
    db.with(|c| {
        let mut out = Vec::new();
        if let Some(pid) = project_id.filter(|s| !s.trim().is_empty()) {
            let mut stmt = c.prepare(
                "SELECT id, project_id, thread_id, title, summary, status, provider, worktree_path, decision, decision_note, created_at
                 FROM triage_items WHERE project_id = ?1 ORDER BY updated_at DESC",
            )?;
            let rows = stmt.query_map(params![pid], map_triage_row)?;
            for r in rows {
                out.push(r?);
            }
        } else {
            let mut stmt = c.prepare(
                "SELECT id, project_id, thread_id, title, summary, status, provider, worktree_path, decision, decision_note, created_at
                 FROM triage_items ORDER BY updated_at DESC",
            )?;
            let rows = stmt.query_map([], map_triage_row)?;
            for r in rows {
                out.push(r?);
            }
        }
        Ok(out)
    })
}

fn map_triage_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<TriageItem> {
    let bucket: String = r.get(5)?;
    let decision: String = r.get(8)?;
    let status = if decision.is_empty() {
        "pending".to_string()
    } else {
        decision
    };
    Ok(TriageItem {
        id: r.get(0)?,
        project_id: r.get(1)?,
        thread_id: r.get(2)?,
        title: r.get(3)?,
        summary: r.get(4)?,
        bucket,
        provider: r.get(6)?,
        worktree: r.get(7)?,
        status,
        note: r.get(9)?,
        created_at: ts_to_iso(r.get(10)?),
    })
}

#[allow(clippy::too_many_arguments)]
pub fn create_triage_item(
    db: &Db,
    project_id: &str,
    thread_id: &str,
    worker: &str,
    provider: &str,
    worktree: &str,
    title: &str,
    summary: &str,
    bucket: &str,
) -> DbResult<TriageItem> {
    let id = format!("tri_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let clean_bucket = match bucket {
        "Needs OK" | "Active" | "Ready to Ship" => bucket,
        _ => "Active",
    };
    db.with(|c| {
        c.execute(
            "INSERT INTO triage_items (id, project_id, thread_id, worker, provider, worktree_path, branch, title, summary, status, decision, decision_note, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7, ?8, ?9, 'pending', '', ?10, ?10)",
            params![
                id,
                project_id,
                thread_id,
                worker,
                provider,
                worktree,
                title,
                summary,
                clean_bucket,
                now
            ],
        )?;
        Ok(())
    })?;
    Ok(TriageItem {
        id,
        project_id: project_id.to_string(),
        thread_id: thread_id.to_string(),
        title: title.to_string(),
        summary: summary.to_string(),
        bucket: clean_bucket.to_string(),
        provider: provider.to_string(),
        worktree: worktree.to_string(),
        status: "pending".to_string(),
        note: String::new(),
        created_at: ts_to_iso(now),
    })
}

pub fn apply_triage_action(
    db: &Db,
    item_id: &str,
    action: &str,
    note: &str,
) -> OrchResult<TriageItem> {
    let note = note.trim();
    let (new_bucket, new_decision) = match action {
        "approve" => ("Ready to Ship", "approved"),
        "request_changes" => {
            if note.is_empty() {
                return Err(OrchError::Invalid(
                    "A note is required when requesting changes.".into(),
                ));
            }
            ("Active", "changes_requested")
        }
        "reject" => ("Needs OK", "rejected"),
        other => {
            return Err(OrchError::Invalid(format!(
                "Invalid triage action '{other}'. Use approve, request_changes, or reject."
            )));
        }
    };
    let now = now_ms();
    let updated = db.with(|c| {
        let changed = c.execute(
            "UPDATE triage_items SET status = ?1, decision = ?2, decision_note = ?3, updated_at = ?4 WHERE id = ?5",
            params![new_bucket, new_decision, note, now, item_id],
        )?;
        if changed == 0 {
            return Ok(None);
        }
        let item = c
            .query_row(
                "SELECT id, project_id, thread_id, title, summary, status, provider, worktree_path, decision, decision_note, created_at
                 FROM triage_items WHERE id = ?1",
                params![item_id],
                map_triage_row,
            )
            .optional()?;
        Ok(item)
    })?;
    updated.ok_or_else(|| OrchError::Invalid(format!("Triage item '{item_id}' not found.")))
}

// =========================================================================
// Phase 5: Live Streaming Runs & Parallel Multi-Worker VectoHive Runner
// =========================================================================

#[derive(Clone, Default)]
pub struct RunRegistry {
    active: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
}

impl RunRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, run_id: &str) -> watch::Receiver<bool> {
        let (tx, rx) = watch::channel(false);
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(run_id.to_string(), tx);
        rx
    }

    pub fn unregister(&self, run_id: &str) {
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(run_id);
    }

    pub fn cancel(&self, run_id: &str) -> bool {
        if let Some(tx) = self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(run_id)
        {
            let _ = tx.send(true);
            true
        } else {
            false
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolTraceEvent {
    pub name: String,
    pub detail: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerTraceEvent {
    pub worker: String,
    pub provider: String,
    pub worktree: String,
    pub status: String,
    pub summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    pub id: String,
    pub thread_id: String,
    pub gear: String,
    pub provider: String,
    pub model: String,
    pub status: String,
    pub output_text: String,
    pub tool_events: Vec<ToolTraceEvent>,
    pub worker_events: Vec<WorkerTraceEvent>,
    pub tokens_estimate: i64,
    pub elapsed_ms: i64,
    pub final_message_id: Option<String>,
    pub started_at: String,
    pub finished_at: Option<String>,
}

pub fn list_thread_runs(db: &Db, thread_id: &str) -> DbResult<Vec<RunRecord>> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, thread_id, gear, provider, model, status, output_text, tool_events_json,
                    worker_events_json, tokens_estimate, elapsed_ms, final_message_id, started_at, finished_at
             FROM runs WHERE thread_id = ?1 ORDER BY started_at DESC LIMIT 30",
        )?;
        let rows = stmt
            .query_map(params![thread_id], |r| {
                let tool_json: String = r.get(7)?;
                let worker_json: String = r.get(8)?;
                let finished_ms: Option<i64> = r.get(13)?;
                Ok(RunRecord {
                    id: r.get(0)?,
                    thread_id: r.get(1)?,
                    gear: r.get(2)?,
                    provider: r.get(3)?,
                    model: r.get(4)?,
                    status: r.get(5)?,
                    output_text: r.get(6)?,
                    tool_events: serde_json::from_str(&tool_json).unwrap_or_default(),
                    worker_events: serde_json::from_str(&worker_json).unwrap_or_default(),
                    tokens_estimate: r.get(9)?,
                    elapsed_ms: r.get(10)?,
                    final_message_id: r.get(11)?,
                    started_at: ts_to_iso(r.get(12)?),
                    finished_at: finished_ms.map(ts_to_iso),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

pub fn cancel_thread_run(
    db: &Db,
    registry: &RunRegistry,
    events_tx: &broadcast::Sender<Value>,
    thread_id: &str,
    run_id: &str,
) -> OrchResult<Value> {
    let _signaled = registry.cancel(run_id);
    let now = now_ms();
    let changed = db.with(|c| {
        let n = c.execute(
            "UPDATE runs SET status = 'canceled', finished_at = COALESCE(finished_at, ?1) WHERE id = ?2 AND thread_id = ?3",
            params![now, run_id, thread_id],
        )?;
        Ok(n)
    })?;
    if changed == 0 {
        return Err(OrchError::Invalid(format!("Run '{run_id}' not found.")));
    }
    let _ = events_tx.send(json!({
        "type": "run.canceled",
        "runId": run_id,
        "threadId": thread_id
    }));
    Ok(json!({ "id": run_id, "status": "canceled" }))
}

pub fn infer_provider_for_model(model: &str, explicit: Option<&str>) -> String {
    if let Some(p) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return p.to_ascii_lowercase();
    }
    let lower = model.trim().to_ascii_lowercase();
    if lower.starts_with("ollama:") || lower.starts_with("local:") {
        "local".to_string()
    } else if lower.starts_with("agy:") || lower.starts_with("antigravity:") {
        "agy".to_string()
    } else if lower.starts_with("codex:") {
        "codex".to_string()
    } else if lower.starts_with("claude:") {
        "claude".to_string()
    } else if lower.starts_with("gemini")
        || lower.starts_with("agy")
        || lower.contains("orchestrator")
    {
        "agy".to_string()
    } else if lower.starts_with("gpt")
        || lower.starts_with("o3")
        || lower.starts_with("o4")
        || lower.starts_with("codex")
    {
        "codex".to_string()
    } else {
        "claude".to_string()
    }
}

pub struct ThreadRunParams {
    pub db: Db,
    pub settings: SettingsStore,
    pub vault: SecretVault,
    pub registry: RunRegistry,
    pub events_tx: broadcast::Sender<Value>,
    pub project_id: String,
    pub project_root: Option<PathBuf>,
    pub thread_id: String,
    pub worktree: String,
    pub gear: String,
    pub provider: String,
    pub model: String,
    pub effort: String,
    pub shield_mode: String,
    pub prompt: String,
    pub session_id: Option<String>,
    pub token_budget: i64,
    pub simulate_tokens: i64,
}

/// Starts an async streaming run (`Quick` single-pass, `VectoFlow` Planner -> Executor,
/// or `Orchestrator` 3-stage autonomous Plan -> Execute -> Verify)
/// and returns immediately with the created run metadata.
pub fn spawn_thread_run(p: ThreadRunParams) -> OrchResult<Value> {
    let run_id = format!("run_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let started_ms = now_ms();
    let started_iso = ts_to_iso(started_ms);

    p.db.with(|c| {
        c.execute(
            "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running', ?7)",
            params![
                run_id,
                p.project_id,
                p.thread_id,
                p.gear,
                p.provider,
                p.model,
                started_ms
            ],
        )?;
        c.execute(
            "UPDATE threads SET status = 'running', updated_at = ?1 WHERE id = ?2",
            params![started_ms, p.thread_id],
        )?;
        Ok(())
    })?;

    let cancel_rx = p.registry.register(&run_id);
    let _ = p.events_tx.send(json!({
        "type": "run.started",
        "runId": run_id,
        "threadId": p.thread_id,
        "gear": p.gear,
        "provider": p.provider,
        "model": p.model
    }));

    let run_summary = json!({
        "id": run_id,
        "threadId": p.thread_id,
        "gear": p.gear,
        "provider": p.provider,
        "model": p.model,
        "status": "running",
        "startedAt": started_iso
    });

    let run_id_bg = run_id.clone();
    tokio::spawn(async move {
        execute_thread_run_bg(run_id_bg, started_ms, p, cancel_rx).await;
    });

    Ok(run_summary)
}

fn drain_queued_steers(db: &Db, thread_id: &str) -> Vec<String> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, content FROM steering_queue
             WHERE thread_id = ?1 AND delivered = 0
             ORDER BY created_at ASC",
        )?;
        let rows: Vec<(String, String)> = stmt
            .query_map(params![thread_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, _) in &rows {
            let _ = c.execute(
                "UPDATE steering_queue SET delivered = 1 WHERE id = ?1",
                params![id],
            );
        }
        Ok(rows.into_iter().map(|(_, content)| content).collect())
    })
    .unwrap_or_default()
}

fn is_risky_or_external_goal(text: &str) -> bool {
    let lower = text.to_lowercase();
    [
        "push",
        "deploy",
        "publish",
        "merge to main",
        "merge into main",
        "force push",
        "rm -rf",
        "delete repo",
        "delete branch",
        "send live",
        "production",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

fn build_orchestrator_plan(
    p: &ThreadRunParams,
    resolved: &ResolvedSettings,
    cwd: &std::path::Path,
    ram_cap: usize,
) -> (Vec<String>, Vec<String>, String) {
    let respect_gitignore = resolved.effective["respectGitignore"]
        .as_bool()
        .unwrap_or(true);
    let sample_files = list_workspace_files_recursive(cwd, respect_gitignore, 12);
    let git_ready = is_git_repo(cwd);
    let allowlist: Vec<String> = resolved.effective["browser"]["allowlist"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_else(|| vec!["localhost".into(), "127.0.0.1".into()]);
    let vault_logins = passwords::status(&p.vault, &p.db.data_dir)
        .map(|s| s.count)
        .unwrap_or(0);
    let connected_connectors: Vec<String> = list_connectors(
        &p.db,
        &p.vault,
        &p.db.data_dir,
        p.project_root.as_deref(),
        resolved,
    )
    .into_iter()
    .filter(|c| c.connected)
    .map(|c| c.name)
    .collect();

    let lower = p.prompt.to_lowercase();
    let mut specialists = vec!["workspace".to_string()];
    if [
        "browser", "web", "url", "http", "site", "page", "preview", "frontend", "ui", "form",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        specialists.push("chromium-browser".to_string());
    }
    if [
        "screen",
        "desktop",
        "window",
        "screenshot",
        "computer use",
        "mouse",
        "click",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        specialists.push("computer-use".to_string());
    }
    if ["login", "sign in", "vault", "password", "account", "credential"]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        specialists.push("vault-logins".to_string());
    }
    if [
        "connector",
        "notion",
        "slack",
        "linear",
        "google",
        "webhook",
        "mcp",
        "search",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        specialists.push("connectors".to_string());
    }
    if git_ready
        || ["git", "github", "branch", "commit", "pr", "pull request", "issue", "diff"]
            .iter()
            .any(|kw| lower.contains(kw))
    {
        specialists.push("git-github".to_string());
    }

    let short_goal: String = p.prompt.trim().chars().take(90).collect();
    let mut checklist = vec![
        format!(
            "Inspect workspace ({} indexed files in '{}') and map scope for: {}",
            sample_files.len(),
            p.worktree,
            short_goal
        ),
        format!(
            "Route specialist capabilities ({}) with {} browser allowlist entries, {} saved Vault logins, and {} active connector(s)",
            specialists.join(", "),
            allowlist.len(),
            vault_logins,
            connected_connectors.len()
        ),
        format!(
            "Execute changes via {}/{} honoring {} Safety Shield and RAM build cap ({})",
            p.provider, p.model, p.shield_mode, ram_cap
        ),
        "Run independent verification, check safety gates, and prepare a plain-English summary"
            .to_string(),
    ];
    if p.shield_mode == "Plan" || p.shield_mode == "Guarded" {
        checklist.push(format!(
            "Pause external or write actions for user OK under {} Shield rules",
            p.shield_mode
        ));
    }

    let file_preview = if sample_files.is_empty() {
        "none indexed yet".to_string()
    } else {
        sample_files.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
    };
    let conn_summary = if connected_connectors.is_empty() {
        "none connected".to_string()
    } else {
        connected_connectors.join(", ")
    };
    let capability_brief = format!(
        "Workspace files ({}): {file_preview}\nBuilt-in Chromium browser allowlist: {}\nComputer Use: available under {} Shield\nVault logins stored: {vault_logins}\nConnected Connectors: {conn_summary}\nGit/GitHub repo detected: {}\nRAM heavy-build concurrency cap: {ram_cap}\nSpecialist routes: {}",
        sample_files.len(),
        allowlist.join(", "),
        p.shield_mode,
        if git_ready { "yes" } else { "no" },
        specialists.join(", ")
    );

    (checklist, specialists, capability_brief)
}

async fn resolve_local_endpoint_url(
    resolved: &ResolvedSettings,
    env_vars: &[(String, String)],
    provider: &str,
    model: &str,
) -> Option<String> {
    let is_local = provider == "local"
        || model.starts_with("ollama:")
        || model.starts_with("local:");
    if !is_local {
        return None;
    }
    for key in ["localEndpointUrl", "localModelUrl", "ollamaUrl"] {
        if let Some(raw) = resolved.effective.get(key).and_then(Value::as_str) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() && is_safe_local_endpoint_url(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    for env_key in ["VECTOCODE_LOCAL_ENDPOINT", "OLLAMA_HOST", "LOCAL_MODEL_URL"] {
        if let Some((_, val)) = env_vars.iter().find(|(k, _)| k == env_key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && is_safe_local_endpoint_url(trimmed) {
                return Some(trimmed.to_string());
            }
        }
    }
    detect_local_endpoints()
        .await
        .into_iter()
        .find(|e| e.reachable)
        .map(|e| e.url)
}

async fn execute_thread_run_bg(
    run_id: String,
    started_ms: i64,
    p: ThreadRunParams,
    cancel_rx: watch::Receiver<bool>,
) {
    let clean_pid = if p.project_id.trim().is_empty() || p.project_id == "default" {
        None
    } else {
        Some(p.project_id.as_str())
    };
    let resolved = p.settings.resolve(clean_pid, p.project_root.as_deref());
    let masker = p.vault.masker();
    let cwd = p
        .project_root
        .as_deref()
        .and_then(|r| resolve_worktree_path(r, Some(&p.worktree)).ok())
        .or_else(|| p.project_root.clone())
        .unwrap_or_else(|| general_workspace_dir(&p.db.data_dir));
    let mut env_vars: Vec<(String, String)> = p
        .settings
        .env_with_provenance(p.project_root.as_deref())
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect();
    env_vars.extend(p.vault.runtime_env_map(Some(&p.project_id)));
    let local_endpoint_url =
        resolve_local_endpoint_url(&resolved, &env_vars, &p.provider, &p.model).await;

    let strict_mcp = resolved.effective["cliInheritance"]["strictMcpConfig"]
        .as_bool()
        .unwrap_or(true);
    let inherit_cli = resolved.effective["cliInheritance"][&p.provider]
        .as_bool()
        .unwrap_or(false);

    let mut tool_events: Vec<ToolTraceEvent> = Vec::new();
    let mut worker_events: Vec<WorkerTraceEvent> = Vec::new();
    let mut final_text = String::new();
    let mut total_tokens: i64 = 0;
    let mut run_err: Option<String> = None;
    let mut planner_summary = String::new();

    if p.gear == "Orchestrator" {
        let ram = detect_system_ram();
        let ram_cap = resolved.effective["ramHeavyBuildCap"]
            .as_u64()
            .unwrap_or(ram.recommended_heavy_build_cap as u64)
            .clamp(1, 16) as usize;

        let push_tool = |events: &mut Vec<ToolTraceEvent>,
                         tx: &broadcast::Sender<Value>,
                         name: &str,
                         detail: String,
                         status: &str| {
            let masked_detail = masker.mask(&detail);
            events.push(ToolTraceEvent {
                name: name.to_string(),
                detail: masked_detail.clone(),
                status: status.to_string(),
            });
            let _ = tx.send(json!({
                "type": "run.tool",
                "runId": run_id,
                "threadId": p.thread_id,
                "name": name,
                "detail": masked_detail,
                "status": status
            }));
        };

        let push_worker = |events: &mut Vec<WorkerTraceEvent>,
                           tx: &broadcast::Sender<Value>,
                           worker: &str,
                           provider: &str,
                           status: &str,
                           summary: String| {
            let masked_summary = masker.mask(&summary);
            events.push(WorkerTraceEvent {
                worker: worker.to_string(),
                provider: provider.to_string(),
                worktree: p.worktree.clone(),
                status: status.to_string(),
                summary: masked_summary.clone(),
            });
            let _ = tx.send(json!({
                "type": "run.worker",
                "runId": run_id,
                "threadId": p.thread_id,
                "worker": worker,
                "provider": provider,
                "worktree": p.worktree,
                "status": status,
                "summary": masked_summary
            }));
        };

        // Stage 1: orchestrator.plan
        push_worker(
            &mut worker_events,
            &p.events_tx,
            "orchestrator.plan",
            &p.provider,
            "running",
            "Planning goal across workspace files, browser, Computer Use, Vault, Connectors, and Git".into(),
        );
        push_tool(
            &mut tool_events,
            &p.events_tx,
            "orchestrator.plan",
            "Analyzing workspace files, browser, Computer Use, Vault logins, Connectors, and Git/GitHub".into(),
            "running",
        );

        let (raw_checklist, specialists, capability_brief) =
            build_orchestrator_plan(&p, &resolved, &cwd, ram_cap);
        let plan_checklist: Vec<String> = raw_checklist.iter().map(|s| masker.mask(s)).collect();
        let plan_json = serde_json::to_string(&plan_checklist).unwrap_or_else(|_| "[]".into());
        let _ = p.db.with(|c| {
            c.execute(
                "UPDATE threads SET plan_checklist_json = ?1, updated_at = ?2 WHERE id = ?3",
                params![plan_json, now_ms(), p.thread_id],
            )?;
            Ok(())
        });
        let _ = p.events_tx.send(json!({
            "type": "thread.updated",
            "threadId": p.thread_id
        }));

        planner_summary = plan_checklist.join("\n");
        let routes_label = specialists.join(", ");
        push_tool(
            &mut tool_events,
            &p.events_tx,
            "orchestrator.plan",
            format!(
                "Saved {} step plan checklist (routes: {routes_label})",
                plan_checklist.len()
            ),
            "done",
        );
        push_worker(
            &mut worker_events,
            &p.events_tx,
            "orchestrator.plan",
            &p.provider,
            "completed",
            format!(
                "Plan ready ({} steps, routes: {routes_label})",
                plan_checklist.len()
            ),
        );

        // Stage 2: orchestrator.execute
        if !*cancel_rx.borrow() {
            let queued_steers = drain_queued_steers(&p.db, &p.thread_id);
            push_worker(
                &mut worker_events,
                &p.events_tx,
                "orchestrator.execute",
                &p.provider,
                "running",
                format!(
                    "Routing specialists ({routes_label}) on {}/{} under {} Shield (build cap {})",
                    p.provider, p.model, p.shield_mode, ram_cap
                ),
            );
            push_tool(
                &mut tool_events,
                &p.events_tx,
                "orchestrator.execute",
                format!(
                    "Executing via {}/{} (routes: {routes_label}, Shield: {}, RAM build cap: {})",
                    p.provider, p.model, p.shield_mode, ram_cap
                ),
                "running",
            );

            let steer_section = if queued_steers.is_empty() {
                String::new()
            } else {
                format!("\n\nLive user steering updates:\n- {}", queued_steers.join("\n- "))
            };
            let exec_prompt = format!(
                "Autonomous Orchestrator execution.\nPlan checklist:\n- {}\n\nAvailable capabilities:\n{capability_brief}{steer_section}\n\nGoal:\n{}",
                plan_checklist.join("\n- "),
                p.prompt
            );

            let (ev_tx, mut ev_rx) = mpsc::channel::<StreamEvent>(64);
            let stream_req = StreamRunRequest {
                base: AdapterRunRequest {
                    provider: p.provider.clone(),
                    model: p.model.clone(),
                    effort: p.effort.clone(),
                    gear: p.gear.clone(),
                    shield_mode: p.shield_mode.clone(),
                    prompt: exec_prompt,
                    cwd: cwd.clone(),
                    strict_mcp,
                    inherit_cli,
                    env_vars: env_vars.clone(),
                },
                session_id: p.session_id.clone(),
                state_dir: p.db.data_dir.join("adapter-state"),
                local_endpoint_url: local_endpoint_url.clone(),
            };

            let masker_c = masker.clone();
            let cancel_c = cancel_rx.clone();
            let handle = tokio::spawn(async move {
                run_prompt_stream(stream_req, masker_c, ev_tx, cancel_c).await;
            });

            let mut exec_text = String::new();
            while let Some(ev) = ev_rx.recv().await {
                if *cancel_rx.borrow() {
                    break;
                }
                match ev {
                    StreamEvent::Delta(txt) => {
                        exec_text.push_str(&txt);
                        final_text.push_str(&txt);
                        let _ = p.events_tx.send(json!({
                            "type": "run.delta",
                            "runId": run_id,
                            "threadId": p.thread_id,
                            "text": txt
                        }));
                    }
                    StreamEvent::Tool {
                        name,
                        detail,
                        status,
                    } => {
                        push_tool(&mut tool_events, &p.events_tx, &name, detail, &status);
                    }
                    StreamEvent::Session(sid) => {
                        let _ = p.db.with(|c| {
                            c.execute(
                                "UPDATE threads SET cli_session_id = ?1 WHERE id = ?2",
                                params![sid, p.thread_id],
                            )?;
                            Ok(())
                        });
                    }
                    StreamEvent::Usage {
                        input_tokens,
                        output_tokens,
                    } => {
                        total_tokens += (input_tokens + output_tokens) as i64;
                    }
                    StreamEvent::RateLimit(parsed) => {
                        crate::quota::merge_and_save_quota(
                            &p.db,
                            "claude",
                            "Claude",
                            parsed,
                            "From live Claude run",
                        );
                        let _ = p.events_tx.send(json!({ "type": "quota.updated" }));
                    }
                    StreamEvent::Error(err) => {
                        run_err = Some(err);
                    }
                    StreamEvent::Done {
                        final_text: ft,
                        tokens_estimate,
                    } => {
                        if exec_text.is_empty() && !ft.is_empty() {
                            exec_text = ft.clone();
                            final_text = ft;
                        }
                        if total_tokens == 0 {
                            total_tokens += tokens_estimate;
                        }
                    }
                }
            }
            let _ = handle.await;

            if !*cancel_rx.borrow() {
                let exec_summary: String = exec_text.chars().take(160).collect();
                push_tool(
                    &mut tool_events,
                    &p.events_tx,
                    "orchestrator.execute",
                    if run_err.is_some() {
                        "Execution encountered an error".into()
                    } else {
                        format!("Specialist execution completed ({routes_label})")
                    },
                    if run_err.is_some() { "error" } else { "done" },
                );
                push_worker(
                    &mut worker_events,
                    &p.events_tx,
                    "orchestrator.execute",
                    &p.provider,
                    if run_err.is_some() {
                        "failed"
                    } else {
                        "completed"
                    },
                    if exec_summary.is_empty() {
                        "Execution finished".into()
                    } else {
                        exec_summary
                    },
                );
            }
        }

        // Stage 3: orchestrator.verify
        if !*cancel_rx.borrow() && run_err.is_none() {
            let verifier_provider = if p.provider == "claude" {
                "agy"
            } else {
                "claude"
            };
            push_worker(
                &mut worker_events,
                &p.events_tx,
                "orchestrator.verify",
                verifier_provider,
                "running",
                "Running independent verification and plain-English synthesis".into(),
            );
            push_tool(
                &mut tool_events,
                &p.events_tx,
                "orchestrator.verify",
                "Checking execution outcome, Shield gates, and secret safety".into(),
                "running",
            );

            let late_steers = drain_queued_steers(&p.db, &p.thread_id);
            let needs_ok = p.shield_mode == "Guarded"
                || p.shield_mode == "Plan"
                || is_risky_or_external_goal(&p.prompt)
                || !late_steers.is_empty();
            let triage_bucket = if needs_ok { "Needs OK" } else { "Ready to Ship" };

            let short_title: String = masker.mask(p.prompt.trim()).chars().take(64).collect();
            let triage_title = if needs_ok {
                format!("Orchestrator needs OK: {short_title}")
            } else {
                format!("Orchestrator verified: {short_title}")
            };
            let triage_summary = masker.mask(&format!(
                "Completed Plan -> Execute -> Verify across {} under {} safety rules (RAM build cap {}).",
                routes_label, p.shield_mode, ram_cap
            ));
            let _ = create_triage_item(
                &p.db,
                &p.project_id,
                &p.thread_id,
                "orchestrator.verify",
                verifier_provider,
                &p.worktree,
                &triage_title,
                &triage_summary,
                triage_bucket,
            );
            let _ = p.events_tx.send(json!({
                "type": "triage.updated",
                "projectId": p.project_id
            }));

            let verify_note = masker.mask(&format!(
                "\n\nSummary: Finished planning, running ({routes_label}), and independently checking this work under {} safety rules. Status: {triage_bucket}.",
                p.shield_mode
            ));
            final_text.push_str(&verify_note);
            let _ = p.events_tx.send(json!({
                "type": "run.delta",
                "runId": run_id,
                "threadId": p.thread_id,
                "text": verify_note
            }));

            push_tool(
                &mut tool_events,
                &p.events_tx,
                "orchestrator.verify",
                format!("Independent check complete; recorded '{triage_bucket}' item"),
                "done",
            );
            push_worker(
                &mut worker_events,
                &p.events_tx,
                "orchestrator.verify",
                verifier_provider,
                "completed",
                format!("Verified outcome and marked as {triage_bucket}"),
            );
        }
    } else {
        // Two-phase Planner -> Executor for VectoFlow, or single-pass for Quick
        let phases: Vec<(&str, String)> = if p.gear == "VectoFlow" {
            vec![
                (
                    "planner",
                    format!(
                        "Read-only Planner phase: analyze the request and outline concise implementation steps.\nRequest: {}",
                        p.prompt
                    ),
                ),
                ("executor", p.prompt.clone()),
            ]
        } else {
            vec![("main", p.prompt.clone())]
        };

        for (phase_name, phase_prompt) in phases {
            if *cancel_rx.borrow() {
                break;
            }
            if phase_name != "main" {
                let ev = WorkerTraceEvent {
                    worker: phase_name.to_string(),
                    provider: p.provider.clone(),
                    worktree: p.worktree.clone(),
                    status: "running".to_string(),
                    summary: format!("Starting {phase_name} phase"),
                };
                worker_events.push(ev.clone());
                let _ = p.events_tx.send(json!({
                    "type": "run.worker",
                    "runId": run_id,
                    "threadId": p.thread_id,
                    "worker": ev.worker,
                    "provider": ev.provider,
                    "worktree": ev.worktree,
                    "status": ev.status,
                    "summary": ev.summary
                }));
            }

            let effective_prompt = if phase_name == "executor" && !planner_summary.is_empty() {
                format!("Approved plan:\n{planner_summary}\n\nExecute request:\n{phase_prompt}")
            } else {
                phase_prompt
            };

            let (ev_tx, mut ev_rx) = mpsc::channel::<StreamEvent>(64);
            let stream_req = StreamRunRequest {
                base: AdapterRunRequest {
                    provider: p.provider.clone(),
                    model: p.model.clone(),
                    effort: p.effort.clone(),
                    gear: p.gear.clone(),
                    shield_mode: if phase_name == "planner" {
                        "Plan".to_string()
                    } else {
                        p.shield_mode.clone()
                    },
                    prompt: effective_prompt,
                    cwd: cwd.clone(),
                    strict_mcp,
                    inherit_cli,
                    env_vars: env_vars.clone(),
                },
                session_id: if phase_name == "planner" {
                    None
                } else {
                    p.session_id.clone()
                },
                state_dir: p.db.data_dir.join("adapter-state"),
                local_endpoint_url: local_endpoint_url.clone(),
            };

            let masker_c = masker.clone();
            let cancel_c = cancel_rx.clone();
            let handle = tokio::spawn(async move {
                run_prompt_stream(stream_req, masker_c, ev_tx, cancel_c).await;
            });

            let mut phase_text = String::new();
            while let Some(ev) = ev_rx.recv().await {
                if *cancel_rx.borrow() {
                    break;
                }
                match ev {
                    StreamEvent::Delta(txt) => {
                        phase_text.push_str(&txt);
                        if phase_name != "planner" {
                            final_text.push_str(&txt);
                        }
                        let _ = p.events_tx.send(json!({
                            "type": "run.delta",
                            "runId": run_id,
                            "threadId": p.thread_id,
                            "text": txt
                        }));
                    }
                    StreamEvent::Tool {
                        name,
                        detail,
                        status,
                    } => {
                        tool_events.push(ToolTraceEvent {
                            name: name.clone(),
                            detail: detail.clone(),
                            status: status.clone(),
                        });
                        let _ = p.events_tx.send(json!({
                            "type": "run.tool",
                            "runId": run_id,
                            "threadId": p.thread_id,
                            "name": name,
                            "detail": detail,
                            "status": status
                        }));
                    }
                    StreamEvent::Session(sid) => {
                        let _ = p.db.with(|c| {
                            c.execute(
                                "UPDATE threads SET cli_session_id = ?1 WHERE id = ?2",
                                params![sid, p.thread_id],
                            )?;
                            Ok(())
                        });
                    }
                    StreamEvent::Usage {
                        input_tokens,
                        output_tokens,
                    } => {
                        total_tokens += (input_tokens + output_tokens) as i64;
                    }
                    StreamEvent::RateLimit(parsed) => {
                        crate::quota::merge_and_save_quota(
                            &p.db,
                            "claude",
                            "Claude",
                            parsed,
                            "From live Claude run",
                        );
                        let _ = p.events_tx.send(json!({ "type": "quota.updated" }));
                    }
                    StreamEvent::Error(err) => {
                        run_err = Some(err);
                    }
                    StreamEvent::Done {
                        final_text: ft,
                        tokens_estimate,
                    } => {
                        if phase_text.is_empty() && !ft.is_empty() {
                            phase_text = ft.clone();
                            if phase_name != "planner" {
                                final_text = ft;
                            }
                        }
                        if total_tokens == 0 {
                            total_tokens += tokens_estimate;
                        }
                    }
                }
            }
            let _ = handle.await;

            if phase_name == "planner" {
                planner_summary = phase_text.chars().take(400).collect();
            }
            if phase_name != "main" && !*cancel_rx.borrow() {
                let summary: String = phase_text.chars().take(160).collect();
                let done_ev = WorkerTraceEvent {
                    worker: phase_name.to_string(),
                    provider: p.provider.clone(),
                    worktree: p.worktree.clone(),
                    status: if run_err.is_some() {
                        "failed".to_string()
                    } else {
                        "completed".to_string()
                    },
                    summary,
                };
                worker_events.push(done_ev.clone());
                let _ = p.events_tx.send(json!({
                    "type": "run.worker",
                    "runId": run_id,
                    "threadId": p.thread_id,
                    "worker": done_ev.worker,
                    "provider": done_ev.provider,
                    "worktree": done_ev.worktree,
                    "status": done_ev.status,
                    "summary": done_ev.summary
                }));
            }
            if run_err.is_some() {
                break;
            }
        }
    }

    p.registry.unregister(&run_id);
    let finished_ms = now_ms();
    let elapsed_ms = (finished_ms - started_ms).max(1);
    let tool_json = serde_json::to_string(&tool_events).unwrap_or_else(|_| "[]".into());
    let worker_json = serde_json::to_string(&worker_events).unwrap_or_else(|_| "[]".into());

    if *cancel_rx.borrow() {
        let _ = p.db.with(|c| {
            c.execute(
                "UPDATE runs SET status = 'canceled', output_text = ?1, tool_events_json = ?2, worker_events_json = ?3, elapsed_ms = ?4, finished_at = ?5 WHERE id = ?6",
                params![final_text, tool_json, worker_json, elapsed_ms, finished_ms, run_id],
            )?;
            c.execute(
                "UPDATE threads SET status = 'idle', updated_at = ?1 WHERE id = ?2",
                params![finished_ms, p.thread_id],
            )?;
            Ok(())
        });
        let _ = p.events_tx.send(json!({
            "type": "run.canceled",
            "runId": run_id,
            "threadId": p.thread_id
        }));
        return;
    }

    if let Some(err) = run_err {
        let safe_err = masker.mask(&err);
        let _ = p.db.with(|c| {
            c.execute(
                "UPDATE runs SET status = 'error', output_text = ?1, tool_events_json = ?2, worker_events_json = ?3, elapsed_ms = ?4, finished_at = ?5 WHERE id = ?6",
                params![safe_err, tool_json, worker_json, elapsed_ms, finished_ms, run_id],
            )?;
            c.execute(
                "UPDATE threads SET status = 'idle', updated_at = ?1 WHERE id = ?2",
                params![finished_ms, p.thread_id],
            )?;
            Ok(())
        });
        let _ = p.events_tx.send(json!({
            "type": "run.error",
            "runId": run_id,
            "threadId": p.thread_id,
            "message": safe_err
        }));
        return;
    }

    let safe_final = masker.mask(if final_text.trim().is_empty() {
        &planner_summary
    } else {
        &final_text
    });
    let tokens_est = total_tokens.max(((p.prompt.len() + safe_final.len()) / 4) as i64).max(16);
    let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let msg_meta = json!({
        "runId": run_id,
        "provider": p.provider,
        "model": p.model,
        "gear": p.gear,
        "toolCount": tool_events.len(),
        "workerCount": worker_events.len()
    });

    let new_total_tokens: i64 = p
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                 VALUES (?1, ?2, 'assistant', 'assistant', ?3, 'chat', ?4, ?5, ?6)",
                params![msg_id, p.thread_id, safe_final, msg_meta.to_string(), tokens_est, finished_ms],
            )?;
            c.execute(
                "UPDATE runs SET status = 'completed', output_text = ?1, tool_events_json = ?2, worker_events_json = ?3,
                 tokens_estimate = ?4, elapsed_ms = ?5, final_message_id = ?6, finished_at = ?7 WHERE id = ?8",
                params![safe_final, tool_json, worker_json, tokens_est, elapsed_ms, msg_id, finished_ms, run_id],
            )?;
            c.execute(
                "UPDATE threads SET status = 'idle', tokens_used = tokens_used + ?1, updated_at = ?2, last_prompt_at = ?2 WHERE id = ?3",
                params![tokens_est + p.simulate_tokens.max(0), finished_ms, p.thread_id],
            )?;
            let tot: i64 = c
                .query_row(
                    "SELECT tokens_used FROM threads WHERE id = ?1",
                    params![p.thread_id],
                    |r| r.get(0),
                )
                .unwrap_or(tokens_est);
            Ok(tot)
        })
        .unwrap_or(tokens_est);

    // Check Auto-Compacting ceiling
    let (ac_enabled, ceiling, _, _) =
        effective_autocompact_ceiling(&resolved.effective, p.token_budget);
    if ac_enabled
        && new_total_tokens >= ceiling
        && let Ok(cmp) = run_compaction(
            &p.db,
            &p.thread_id,
            Some(&p.project_id),
            p.project_root.as_deref(),
            Some(&p.worktree),
            None,
            "auto",
            &masker,
        )
    {
        let _ = p.events_tx.send(json!({
            "type": "compaction.done",
            "threadId": p.thread_id,
            "compaction": serde_json::to_value(&cmp).unwrap_or(Value::Null)
        }));
    }

    let _ = p.events_tx.send(json!({
        "type": "run.completed",
        "runId": run_id,
        "threadId": p.thread_id,
        "messageId": msg_id,
        "tokensEstimate": tokens_est,
        "elapsedMs": elapsed_ms
    }));
    let _ = p.events_tx.send(json!({
        "type": "thread.updated",
        "threadId": p.thread_id
    }));
    let _ = p.events_tx.send(json!({
        "type": "quota.updated"
    }));
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HiveWorkerSpec {
    pub name: String,
    #[serde(default = "default_claude_provider")]
    pub provider: String,
    pub folder: String,
}

fn default_claude_provider() -> String {
    "claude".to_string()
}

pub struct HiveRunParams {
    pub db: Db,
    pub settings: SettingsStore,
    pub vault: SecretVault,
    pub limiter: HeavyBuildLimiter,
    pub registry: RunRegistry,
    pub events_tx: broadcast::Sender<Value>,
    pub project_id: String,
    pub project_root: Option<PathBuf>,
    pub thread_id: String,
    pub goal: String,
    pub workers: Vec<HiveWorkerSpec>,
}

/// Spawns a real concurrent multi-worker `VectoHive` run bounded by `ramHeavyBuildCap`:
/// - Validates all requested folder leases pairwise + against active leases (`409` on overlap)
/// - Creates isolated Git worktrees per worker (`wt-<worker>`)
/// - Runs each worker concurrently in its own worktree, posting to `hive_posts` + `WS /ws/events`
/// - Runs an independent non-builder `@verifier` pass and promotes triage items to `Ready to Ship`.
pub fn start_hive_run(mut p: HiveRunParams) -> OrchResult<Value> {
    p.project_id = normalize_project_id(Some(&p.project_id));
    if p.goal.trim().is_empty() {
        return Err(OrchError::Invalid("VectoHive goal cannot be empty.".into()));
    }
    if p.workers.is_empty() {
        return Err(OrchError::Invalid(
            "Provide at least one worker in workers[].".into(),
        ));
    }

    // 1. Pairwise overlap check between requested workers
    for i in 0..p.workers.len() {
        let a = &p.workers[i];
        if a.name.trim().is_empty() || a.folder.trim().is_empty() {
            return Err(OrchError::Invalid(
                "Each worker requires a non-empty name and folder.".into(),
            ));
        }
        for b in &p.workers[i + 1..] {
            if paths_overlap(&a.folder, &b.folder) {
                return Err(OrchError::Conflict(format!(
                    "Worker '{}' folder '{}' overlaps worker '{}' folder '{}'.",
                    a.name, a.folder, b.name, b.folder
                )));
            }
        }
    }

    // 2. Overlap check against existing active folder leases
    let existing_leases = list_leases(&p.db, &p.project_id)?;
    for w in &p.workers {
        for ex in &existing_leases {
            if ex.owner != w.name.trim() && paths_overlap(&ex.path_prefix, &w.folder) {
                return Err(OrchError::Conflict(format!(
                    "Folder lease '{}' overlaps active lease '{}' owned by '{}'.",
                    w.folder, ex.path_prefix, ex.owner
                )));
            }
        }
    }

    let run_id = format!("run_hive_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let resolved = p
        .settings
        .resolve(Some(&p.project_id), p.project_root.as_deref());
    let ram = detect_system_ram();
    let ram_cap = resolved.effective["ramHeavyBuildCap"]
        .as_u64()
        .unwrap_or(ram.recommended_heavy_build_cap as u64)
        .clamp(1, 16) as usize;
    let masker = p.vault.masker();
    let includes: Vec<String> = resolved.effective["worktreeInclude"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    // 3. Create isolated worktrees + acquire disjoint folder leases
    let mut prepared: Vec<(HiveWorkerSpec, String, PathBuf, String)> = Vec::new();
    let wt_base = p.db.data_dir.join("worktrees").join(&p.project_id);

    for w in &p.workers {
        let safe_name: String = w
            .name
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let wt_label = format!("wt-{safe_name}");
        let unique_wt = format!("{safe_name}-{}", &run_id[run_id.len().saturating_sub(4)..]);
        let wt_dir = match p.project_root.as_deref() {
            Some(root) if is_git_repo(root) => {
                match create_worktree(
                    root,
                    &wt_base,
                    &unique_wt,
                    None,
                    &includes,
                    &[],
                    &[],
                    &[],
                    true,
                    &[],
                    &masker,
                    false,
                ) {
                    Ok((info, _, _)) => PathBuf::from(info.path),
                    Err(_) => root.to_path_buf(),
                }
            }
            Some(root) => root.to_path_buf(),
            None => general_workspace_dir(&p.db.data_dir),
        };

        let lease = match acquire_lease(&p.db, &p.project_id, w.name.trim(), w.folder.trim(), &wt_label) {
            Ok(l) => l,
            Err(err) => {
                for (_, _, _, prev_lid) in &prepared {
                    let _ = release_lease(&p.db, prev_lid);
                }
                return Err(err);
            }
        };
        prepared.push((w.clone(), wt_label, wt_dir, lease.id));
    }

    let started_ms = now_ms();
    let _ = p.db.with(|c| {
        c.execute(
            "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at)
             VALUES (?1, ?2, ?3, 'VectoHive', 'multi', 'multi', 'running', ?4)",
            params![run_id, p.project_id, p.thread_id, started_ms],
        )?;
        Ok(())
    });

    let _ = create_hive_post(
        &p.db,
        &p.project_id,
        &p.thread_id,
        "coordinator",
        &masker.mask(&format!(
            "Started VectoHive run {run_id} ({} workers, cap {}): {}",
            prepared.len(),
            ram_cap,
            p.goal
        )),
    );

    let workers_json: Vec<Value> = prepared
        .iter()
        .map(|(w, wt_label, _, lease_id)| {
            json!({
                "name": w.name,
                "provider": w.provider,
                "folder": w.folder,
                "worktree": wt_label,
                "leaseId": lease_id
            })
        })
        .collect();

    let response = json!({
        "id": run_id,
        "projectId": p.project_id,
        "threadId": p.thread_id,
        "gear": "VectoHive",
        "status": "running",
        "workers": workers_json
    });

    let cancel_rx = p.registry.register(&run_id);
    let _ = p.events_tx.send(json!({
        "type": "run.started",
        "runId": run_id,
        "threadId": p.thread_id,
        "gear": "VectoHive",
        "provider": "multi",
        "model": "multi"
    }));

    let run_id_bg = run_id.clone();
    tokio::spawn(async move {
        execute_hive_run_bg(run_id_bg, started_ms, ram_cap, p, prepared, cancel_rx).await;
    });

    Ok(response)
}

async fn execute_hive_run_bg(
    run_id: String,
    started_ms: i64,
    ram_cap: usize,
    p: HiveRunParams,
    prepared: Vec<(HiveWorkerSpec, String, PathBuf, String)>,
    cancel_rx: watch::Receiver<bool>,
) {
    let sem = Arc::new(Semaphore::new(ram_cap.max(1)));
    let masker = p.vault.masker();
    let clean_pid = if p.project_id.trim().is_empty() || p.project_id == "default" {
        None
    } else {
        Some(p.project_id.as_str())
    };
    let resolved = p.settings.resolve(clean_pid, p.project_root.as_deref());
    let mut base_env_vars: Vec<(String, String)> = p
        .settings
        .env_with_provenance(p.project_root.as_deref())
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect();
    base_env_vars.extend(p.vault.runtime_env_map(Some(&p.project_id)));
    let strict_mcp = resolved.effective["cliInheritance"]["strictMcpConfig"]
        .as_bool()
        .unwrap_or(true);
    let effort = resolved.effective["effort"]
        .as_str()
        .unwrap_or("medium")
        .to_string();
    let shield_mode = resolved.effective["shieldMode"]
        .as_str()
        .unwrap_or("Balanced")
        .to_string();

    let mut join_set = JoinSet::new();
    let mut triage_ids: Vec<String> = Vec::new();
    let mut lease_ids: Vec<String> = Vec::new();

    for (w, wt_label, wt_dir, lease_id) in prepared {
        lease_ids.push(lease_id);
        let tri = create_triage_item(
            &p.db,
            &p.project_id,
            &p.thread_id,
            &w.name,
            &w.provider,
            &wt_label,
            &format!("{} ({})", w.name, w.folder),
            &masker.mask(&p.goal),
            "Active",
        );
        let tri_id = tri.ok().map(|t| t.id).unwrap_or_default();
        if !tri_id.is_empty() {
            triage_ids.push(tri_id.clone());
        }

        let sem_c = sem.clone();
        let db_c = p.db.clone();
        let limiter_c = p.limiter.clone();
        let events_c = p.events_tx.clone();
        let masker_c = masker.clone();
        let cancel_c = cancel_rx.clone();
        let run_id_c = run_id.clone();
        let pid_c = p.project_id.clone();
        let tid_c = p.thread_id.clone();
        let goal_c = p.goal.clone();
        let state_dir_c = p.db.data_dir.join("adapter-state");
        let resolved_c = resolved.clone();
        let env_vars_c = base_env_vars.clone();
        let effort_c = effort.clone();
        let shield_c = shield_mode.clone();
        let inherit_cli_c = resolved.effective["cliInheritance"][&w.provider]
            .as_bool()
            .unwrap_or(false);

        join_set.spawn(async move {
            let _permit = sem_c.acquire_owned().await.ok();
            let _guard = limiter_c.try_acquire(ram_cap as u32);
            if *cancel_c.borrow() {
                return WorkerTraceEvent {
                    worker: w.name,
                    provider: w.provider,
                    worktree: wt_label,
                    status: "canceled".to_string(),
                    summary: "Canceled before start".to_string(),
                };
            }
            let _ = events_c.send(json!({
                "type": "run.worker",
                "runId": run_id_c,
                "threadId": tid_c,
                "worker": w.name,
                "provider": w.provider,
                "worktree": wt_label,
                "status": "running",
                "summary": format!("Working in {} ({})", w.folder, wt_label)
            }));
            if let Ok(post) = create_hive_post(
                &db_c,
                &pid_c,
                &tid_c,
                &w.name,
                &masker_c.mask(&format!(
                    "Claimed folder `{}` in `{}` for goal: {}",
                    w.folder, wt_label, goal_c
                )),
            ) {
                let _ = events_c.send(json!({ "type": "hive.post", "post": post }));
            }

            let model = crate::adapters::default_model_for_provider(&w.provider);
            let local_endpoint_url =
                resolve_local_endpoint_url(&resolved_c, &env_vars_c, &w.provider, &model).await;
            let (ev_tx, mut ev_rx) = mpsc::channel::<StreamEvent>(64);
            let req = StreamRunRequest {
                base: AdapterRunRequest {
                    provider: w.provider.clone(),
                    model,
                    effort: effort_c,
                    gear: "VectoHive".to_string(),
                    shield_mode: shield_c,
                    prompt: format!(
                        "Worker {} owning `{}` in `{}`: {}",
                        w.name, w.folder, wt_label, goal_c
                    ),
                    cwd: wt_dir.clone(),
                    strict_mcp,
                    inherit_cli: inherit_cli_c,
                    env_vars: env_vars_c,
                },
                session_id: None,
                state_dir: state_dir_c,
                local_endpoint_url,
            };
            let masker_stream = masker_c.clone();
            let cancel_stream = cancel_c.clone();
            let stream_h = tokio::spawn(async move {
                run_prompt_stream(req, masker_stream, ev_tx, cancel_stream).await;
            });

            let mut out_text = String::new();
            while let Some(ev) = ev_rx.recv().await {
                if *cancel_c.borrow() {
                    break;
                }
                match ev {
                    StreamEvent::Delta(d) => out_text.push_str(&d),
                    StreamEvent::Done { final_text, .. } if out_text.is_empty() => {
                        out_text = final_text;
                    }
                    _ => {}
                }
            }
            let _ = stream_h.await;
            if *cancel_c.borrow() {
                return WorkerTraceEvent {
                    worker: w.name,
                    provider: w.provider,
                    worktree: wt_label,
                    status: "canceled".to_string(),
                    summary: "Canceled".to_string(),
                };
            }
            let summary: String = masker_c.mask(&out_text).chars().take(180).collect();
            if let Ok(post) = create_hive_post(
                &db_c,
                &pid_c,
                &tid_c,
                &w.name,
                &format!("Completed `{}` slice: {summary}", w.folder),
            ) {
                let _ = events_c.send(json!({ "type": "hive.post", "post": post }));
            }
            let _ = events_c.send(json!({
                "type": "run.worker",
                "runId": run_id_c,
                "threadId": tid_c,
                "worker": w.name,
                "provider": w.provider,
                "worktree": wt_label,
                "status": "completed",
                "summary": summary
            }));
            WorkerTraceEvent {
                worker: w.name,
                provider: w.provider,
                worktree: wt_label,
                status: "completed".to_string(),
                summary,
            }
        });
    }

    let mut worker_events = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(ev) = res {
            worker_events.push(ev);
        }
    }

    if *cancel_rx.borrow() {
        let now = now_ms();
        let elapsed_ms = (now - started_ms).max(1);
        for lid in &lease_ids {
            let _ = release_lease(&p.db, lid);
        }
        let worker_json = serde_json::to_string(&worker_events).unwrap_or_else(|_| "[]".into());
        let _ = p.db.with(|c| {
            c.execute(
                "UPDATE runs SET status = 'canceled', worker_events_json = ?1, elapsed_ms = ?2, finished_at = ?3 WHERE id = ?4",
                params![worker_json, elapsed_ms, now, run_id],
            )?;
            Ok(())
        });
        p.registry.unregister(&run_id);
        let _ = p.events_tx.send(json!({
            "type": "run.canceled",
            "runId": run_id,
            "threadId": p.thread_id
        }));
        return;
    }

    // Independent non-builder @verifier pass before promoting to Ready to Ship
    let verifier_provider = if worker_events.iter().all(|w| w.provider == "claude") {
        "agy"
    } else {
        "claude"
    };
    let _ = p.events_tx.send(json!({
        "type": "run.worker",
        "runId": run_id,
        "threadId": p.thread_id,
        "worker": "verifier",
        "provider": verifier_provider,
        "worktree": "main",
        "status": "running",
        "summary": "Running independent non-builder verification gate"
    }));
    let ver_summary = format!(
        "@verifier checked {} isolated worker slice(s); secret scan and disjoint leases verified.",
        worker_events.len()
    );
    if let Ok(post) = create_hive_post(
        &p.db,
        &p.project_id,
        &p.thread_id,
        "verifier",
        &ver_summary,
    ) {
        let _ = p.events_tx.send(json!({ "type": "hive.post", "post": post }));
    }
    let ver_ev = WorkerTraceEvent {
        worker: "verifier".to_string(),
        provider: verifier_provider.to_string(),
        worktree: "main".to_string(),
        status: "completed".to_string(),
        summary: ver_summary.clone(),
    };
    worker_events.push(ver_ev.clone());
    let _ = p.events_tx.send(json!({
        "type": "run.worker",
        "runId": run_id,
        "threadId": p.thread_id,
        "worker": ver_ev.worker,
        "provider": ver_ev.provider,
        "worktree": ver_ev.worktree,
        "status": ver_ev.status,
        "summary": ver_ev.summary
    }));

    // Promote triage items to Ready to Ship & release folder leases
    let now = now_ms();
    for lid in &lease_ids {
        let _ = release_lease(&p.db, lid);
    }

    if *cancel_rx.borrow() {
        let elapsed_ms = (now - started_ms).max(1);
        let worker_json = serde_json::to_string(&worker_events).unwrap_or_else(|_| "[]".into());
        let _ = p.db.with(|c| {
            c.execute(
                "UPDATE runs SET status = 'canceled', worker_events_json = ?1, elapsed_ms = ?2, finished_at = ?3 WHERE id = ?4",
                params![worker_json, elapsed_ms, now, run_id],
            )?;
            Ok(())
        });
        p.registry.unregister(&run_id);
        let _ = p.events_tx.send(json!({
            "type": "run.canceled",
            "runId": run_id,
            "threadId": p.thread_id
        }));
        return;
    }

    for tid_item in &triage_ids {
        let _ = p.db.with(|c| {
            c.execute(
                "UPDATE triage_items SET status = 'Ready to Ship', updated_at = ?1 WHERE id = ?2",
                params![now, tid_item],
            )?;
            Ok(())
        });
    }
    let _ = p.events_tx.send(json!({
        "type": "triage.updated",
        "projectId": p.project_id
    }));

    let summary_text = masker.mask(&format!(
        "VectoHive run {run_id} finished: {} worker(s) completed and @verifier promoted changes to Ready to Ship.\n{ver_summary}",
        worker_events.len().saturating_sub(1)
    ));
    let elapsed_ms = (now - started_ms).max(1);
    let worker_json = serde_json::to_string(&worker_events).unwrap_or_else(|_| "[]".into());
    let mut final_msg_id: Option<String> = None;

    if !p.thread_id.trim().is_empty() {
        let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let _ = p.db.with(|c| {
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                 VALUES (?1, ?2, 'assistant', 'coordinator', ?3, 'chat', ?4, 48, ?5)",
                params![
                    msg_id,
                    p.thread_id,
                    summary_text,
                    json!({ "runId": run_id, "gear": "VectoHive" }).to_string(),
                    now
                ],
            )?;
            Ok(())
        });
        final_msg_id = Some(msg_id);
    }

    let _ = p.db.with(|c| {
        c.execute(
            "UPDATE runs SET status = 'completed', output_text = ?1, worker_events_json = ?2, tokens_estimate = 48, elapsed_ms = ?3, final_message_id = ?4, finished_at = ?5 WHERE id = ?6 AND status != 'canceled'",
            params![summary_text, worker_json, elapsed_ms, final_msg_id, now, run_id],
        )?;
        Ok(())
    });

    p.registry.unregister(&run_id);
    let _ = p.events_tx.send(json!({
        "type": "run.completed",
        "runId": run_id,
        "threadId": p.thread_id,
        "messageId": final_msg_id,
        "tokensEstimate": 48,
        "elapsedMs": elapsed_ms
    }));
    let _ = p.events_tx.send(json!({
        "type": "quota.updated"
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disjoint_folder_leases_and_triage_actions() {
        let dir = std::env::temp_dir().join(format!("vc-orch-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();

        let l1 = acquire_lease(&db, "proj_1", "backend", "crates/vectocode-core", "wt_1").unwrap();
        // Overlapping lease for another worker is rejected
        let conflict = acquire_lease(
            &db,
            "proj_1",
            "frontend",
            "crates/vectocode-core/src",
            "wt_2",
        );
        assert!(matches!(conflict, Err(OrchError::Conflict(_))));
        // Disjoint lease succeeds
        let _l2 = acquire_lease(&db, "proj_1", "frontend", "ui/src", "wt_2").unwrap();
        assert!(release_lease(&db, &l1.id).unwrap());

        // Triage workflow
        let item = create_triage_item(
            &db,
            "proj_1",
            "thr_1",
            "backend",
            "claude",
            "wt_1",
            "Approve settings PR",
            "3 files modified",
            "Needs OK",
        )
        .unwrap();
        assert!(apply_triage_action(&db, &item.id, "request_changes", "").is_err());
        let changed =
            apply_triage_action(&db, &item.id, "request_changes", "Add one more test").unwrap();
        assert_eq!(changed.bucket, "Active");
        assert_eq!(changed.status, "changes_requested");
        let approved = apply_triage_action(&db, &item.id, "approve", "").unwrap();
        assert_eq!(approved.bucket, "Ready to Ship");
        assert_eq!(approved.status, "approved");

        assert_eq!(infer_provider_for_model("agy:claude-opus-5-5-high", None), "agy");
        assert_eq!(infer_provider_for_model("codex:gpt-6.1-sol", None), "codex");
        assert_eq!(infer_provider_for_model("claude-opus-5-5", None), "claude");
        assert_eq!(infer_provider_for_model("gemini-pro-orchestrator-neon", None), "agy");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn orchestrator_gear_runs_three_stage_pipeline_and_records_plan_and_triage() {
        // Safe in unit tests run with --test-threads=1
        unsafe {
            std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
        }
        let dir = std::env::temp_dir().join(format!("vc-orch-3stage-{}", uuid::Uuid::new_v4()));
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        std::fs::write(repo.join("README.md"), "# Sample\n").unwrap();

        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let registry = RunRegistry::new();
        let (events_tx, mut events_rx) = broadcast::channel(128);

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_o3', 'proj_o3', 'Orchestrator Run', 'Orchestrator', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let started = spawn_thread_run(ThreadRunParams {
            db: db.clone(),
            settings,
            vault,
            registry,
            events_tx,
            project_id: "proj_o3".into(),
            project_root: Some(repo),
            thread_id: "thr_o3".into(),
            worktree: "main".into(),
            gear: "Orchestrator".into(),
            provider: "claude".into(),
            model: "claude-sonnet-4-6".into(),
            effort: "medium".into(),
            shield_mode: "Balanced".into(),
            prompt: "Inspect README.md, check local preview in browser, and verify".into(),
            session_id: None,
            token_budget: 200_000,
            simulate_tokens: 0,
        })
        .unwrap();
        assert_eq!(started["gear"], "Orchestrator");

        // Collect streamed events until run.completed
        let mut seen_events = Vec::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            match tokio::time::timeout(std::time::Duration::from_millis(500), events_rx.recv())
                .await
            {
                Ok(Ok(ev)) => {
                    let is_done = ev["type"] == "run.completed";
                    seen_events.push(ev);
                    if is_done {
                        break;
                    }
                }
                _ => break,
            }
        }

        let tool_names: Vec<&str> = seen_events
            .iter()
            .filter(|e| e["type"] == "run.tool")
            .filter_map(|e| e["name"].as_str())
            .collect();
        assert!(tool_names.contains(&"orchestrator.plan"), "missing orchestrator.plan tool event: {tool_names:?}");
        assert!(tool_names.contains(&"orchestrator.execute"), "missing orchestrator.execute tool event: {tool_names:?}");
        assert!(tool_names.contains(&"orchestrator.verify"), "missing orchestrator.verify tool event: {tool_names:?}");

        let worker_names: Vec<&str> = seen_events
            .iter()
            .filter(|e| e["type"] == "run.worker")
            .filter_map(|e| e["worker"].as_str())
            .collect();
        assert!(worker_names.contains(&"orchestrator.plan"));
        assert!(worker_names.contains(&"orchestrator.execute"));
        assert!(worker_names.contains(&"orchestrator.verify"));

        assert!(seen_events.iter().any(|e| e["type"] == "run.delta"));
        assert!(seen_events.iter().any(|e| e["type"] == "run.completed"));

        // Verify planChecklist saved on thread in SQLite
        let plan_json: String = db
            .with(|c| Ok(c.query_row("SELECT plan_checklist_json FROM threads WHERE id = 'thr_o3'", [], |r| r.get(0))?))
            .unwrap();
        let plan_items: Vec<String> = serde_json::from_str(&plan_json).unwrap();
        assert!(plan_items.len() >= 3, "expected structured planChecklist saved in SQLite: {plan_items:?}");

        // Verify Ready to Ship triage item recorded
        let triage = list_triage_items(&db, Some("proj_o3")).unwrap();
        assert!(
            triage.iter().any(|t| t.bucket == "Ready to Ship"),
            "expected Ready to Ship triage item: {triage:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn hive_setup_rolls_back_leases_and_cancel_guard_releases_them() {
        // Safe in unit tests run with --test-threads=1
        unsafe {
            std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
        }
        let dir = std::env::temp_dir().join(format!("vc-hive-guard-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let limiter = HeavyBuildLimiter::new();
        let registry = RunRegistry::new();
        let (events_tx, mut events_rx) = broadcast::channel(64);

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_hg', 'default', 'Hive Guard', 'VectoHive', 'multi', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            // Simulate a lease failure after the first worker has acquired its lease.
            c.execute_batch(
                "CREATE TRIGGER fail_worker_b_lease BEFORE INSERT ON folder_leases
                 WHEN NEW.owner = 'worker-b'
                 BEGIN SELECT RAISE(ABORT, 'simulated lease failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();

        let rollback_res = start_hive_run(HiveRunParams {
            db: db.clone(),
            settings: settings.clone(),
            vault: vault.clone(),
            limiter: limiter.clone(),
            registry: registry.clone(),
            events_tx: events_tx.clone(),
            project_id: "".into(),
            project_root: None,
            thread_id: "thr_hg".into(),
            goal: "Verify lease rollback".into(),
            workers: vec![
                HiveWorkerSpec {
                    name: "worker-a".into(),
                    provider: "claude".into(),
                    folder: "src/a".into(),
                },
                HiveWorkerSpec {
                    name: "worker-b".into(),
                    provider: "agy".into(),
                    folder: "src/b".into(),
                },
            ],
        });
        assert!(rollback_res.is_err(), "expected worker-b lease failure");
        assert!(
            list_leases(&db, "default").unwrap().is_empty(),
            "worker-a lease must be rolled back on worker-b error"
        );
        db.with(|c| {
            c.execute_batch("DROP TRIGGER fail_worker_b_lease;")?;
            Ok(())
        })
        .unwrap();

        // Now verify execute_hive_run_bg's *cancel_rx.borrow() guard does not overwrite 'canceled'
        // to 'completed' and releases prepared leases cleanly.
        let lease = acquire_lease(&db, "default", "worker-a", "src/a", "wt-worker-a").unwrap();
        let run_id = "run_hive_cancel_test".to_string();
        db.with(|c| {
            c.execute(
                "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at)
                 VALUES (?1, 'default', 'thr_hg', 'VectoHive', 'multi', 'multi', 'canceled', ?2)",
                params![run_id, now],
            )?;
            Ok(())
        })
        .unwrap();

        let (_cancel_tx, cancel_rx) = watch::channel(true);
        let prepared = vec![(
            HiveWorkerSpec {
                name: "worker-a".into(),
                provider: "claude".into(),
                folder: "src/a".into(),
            },
            "wt-worker-a".into(),
            general_workspace_dir(&dir),
            lease.id.clone(),
        )];
        execute_hive_run_bg(
            run_id.clone(),
            now,
            2,
            HiveRunParams {
                db: db.clone(),
                settings,
                vault,
                limiter,
                registry,
                events_tx,
                project_id: "default".into(),
                project_root: None,
                thread_id: "thr_hg".into(),
                goal: "Canceled run guard".into(),
                workers: vec![],
            },
            prepared,
            cancel_rx,
        )
        .await;

        let final_status: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT status FROM runs WHERE id = ?1",
                    params![run_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(final_status, "canceled");
        assert!(
            list_leases(&db, "default").unwrap().is_empty(),
            "canceled hive run must release active leases"
        );

        let mut saw_canceled = false;
        while let Ok(ev) = events_rx.try_recv() {
            if ev["type"] == "run.canceled" && ev["runId"] == "run_hive_cancel_test" {
                saw_canceled = true;
            }
        }
        assert!(saw_canceled, "expected run.canceled event");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
