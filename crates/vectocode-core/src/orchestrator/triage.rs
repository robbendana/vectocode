//! Explicit execution gates and triage card lifecycle management.
use super::{OrchError, OrchResult, ts_to_iso};
use crate::db::{Db, DbError, DbResult, now_ms};
use crate::evidence;
use crate::git::resolve_worktree_path;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_token: Option<String>,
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

/// Explicit, auditable reasons a run requires human approval (`Needs OK`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionGate {
    GuardedShield,
    PlanReview,
    DiffCheckFailed,
    ExplicitDestructiveAction,
}

impl ExecutionGate {
    pub fn label(self) -> &'static str {
        match self {
            Self::GuardedShield => "Guarded shield review",
            Self::PlanReview => "Plan review",
            Self::DiffCheckFailed => "Diff check failed",
            Self::ExplicitDestructiveAction => "Destructive or live action",
        }
    }
}

/// Matches only genuinely destructive or live-external operations — never ordinary
/// engineering words like "push", "deploy", "publish", or "production" in isolation.
pub fn has_explicit_destructive_action(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const EXPLICIT_PATTERNS: &[&str] = &[
        "git push --force",
        "git push -f",
        "force push",
        "force-push",
        "git reset --hard",
        "rm -rf",
        "remove-item -recurse -force",
        "rmdir /s /q",
        "delete repo",
        "delete repository",
        "delete branch",
        "drop database",
        "drop table",
        "deploy to prod",
        "deploy to production",
        "push to prod",
        "push to production",
        "npm publish",
        "cargo publish",
        "send live",
        "merge to main",
        "merge into main",
    ];
    EXPLICIT_PATTERNS.iter().any(|pat| lower.contains(pat))
}

/// Evaluates whether a run requires explicit human confirmation (`Needs OK`).
pub fn evaluate_execution_gate(
    shield_mode: &str,
    prompt: &str,
    diff_check_passed: bool,
) -> Option<ExecutionGate> {
    if shield_mode == "Guarded" {
        Some(ExecutionGate::GuardedShield)
    } else if shield_mode == "Plan" {
        Some(ExecutionGate::PlanReview)
    } else if !diff_check_passed {
        Some(ExecutionGate::DiffCheckFailed)
    } else if has_explicit_destructive_action(prompt) {
        Some(ExecutionGate::ExplicitDestructiveAction)
    } else {
        None
    }
}

/// Auto-dismisses superseded pending triage cards for a thread (e.g., on archive).
pub fn dismiss_pending_triage_for_thread(
    db: &Db,
    thread_id: &str,
    note: &str,
) -> DbResult<usize> {
    let now = now_ms();
    db.with(|c| {
        let changed = c.execute(
            "UPDATE triage_items
             SET status = 'Dismissed', decision = 'dismissed', decision_note = CASE WHEN decision_note = '' THEN ?1 ELSE decision_note END, updated_at = ?2
             WHERE thread_id = ?3 AND decision IN ('', 'pending')",
            params![note, now, thread_id],
        )?;
        Ok(changed)
    })
}

/// Sweeps any pending triage items belonging to archived threads so archived chats never leave frozen cards.
pub fn dismiss_archived_thread_triage(db: &Db) -> DbResult<usize> {
    let now = now_ms();
    db.with(|c| {
        let changed = c.execute(
            "UPDATE triage_items
             SET status = 'Dismissed', decision = 'dismissed', updated_at = ?1
             WHERE decision IN ('', 'pending')
               AND thread_id <> ''
               AND EXISTS (SELECT 1 FROM threads t WHERE t.id = triage_items.thread_id AND t.archived = 1)",
            params![now],
        )?;
        Ok(changed)
    })
}

pub fn list_triage_items(db: &Db, project_id: Option<&str>) -> DbResult<Vec<TriageItem>> {
    if let Err(error) = dismiss_archived_thread_triage(db) {
        tracing::warn!(%error, "Could not auto-dismiss archived thread triage items.");
    }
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

// Fingerprints are needed only for interactive approvals. Background model
// summaries and counters must not rescan the user's files on every refresh.
fn review_token_for(db: &Db, project_id: &str, worktree: &str) -> DbResult<Option<String>> {
    if project_id == "default" {
        return Ok(None);
    }
    let root = db.with(|c| {
        Ok(c.query_row(
            "SELECT path FROM projects WHERE id = ?1 AND archived = 0",
            [project_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
    })?;
    let Some(root) = root else {
        return Ok(Some("unavailable".into()));
    };
    if root.is_empty() {
        return Ok(None);
    }
    let token = resolve_worktree_path(Path::new(&root), Some(worktree))
        .ok()
        .and_then(|dir| evidence::review_fingerprint(&dir));
    Ok(Some(token.unwrap_or_else(|| "unavailable".into())))
}

pub async fn reviewable_triage_items(
    db: &Db,
    project_id: Option<&str>,
) -> DbResult<Vec<TriageItem>> {
    let mut items = list_triage_items(db, project_id)?;
    let db = db.clone();
    tokio::task::spawn_blocking(move || {
        let mut tokens = HashMap::new();
        for item in &mut items {
            if item.status != "pending"
                || !matches!(item.bucket.as_str(), "Needs OK" | "Ready to Ship")
            {
                continue;
            }
            let id = (&item.project_id, &item.worktree);
            if let std::collections::hash_map::Entry::Vacant(entry) = tokens.entry(id) {
                entry.insert(review_token_for(&db, &item.project_id, &item.worktree)?);
            }
            item.review_token = tokens[&id].clone();
        }
        Ok(items)
    })
    .await
    .map_err(|e| DbError::Other(e.to_string()))?
}

fn check_review_token(db: &Db, item_id: &str, target: PendingTarget<'_>) -> OrchResult<()> {
    let changed = || {
        OrchError::Conflict(
            "This review changed or is no longer pending. Refresh Work and inspect the current changes.".into(),
        )
    };
    let copy = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT worktree_path FROM triage_items WHERE id=?1 AND project_id=?2 AND thread_id=?3
                 AND decision IN ('', 'pending')",
                params![item_id, target.project_id, target.thread_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?)
        })?
        .ok_or_else(changed)?;
    let current = review_token_for(db, target.project_id, &copy)?;
    if current.as_deref() == Some("unavailable") {
        return Err(OrchError::Conflict(
            "VectoCode cannot verify this working copy. Resolve missing, hidden, large or unsupported changes before approving.".into(),
        ));
    }
    if current.as_deref() != target.review_token {
        return Err(changed());
    }
    Ok(())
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
        review_token: None,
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
        review_token: None,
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
    apply_triage_action_inner(db, item_id, action, note, None)
}

/// Require the named, still-pending item to belong to the open conversation
/// and its current checkout at write time. No implicit or global selection.
pub fn apply_pending_triage_action(
    db: &Db,
    item_id: &str,
    action: &str,
    note: &str,
    project_id: &str,
    thread_id: &str,
    review_token: Option<&str>,
) -> OrchResult<TriageItem> {
    let target = PendingTarget {
        project_id,
        thread_id,
        desktop_worktree: None,
        review_token,
    };
    apply_triage_action_inner(db, item_id, action, note, Some(target))
}

/// Desktop cards also represent worker results from separate worktrees.
/// Verify the checkout shown on the card rather than the coordinator checkout.
pub fn apply_pending_desktop_triage_action(
    db: &Db,
    item_id: &str,
    action: &str,
    note: &str,
    (project_id, thread_id, item_worktree): (&str, &str, &str),
    review_token: Option<&str>,
) -> OrchResult<TriageItem> {
    let target = PendingTarget {
        review_token,
        project_id,
        thread_id,
        desktop_worktree: Some(if item_worktree.is_empty() {
            "main"
        } else {
            item_worktree
        }),
    };
    apply_triage_action_inner(db, item_id, action, note, Some(target))
}

#[derive(Clone, Copy)]
struct PendingTarget<'a> {
    review_token: Option<&'a str>,
    project_id: &'a str,
    thread_id: &'a str,
    desktop_worktree: Option<&'a str>,
}

fn apply_triage_action_inner(
    db: &Db,
    item_id: &str,
    action: &str,
    note: &str,
    pending_target: Option<PendingTarget<'_>>,
) -> OrchResult<TriageItem> {
    if let Some(target) = pending_target
        && (item_id.trim().is_empty()
            || target.project_id.trim().is_empty()
            || (action != "dismiss" && target.thread_id.trim().is_empty()))
    {
        return Err(OrchError::Invalid(
            "Select a pending request in this chat.".into(),
        ));
    }
    if action == "approve"
        && let Some(target) = pending_target
    {
        check_review_token(db, item_id, target)?;
    }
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
        "dismiss" => ("Dismissed", "dismissed"),
        other => {
            return Err(OrchError::Invalid(format!(
                "Invalid triage action '{other}'. Use approve, request_changes, reject, or dismiss."
            )));
        }
    };
    let now = now_ms();
    let updated = db.with(|c| {
        let changed = if action == "dismiss" {
            c.execute(
                "UPDATE triage_items SET status = ?1, decision = ?2, decision_note = ?3, updated_at = ?4
                 WHERE id = ?5 AND (?6 IS NULL OR (project_id = ?6 AND decision IN ('', 'pending')))",
                params![
                    new_bucket,
                    new_decision,
                    note,
                    now,
                    item_id,
                    pending_target.map(|t| t.project_id),
                ],
            )?
        } else {
            c.execute(
                "UPDATE triage_items SET status = ?1, decision = ?2, decision_note = ?3, updated_at = ?4
                 WHERE id = ?5 AND (?6 IS NULL OR (
                   project_id = ?6 AND thread_id = ?7 AND decision IN ('', 'pending')
                   AND (status = 'Needs OK' OR (?8 IS NOT NULL AND status = 'Ready to Ship'))
                   AND EXISTS (SELECT 1 FROM threads t WHERE t.id = ?7 AND t.project_id = ?6 AND t.archived = 0
                     AND COALESCE(?8, NULLIF(t.worktree_path, ''), 'main') = COALESCE(NULLIF(triage_items.worktree_path, ''), 'main'))
                   AND (?6 = 'default' OR EXISTS (SELECT 1 FROM projects p WHERE p.id = ?6 AND p.archived = 0))
                 ))",
                params![
                    new_bucket,
                    new_decision,
                    note,
                    now,
                    item_id,
                    pending_target.map(|t| t.project_id),
                    pending_target.map(|t| t.thread_id),
                    pending_target.and_then(|t| t.desktop_worktree),
                ],
            )?
        };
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
