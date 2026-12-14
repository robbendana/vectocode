//! Run orchestration, atomic steering queue, explicit execution gates,
//! parallel VectoFleet runner, and managed Preview Server lifecycle.
mod director;
pub mod fleet_runner;
mod path;
pub mod planner;
pub mod preview_servers;
pub mod queue;
mod runner;
pub mod triage;

#[cfg(test)]
mod tests;

use crate::commands::context;
use crate::db::{Db, DbError, DbResult, now_ms};
use crate::evidence::{self, GitEvidence};
use crate::routing::{self, Decision};
use crate::settings::SettingsStore;
use crate::vault::SecretVault;
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use thiserror::Error;
use tokio::sync::{broadcast, watch};

pub use director::DirectorApproval;
pub use fleet_runner::{
    FolderLease, HeavyBuildGuard, HeavyBuildLimiter, HivePost, HiveRunParams, HiveWorkerSpec,
    acquire_lease, create_hive_post, list_hive_posts, list_leases, paths_overlap, release_lease,
    start_hive_run,
};
pub(crate) use fleet_runner::start_team;
pub use planner::{
    compact_planner_card_summary, infer_provider_for_model, resolve_local_endpoint_url,
    validate_planner_executor_pairing,
};
pub(crate) use planner::resolved_executor;
pub use preview_servers::{PreviewServerInfo, PreviewServerManager};
pub use queue::{
    SteerClaim, SteerClaimGuard, claim_auto_drain_steers, claim_queued_steer,
    finalize_queued_steer, finalize_steer_claim, recover_orphaned_steer_claims,
    release_queued_steer, release_steer_claim,
};
pub use triage::{
    ExecutionGate, TriageItem, apply_pending_desktop_triage_action, apply_pending_triage_action,
    apply_triage_action, create_triage_item, dismiss_archived_thread_triage,
    dismiss_pending_triage_for_thread, evaluate_execution_gate, has_explicit_destructive_action,
    list_triage_items, reviewable_triage_items,
};

use runner::execute_thread_run_bg;

/// Broadcasts an orchestrator event, logging a warning if active listeners fail to receive it.
pub(super) fn emit_event(tx: &broadcast::Sender<Value>, payload: Value) {
    if tx.receiver_count() > 0 && tx.send(payload).is_err() {
        tracing::warn!("Could not broadcast orchestrator event to live listeners.");
    }
}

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


fn ts_to_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}


#[derive(Clone, Default)]
pub struct RunRegistry {
    plans: Arc<Mutex<HashMap<String, path::Pending>>>,
    active: Arc<Mutex<HashMap<String, watch::Sender<bool>>>>,
    executor: Option<Arc<ExecutorLock>>,
}

struct ExecutorLock {
    id: String,
    file: File,
}

impl Drop for ExecutorLock {
    fn drop(&mut self) {
        // Release when the last registry clone exits. On Unix another thread
        // can fork a child which briefly holds a duplicate until exec. Merely
        // closing our handle would leave a dead run looking live on restart.
        if let Err(error) = self.file.unlock() {
            tracing::warn!(%error, "Could not release the local executor lock.");
        }
    }
}

impl RunRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// A local engine holds its lock until the last run or server clone exits.
    pub fn open(db: &Db) -> DbResult<Self> {
        let dir = db.data_dir.join("execution-locks");
        std::fs::create_dir_all(&dir)?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(&id))?;
        file.try_lock().map_err(|error| {
            DbError::Other(format!("Unable to track local run ownership: {error}"))
        })?;

        reconcile_interrupted_runs(db, &dir)?;
        Ok(Self {
            executor: Some(Arc::new(ExecutorLock { id, file })),
            ..Self::default()
        })
    }

    fn execution_owner(&self) -> Option<&str> {
        self.executor.as_ref().map(|executor| executor.id.as_str())
    }

    pub(crate) fn owns_active(&self, id: &str, owner: Option<&str>) -> bool {
        owner == self.execution_owner()
            && self
                .active
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .contains_key(id)
    }

    pub fn running_count(&self) -> usize {
        self.active.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Stop only this process's active work when leaving the desktop.
    pub fn stop_on_exit(&self) {
        for (_, cancel) in self
            .active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
        {
            let _ = cancel.send(true);
        }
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
        self.plans
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(run_id);
        self.active
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(run_id);
    }

    pub fn cancel(&self, run_id: &str) -> bool {
        self.plans
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(run_id);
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

fn reconcile_interrupted_runs(db: &Db, dir: &Path) -> DbResult<()> {
    let owners: Vec<String> = db.with(|connection| {
        let mut query = connection.prepare(
            "SELECT DISTINCT execution_owner FROM runs WHERE execution_owner IS NOT NULL AND
             (status = 'running' OR (status = 'canceled' AND id IN (SELECT run_id FROM folder_leases WHERE active = 1)))",
        )?;
        Ok(query.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?)
    })?;
    for owner in owners {
        if uuid::Uuid::parse_str(&owner).is_err() {
            continue;
        }
        let file = match OpenOptions::new().write(true).open(dir.join(&owner)) {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(%error, "Could not confirm ownership of an unfinished run.");
                continue;
            }
        };
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => continue,
            Err(error) => {
                tracing::warn!(%error, "Could not check ownership of an unfinished run.");
                continue;
            }
        }
        let now = now_ms();
        db.with(|connection| {
            let tx = connection.unchecked_transaction()?;
            tx.execute(
                "UPDATE runs SET status = 'interrupted', finished_at = ?1, elapsed_ms = MAX(0, COALESCE(checkpoint_at, started_at) - started_at)
                 WHERE execution_owner = ?2 AND status = 'running'",
                params![now, owner],
            )?;
            // Only this executor's team reservations can be reconciled. The working copies
            // are retained, and no interrupted provider is automatically restarted.
            tx.execute(
                "UPDATE folder_leases SET active = 0, released_at = ?1 WHERE active = 1 AND run_id IN
                 (SELECT id FROM runs WHERE execution_owner = ?2 AND status IN ('interrupted', 'canceled'))",
                params![now, owner],
            )?;
            tx.execute(
                "UPDATE triage_items SET status = 'Needs OK', summary = 'Team interrupted. Inspect the saved worktree before continuing.', updated_at = ?1
                 WHERE decision = 'pending' AND run_id IN
                 (SELECT id FROM runs WHERE execution_owner = ?2 AND status = 'interrupted' AND finished_at = ?1)",
                params![now, owner],
            )?;
            tx.execute(
                "UPDATE threads SET status = 'waiting', updated_at = ?1, cli_session_id = '' WHERE status = 'running'
                    AND id IN (SELECT thread_id FROM runs WHERE execution_owner = ?2 AND status = 'interrupted' AND finished_at = ?1)
                    AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id = threads.id AND status = 'running')",
                params![now, owner],
            )?;
            tx.commit()?;
            Ok(())
        })?;
    }
    if let Err(error) = queue::recover_orphaned_steer_claims(db) {
        tracing::warn!(%error, "Could not recover orphaned steering queue claims on startup.");
    }
    Ok(())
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub git_evidence: Option<GitEvidence>,
    pub worker: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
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
    pub handoff_source_id: Option<String>,
    pub resumed_from: Option<String>,
    pub worktree: Option<String>,
    pub checkpoint_at: Option<String>,
    pub checkpoint_stage: Option<String>,
    pub request_message_id: Option<String>,
    pub git_evidence: Option<GitEvidence>,
    pub routing: Option<Decision>,
}

pub fn list_thread_runs(db: &Db, thread_id: &str) -> DbResult<Vec<RunRecord>> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, thread_id, gear, provider, model, status, output_text, tool_events_json,
                    worker_events_json, tokens_estimate, elapsed_ms, final_message_id, started_at, finished_at, handoff_source_id,
                    worktree_label, checkpoint_at, checkpoint_stage, request_message_id, git_evidence_json, resumed_from, routing_json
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
                    handoff_source_id: r.get(14)?,
                    resumed_from: r.get(20)?,
                    routing: r.get::<_, Option<String>>(21)?
                        .and_then(|raw| serde_json::from_str(&raw).ok()),
                    worktree: r.get(15)?,
                    checkpoint_at: r.get::<_, Option<i64>>(16)?.map(ts_to_iso),
                    checkpoint_stage: r.get(17)?,
                    request_message_id: r.get(18)?,
                    git_evidence: r.get::<_, Option<String>>(19)?
                        .and_then(|raw| serde_json::from_str(&raw).ok()),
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
    let now = now_ms();
    let canceled = db.with(|c| {
        let tx = c.unchecked_transaction()?;
        let changed = tx.execute(
            "UPDATE runs SET status = 'canceled', finished_at = COALESCE(finished_at, ?1)
             WHERE id = ?2 AND thread_id = ?3 AND status = 'running'
               AND (execution_owner IS NULL OR execution_owner = ?4)",
            params![now, run_id, thread_id, registry.execution_owner()],
        )?;
        if changed == 0 {
            let status: Option<String> = tx.query_row(
                "SELECT status FROM runs WHERE id = ?1 AND thread_id = ?2",
                params![run_id, thread_id],
                |row| row.get(0),
            ).optional()?;
            let result = match status.as_deref() {
                None => Err(OrchError::Invalid(format!("Run '{run_id}' not found."))),
                Some("canceled") => Ok(false),
                Some("running") => Err(OrchError::Conflict("This run is managed by another VectoCode process.".into())),
                Some(_) => Err(OrchError::Conflict("This run has already ended.".into())),
            };
            return Ok(result);
        }
        tx.execute(
            "UPDATE threads SET status = 'idle', updated_at = ?1 WHERE id = ?2 AND status = 'running'
             AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?2 AND status = 'running')",
            params![now, thread_id],
        )?;
        tx.commit()?;
        Ok(Ok(true))
    })??;
    if canceled {
        registry.cancel(run_id);
        emit_event(&events_tx, json!({
            "type": "run.canceled",
            "runId": run_id,
            "threadId": thread_id
        }));
    }
    Ok(json!({ "id": run_id, "status": "canceled" }))
}


pub struct ThreadRunParams {
    pub director: Option<DirectorApproval>,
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
    pub executor_model: String,
    pub executor_effort: String,
    pub shield_mode: String,
    pub prompt: String,
    pub token_budget: i64,
    pub simulate_tokens: i64,
    pub user_message: Option<RunUserMessage>,
    pub handoff: Option<RunHandoff>,
    pub routing: Option<Decision>,
    pub auto_drain_depth: u8,
}

pub struct RunUserMessage {
    pub id: String,
    pub content: String,
    pub metadata: Value,
}

pub struct RunHandoff {
    pub source_id: String,
    pub request_id: String,
    pub source_provider: String,
    pub source_excerpt: String,
    pub source_check: Option<GitEvidence>,
    pub source_checkout: Option<String>,
    pub source_base: Option<String>,
    pub checkpoint: Option<Value>,
}

/// Starts an async streaming run (`Quick` single-pass, `VectoFlow` Planner -> Executor,
/// or `Orchestrator` 3-stage autonomous Plan -> Execute -> Verify)
/// and returns immediately with the created run metadata.
pub fn spawn_thread_run(p: ThreadRunParams) -> OrchResult<Value> {
    spawn_checked_thread_run(p, None, false, None)
}

pub fn spawn_path_run(p: ThreadRunParams) -> OrchResult<Value> {
    spawn_checked_thread_run(p, None, true, None)
}

pub(crate) fn spawn_voice_run(
    p: ThreadRunParams,
    checkout: &str,
    reviewed_mode: &str,
    require_plan_approval: bool,
) -> OrchResult<Value> {
    spawn_checked_thread_run(
        p,
        Some((checkout, reviewed_mode)),
        require_plan_approval,
        None,
    )
}

pub fn spawn_frame_run(
    p: ThreadRunParams,
    frames: crate::adapters::images::ApprovedFrames,
) -> OrchResult<Value> {
    if p.gear != "Quick"
        || p.handoff.is_some()
        || p.routing.is_some()
        || !frames.matches(
            &p.project_id,
            &p.thread_id,
            &p.worktree,
            &p.provider,
            &p.model,
        )
    {
        return Err(OrchError::Invalid(
            "Review the image destination in Spark before sending.".into(),
        ));
    }
    let dir = crate::git::execution_dir(
        &p.db.data_dir,
        Some(&p.project_id),
        p.project_root.as_deref(),
        Some(&p.worktree),
    )
    .map_err(|_| OrchError::Conflict("Open the chosen working copy.".into()))?;
    let checkout = evidence::checkout_key(&dir)
        .ok_or_else(|| OrchError::Conflict("Check the chosen working copy.".into()))?;
    spawn_checked_thread_run(p, Some((&checkout, "Quick")), false, Some(frames))
}

fn spawn_checked_thread_run(
    mut p: ThreadRunParams,
    voice_checkout: Option<(&str, &str)>,
    require_plan_approval: bool,
    frames: Option<crate::adapters::images::ApprovedFrames>,
) -> OrchResult<Value> {
    if let Err(msg) = validate_planner_executor_pairing(&p.gear, &p.model, &p.executor_model) {
        return Err(OrchError::Invalid(msg));
    }
    if let Some(approval) = &p.director {
        approval.validate(&p)?;
    }
    let planner = p
        .routing
        .as_ref()
        .and_then(|r| r.planner.as_ref())
        .map(|a| a.target.provider.as_str())
        .unwrap_or(&p.provider);
    if require_plan_approval
        && (p.gear != "VectoFlow"
            || p.handoff.is_some()
            || (!crate::adapters::can_request_plan(planner) && planner != "local"))
    {
        return Err(OrchError::Invalid(
            "Path needs a supported read-only planner and a fresh task.".into(),
        ));
    }
    enum Launch {
        Reuse(Value),
        Start(PathBuf),
    }
    let cwd = crate::git::execution_dir(
        &p.db.data_dir,
        Some(&p.project_id),
        p.project_root.as_deref(),
        Some(&p.worktree),
    )
    .ok();
    let run_id = format!("run_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let started_ms = now_ms();
    let started_iso = ts_to_iso(started_ms);

    let handoff_source = p.handoff.as_ref().map(|handoff| handoff.source_id.as_str());
    let request_id = p
        .handoff
        .as_ref()
        .map(|handoff| handoff.request_id.as_str());
    let checkout_key = cwd.as_deref().and_then(evidence::checkout_key);
    let base_commit = p
        .handoff
        .as_ref()
        .and_then(|h| h.source_base.clone())
        .or_else(|| cwd.as_deref().and_then(evidence::head_commit));
    let resumed_from = p
        .handoff
        .as_ref()
        .filter(|h| h.checkpoint.is_some())
        .map(|h| h.source_id.as_str());
    let launch = p.db.with(|c| {
        let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        if let Some(request_id) = request_id {
            let prior = tx.query_row(
                "SELECT r.id, r.provider, r.model, r.status, r.started_at, r.handoff_source_id, r.resumed_from, m.content
                 FROM runs r LEFT JOIN messages m ON m.id = r.request_message_id AND m.thread_id = r.thread_id
                 WHERE r.thread_id = ?1 AND r.handoff_request_id = ?2",
                params![p.thread_id, request_id],
                |row| Ok(json!({
                    "id": row.get::<_, String>(0)?, "threadId": p.thread_id, "gear": p.gear,
                    "provider": row.get::<_, String>(1)?, "model": row.get::<_, String>(2)?,
                    "status": row.get::<_, String>(3)?, "startedAt": ts_to_iso(row.get(4)?),
                    "handoffSourceId": row.get::<_, Option<String>>(5)?,
                    "resumedFrom": row.get::<_, Option<String>>(6)?,
                    "sameRequest": row.get::<_, Option<String>>(7)?.as_deref() == p.user_message.as_ref().map(|msg| msg.content.as_str()),
                })),
            ).optional()?;
            if let Some(prior) = prior { return Ok(Ok(Launch::Reuse(prior))); }
            if let Some(source) = resumed_from {
                let taken: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM runs WHERE resumed_from = ?1)", [source], |row| row.get(0),
                )?;
                if taken {
                    return Ok(Err(OrchError::Conflict("A continuation already exists for this interruption.".into())));
                }
            }
            if p.handoff.as_ref().and_then(|h| h.source_checkout.as_ref())
                .is_some_and(|prior| Some(prior) != checkout_key.as_ref()) {
                return Ok(Err(OrchError::Conflict("The task folder or Git branch has changed. Return to the original checkout.".into())));
            }
        }
        if p.user_message.is_some() && voice_checkout.is_none() {
            // A message can wait behind routing or model discovery. Recheck its
            // conversation, checkout and permissions in the launch transaction.
            let active = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads t WHERE t.id=?1 AND t.project_id=?2 AND t.archived=0
                 AND (t.project_id='default' OR EXISTS(SELECT 1 FROM projects WHERE id=t.project_id AND archived=0))
                 AND COALESCE(NULLIF(t.worktree_path,''),'main')=?3 AND t.shield_mode=?4)",
                params![p.thread_id,p.project_id,p.worktree,p.shield_mode], |row|row.get::<_,bool>(0),
            )?;
            if !active { return Ok(Err(OrchError::Conflict(
                "The conversation, working copy or permissions changed. Reopen the active conversation and check the destination.".into(),
            ))); }
        }
        if p.director.is_some() && !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?1 AND mode='Orchestrator' AND model=?2 AND provider=?3 AND effort=?4)",
            params![p.thread_id,p.model,p.provider,p.effort],|row|row.get::<_,bool>(0),
        )? {
            return Ok(Err(OrchError::Conflict("The lead or mode changed. Review your helpers again.".into())));
        }
        if let Some((checkout, reviewed_mode)) = voice_checkout {
            let valid = checkout_key.as_deref() == Some(checkout) && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads t WHERE t.id=?1 AND t.project_id=?2 AND t.archived=0
                 AND (t.project_id='default' OR EXISTS(SELECT 1 FROM projects WHERE id=t.project_id AND archived=0))
                 AND t.model=?3 AND t.provider=?4 AND t.effort=?5 AND t.mode=?6 AND t.shield_mode=?7
                 AND COALESCE(NULLIF(t.worktree_path,''),'main')=?8)",
                params![p.thread_id,p.project_id,p.model,p.provider,p.effort,reviewed_mode,p.shield_mode,p.worktree],
                |row|row.get::<_,bool>(0),
            )?;
            if !valid { return Ok(Err(OrchError::Conflict("The reviewed destination changed.".into()))); }
        }
        // Check after replay lookup. Retries must see the already-created run.
        let goal=p.user_message.as_ref().and_then(|m|m.metadata["goalId"].as_str()).map(str::to_owned);
        let coordinated = goal.is_some() || p.director.is_some() || require_plan_approval || voice_checkout.is_some() || p.routing.is_some() || p.handoff.is_some();
        let busy: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE status = 'running' AND
             (thread_id = ?1 OR (checkout_key = ?2 AND
                    (?3 OR EXISTS (SELECT 1 FROM work_goals g WHERE g.run_id=runs.id AND g.proof<>'') OR id GLOB 'run_fleet_*' OR gear IN ('VectoFlow','Orchestrator') OR routing_json IS NOT NULL OR handoff_source_id IS NOT NULL))))",
            params![p.thread_id, checkout_key, coordinated], |row| row.get(0),
        )?;
        if busy {
            return Ok(Err(OrchError::Conflict(
                "Work is already running in this conversation or checkout. Wait for it to finish or use another worktree.".into(),
            )));
        }
        if let Some(decision) = &p.routing
            && !routing::recheck(&tx, decision, None)? {
            return Ok(Err(OrchError::Conflict(
                "A provider's availability changed before starting. Check the next available connection.".into(),
            )));
        }
        let Some(cwd) = cwd.filter(|path| path.is_dir()) else {
            return Ok(Err(OrchError::Conflict(
                "The selected workspace is unavailable. Choose an existing folder or worktree and try again.".into(),
            )));
        };
        if let Some(goal_id)=goal{
            let grant=tx.query_row("UPDATE work_goals SET run_id=?1 WHERE id=?2 AND project_id=?3 AND thread_id=?4 AND wt=?5 AND objective=?6 AND model=?7
            AND provider=?8 AND gear=?9 AND shield=?10 AND effort=?11 AND expires>?12 AND run_id IS NULL AND visible=1
            AND EXISTS(SELECT 1 FROM threads WHERE id=?4 AND project_id=?3 AND archived=0 AND model=?7 AND provider=?8 AND mode=?9 AND shield_mode=?10 AND effort=?11 AND COALESCE(NULLIF(worktree_path,''),'main')=?5)
            RETURNING hours,proof",params![run_id,goal_id,p.project_id,p.thread_id,p.worktree,p.prompt,p.model,p.provider,p.gear,p.shield_mode,p.effort,started_ms],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?))).optional()?;
            let Some((hours,proof))=grant else{return Ok(Err(OrchError::Conflict("This goal expired, was already submitted or changed. Check this chat and try again.".into())))};
            if !proof.is_empty() && (p.routing.is_some() || require_plan_approval || frames.is_some() || p.handoff.is_some()){
                return Ok(Err(OrchError::Conflict("A verified goal uses the selected model. Review this task separately.".into())))
            }
            if let Some(m)=p.user_message.as_mut(){
                m.metadata["hours"]=json!(hours);
                m.metadata["deadline"]=json!(if hours>0 { started_ms+hours*3600000 } else { i64::MAX });
                m.metadata["checkProof"]=json!(proof);
            }
            if proof.is_empty() {
                p.prompt=format!("Work toward this goal now. Plan the steps, carry out permitted changes, check edge cases and review the result. Report evidence for each criterion and anything blocked or unverified.\n{}",p.prompt);
            }
        }
        tx.execute(
            "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at, handoff_source_id, handoff_request_id, worktree_label, execution_owner, request_message_id, checkout_key, base_commit, resumed_from, routing_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running', ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                run_id,
                p.project_id,
                p.thread_id,
                p.gear,
                p.provider,
                p.model,
                started_ms, handoff_source, request_id, p.worktree, p.registry.execution_owner(),
                p.user_message.as_ref().map(|message| &message.id), checkout_key, base_commit, resumed_from,
                p.routing.as_ref().map(|route| json!(route).to_string()),
            ],
        )?;
        if let Some(message) = &p.user_message {
            tx.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at, context_key)
                 VALUES (?1, ?2, 'user', 'user', ?3, 'chat', ?4, ?5, ?6, ?7)",
                params![message.id, p.thread_id, message.content, message.metadata.to_string(),
                    context::estimate(if message.metadata["documents"].is_array() { &p.prompt } else { &message.content }), started_ms, context::scope(&p.provider, &p.model, checkout_key.as_deref())],
            )?;
        }
        tx.execute(
            "UPDATE threads SET status = 'running', updated_at = ?1, context_model = ?3, context_provider = ?4
             WHERE id = ?2",
            params![started_ms, p.thread_id, p.model, p.provider],
        )?;
        tx.commit()?;
        Ok(Ok(Launch::Start(cwd)))
    })??;
    let cwd = match launch {
        Launch::Start(cwd) => cwd,
        Launch::Reuse(mut existing) => {
            if existing["provider"] != p.provider
                || existing["model"] != p.model
                || existing["handoffSourceId"].as_str() != handoff_source
                || existing["resumedFrom"].as_str() != resumed_from
                || existing["sameRequest"] != true
            {
                return Err(OrchError::Conflict(
                    "This handoff request was already used for different work.".into(),
                ));
            }
            if let Some(obj) = existing.as_object_mut() {
                obj.remove("sameRequest");
            }
            existing["reused"] = json!(true);
            return Ok(existing);
        }
    };

    let cancel_rx = p.registry.register(&run_id);
    emit_event(&p.events_tx, json!({
        "type": "run.started",
        "runId": run_id,
        "threadId": p.thread_id,
        "gear": p.gear,
        "provider": p.provider,
        "model": p.model,
        "handoffSourceId": handoff_source,
        "resumedFrom": resumed_from,
        "routing": p.routing,
    }));

    let run_summary = json!({
        "id": run_id,
        "threadId": p.thread_id,
        "gear": p.gear,
        "provider": p.provider,
        "model": p.model,
        "handoffSourceId": handoff_source,
        "resumedFrom": resumed_from,
        "routing": p.routing,
        "status": "running",
        "startedAt": started_iso
    });

    let run_id_bg = run_id.clone();
    tokio::spawn(async move {
        execute_thread_run_bg(
            run_id_bg,
            started_ms,
            p,
            cwd,
            checkout_key,
            base_commit,
            (cancel_rx, require_plan_approval, frames),
        )
        .await;
    });

    Ok(run_summary)
}


fn record_provider_process(db: &Db, run_id: &str, pid: u32) {
    if let Err(error) = db.with(|c| {
        c.execute(
            "UPDATE runs SET provider_pid = ?1 WHERE id = ?2 AND status = 'running'",
            params![pid, run_id],
        )?;
        Ok(())
    }) {
        tracing::warn!(%error, "Could not save the provider process reference.");
    }
}

fn save_run_checkpoint(
    db: &Db,
    run_id: &str,
    stage: &str,
    tool_events: &[ToolTraceEvent],
    worker_events: &[WorkerTraceEvent],
) {
    let tool_json = json!(tool_events).to_string();
    let worker_json = json!(worker_events).to_string();
    if let Err(error) = db.with(|connection| {
        connection.execute(
            "UPDATE runs SET checkpoint_at = ?1, checkpoint_stage = ?2,
                             tool_events_json = ?3, worker_events_json = ?4
             WHERE id = ?5 AND status = 'running'",
            params![now_ms(), stage, tool_json, worker_json, run_id],
        )?;
        Ok(())
    }) {
        tracing::warn!(%error, "Could not save run progress.");
    }
}

