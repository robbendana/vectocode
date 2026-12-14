//! Atomic `steering_queue` claim/commit/release helpers and post-run auto-drain.
use super::{RunUserMessage, ThreadRunParams, emit_event, spawn_thread_run};
use crate::db::{Db, DbResult};
use rusqlite::OptionalExtension;
use serde_json::json;

pub use crate::commands::{
    STEER_STATE_CLAIMED, STEER_STATE_DELIVERED, STEER_STATE_QUEUED, SteerClaim, SteerClaimGuard,
    claim_auto_drain_steers, claim_queued_steer, finalize_steer_claim,
    recover_orphaned_steer_claims, release_steer_claim,
};

/// Alias for `finalize_steer_claim` for readability at steer promotion call sites.
pub fn finalize_queued_steer(db: &Db, claim: &SteerClaim, run_id: &str) -> Result<usize, String> {
    finalize_steer_claim(db, claim, run_id)
}

/// Alias for `release_steer_claim` for readability at rollback call sites.
pub fn release_queued_steer(db: &Db, claim: &SteerClaim) -> Result<usize, String> {
    release_steer_claim(db, claim)
}

/// A CLI reads the prompt once. Snapshot just before execution and acknowledge
/// these exact rows with the finished run, so later edits and failed runs stay queued.
pub(super) fn pending_steers(db: &Db, run_id: &str) -> DbResult<Vec<(String, String)>> {
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT q.id, q.content FROM steering_queue q JOIN runs r ON r.thread_id = q.thread_id
             WHERE r.id = ?1 AND r.status = 'running' AND q.delivered = 0
               AND COALESCE(NULLIF(q.worktree_label, ''), 'main') = COALESCE(NULLIF(r.worktree_label, ''), 'main')
             ORDER BY q.created_at, q.rowid",
        )?;
        Ok(stmt
            .query_map([run_id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?)
    })
}

pub(super) fn with_steering(prompt: String, updates: &[(String, String)]) -> String {
    if updates.is_empty() {
        return prompt;
    }
    let updates: Vec<_> = updates.iter().map(|(_, text)| text).collect();
    format!(
        "{prompt}\n\nQueued user updates for this task, in order (JSON):\n{}",
        json!(updates)
    )
}

/// Atomically claims any `auto_drain = 1` follow-up rows for `(thread_id, worktree)`,
/// spawns the follow-up run, and marks the rows permanently delivered ONLY once
/// `spawn_thread_run` commits. If spawning conflicts or fails, `SteerClaimGuard`
/// restores the rows to `delivered = 0` so no user follow-up is ever dropped.
pub(super) fn spawn_auto_drain_followup(p: &ThreadRunParams) {
    if p.auto_drain_depth >= 8 {
        return;
    }
    let claim = match claim_auto_drain_steers(&p.db, &p.thread_id, &p.worktree) {
        Ok(Some(claim)) => claim,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!(%error, thread_id = %p.thread_id, "Could not inspect queued follow-up notes.");
            return;
        }
    };
    let guard = SteerClaimGuard::new(p.db.clone(), claim);
    let combined = guard.claim().combined_content();
    let current_shield = match p.db.with(|c| {
        Ok(c.query_row(
            "SELECT shield_mode FROM threads WHERE id = ?1",
            [&p.thread_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
    }) {
        Ok(Some(mode)) => mode,
        Ok(None) => p.shield_mode.clone(),
        Err(error) => {
            tracing::warn!(%error, thread_id = %p.thread_id, "Could not read thread shield mode for auto-drain.");
            p.shield_mode.clone()
        }
    };
    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let next_params = ThreadRunParams {
        director: None,
        db: p.db.clone(),
        settings: p.settings.clone(),
        vault: p.vault.clone(),
        registry: p.registry.clone(),
        events_tx: p.events_tx.clone(),
        project_id: p.project_id.clone(),
        project_root: p.project_root.clone(),
        thread_id: p.thread_id.clone(),
        worktree: p.worktree.clone(),
        gear: p.gear.clone(),
        provider: p.provider.clone(),
        model: p.model.clone(),
        effort: p.effort.clone(),
        executor_model: p.executor_model.clone(),
        executor_effort: p.executor_effort.clone(),
        shield_mode: current_shield,
        prompt: combined.clone(),
        token_budget: p.token_budget,
        simulate_tokens: 0,
        user_message: Some(RunUserMessage {
            id: user_msg_id,
            content: combined,
            metadata: json!({ "mentions": [], "autoDrained": true }),
        }),
        handoff: None,
        routing: None,
        auto_drain_depth: p.auto_drain_depth + 1,
    };
    let events_tx = p.events_tx.clone();
    let thread_id = p.thread_id.clone();
    tokio::spawn(async move {
        match spawn_thread_run(next_params) {
            Ok(run_val) => {
                let run_id = run_val["id"].as_str().unwrap_or("auto_drain");
                if let Err(error) = guard.commit(run_id) {
                    tracing::warn!(%error, thread_id = %thread_id, run_id = %run_id, "Could not finalize auto-drained steering claim.");
                }
                emit_event(
                    &events_tx,
                    json!({
                        "type": "thread.updated",
                        "threadId": thread_id
                    }),
                );
            }
            Err(error) => {
                tracing::warn!(%error, thread_id = %thread_id, "Could not auto-drain queued follow-up; releasing claim back to queue.");
                if let Err(rel_err) = guard.release() {
                    tracing::warn!(%rel_err, thread_id = %thread_id, "Could not release auto-drained steering claim.");
                }
            }
        }
    });
}
