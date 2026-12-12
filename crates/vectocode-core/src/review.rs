use crate::db::{Db, normalize_project_id, now_ms};
use crate::git::{is_forbidden_secret_path, is_safe_relative_path};
use crate::vault::SecretMasker;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::IpAddr;
use std::path::Path;
use thiserror::Error;
use url::Url;

pub mod board;
pub mod media;
pub use media::{MediaExtractOptions, MediaExtractResult, MediaKeyframe, extract_local_media};
pub mod pages;

pub const RAW_ARTIFACT_CSP: &str = "default-src 'none'; img-src data: blob:; media-src data: blob:; style-src 'unsafe-inline'; script-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; sandbox allow-scripts";

#[derive(Debug, Error)]
pub enum ReviewError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Conflict(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Forbidden(String),
    #[error("{0}")]
    UrlNotAllowlisted(String),
    #[error("db error: {0}")]
    Db(#[from] crate::db::DbError),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type ReviewResult<T> = Result<T, ReviewError>;

fn ts_to_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewComment {
    pub id: String,
    pub project_id: String,
    pub thread_id: String,
    pub worktree: Option<String>,
    pub target_kind: String,
    pub artifact_id: Option<String>,
    pub file_path: Option<String>,
    pub hunk_id: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub quote_text: Option<String>,
    pub x_pct: Option<f64>,
    pub y_pct: Option<f64>,
    pub viewport: Option<String>,
    pub pin_number: Option<i64>,
    pub anchor: Option<board::Anchor>,
    pub reply_to: Option<String>,
    pub version: i64,
    pub body: String,
    pub voice_transcript: Option<String>,
    pub status: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default)]
pub struct ReviewCommentFilter {
    pub project_id: Option<String>,
    pub thread_id: Option<String>,
    pub artifact_id: Option<String>,
    pub status: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateReviewCommentInput {
    #[serde(default)]
    pub project_id: Option<String>,
    #[serde(default)]
    pub thread_id: Option<String>,
    pub worktree: Option<String>,
    pub target_kind: String,
    pub artifact_id: Option<String>,
    pub file_path: Option<String>,
    pub hunk_id: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub quote_text: Option<String>,
    pub x_pct: Option<f64>,
    pub y_pct: Option<f64>,
    pub viewport: Option<String>,
    pub pin_number: Option<i64>,
    pub anchor: Option<board::Anchor>,
    pub reply_to: Option<String>,
    pub version: Option<i64>,
    pub body: String,
    pub voice_transcript: Option<String>,
    pub status: Option<String>,
    pub request_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchReviewCommentInput {
    pub body: Option<String>,
    pub voice_transcript: Option<String>,
    pub status: Option<String>,
    pub x_pct: Option<f64>,
    pub y_pct: Option<f64>,
    pub viewport: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendBatchResult {
    pub ok: bool,
    pub sent_count: usize,
    #[serde(skip_serializing)]
    pub project_id: String,
    pub message: Value,
    pub comments: Vec<ReviewComment>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDecision {
    pub version: i64,
    pub id: String,
    pub artifact_id: String,
    pub project_id: String,
    pub thread_id: String,
    pub decision: String,
    pub note: String,
    pub decided_by: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewUrlValidation {
    pub allowed: bool,
    pub reason: String,
    pub normalized_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInspectResult {
    pub path: String,
    pub name: String,
    pub size_bytes: u64,
    pub mime: String,
    pub kind: String,
    pub local_only_cap: bool,
    pub stream_url: String,
    pub provider_routing_note: String,
}

fn validate_target_kind(kind: &str) -> ReviewResult<&'static str> {
    match kind {
        "thread_quote" => Ok("thread_quote"),
        "file_selection" => Ok("file_selection"),
        "diff_hunk" => Ok("diff_hunk"),
        "artifact_pin" => Ok("artifact_pin"),
        "artifact_note" => Ok("artifact_note"),
        other => Err(ReviewError::Invalid(format!(
            "Invalid targetKind '{other}'. Expected thread_quote, file_selection, diff_hunk, artifact_note or artifact_pin."
        ))),
    }
}

fn validate_comment_status(status: &str) -> ReviewResult<&'static str> {
    match status {
        "draft" => Ok("draft"),
        "sent" => Ok("sent"),
        "resolved" => Ok("resolved"),
        other => Err(ReviewError::Invalid(format!(
            "Invalid comment status '{other}'. Expected draft, sent, or resolved."
        ))),
    }
}

fn validate_viewport(vp: &str) -> ReviewResult<&'static str> {
    match vp {
        "desktop" => Ok("desktop"),
        "phone" => Ok("phone"),
        other => Err(ReviewError::Invalid(format!(
            "Invalid viewport '{other}'. Expected desktop or phone."
        ))),
    }
}

fn validate_pct(name: &str, val: f64) -> ReviewResult<f64> {
    if !val.is_finite() || !(0.0..=100.0).contains(&val) {
        return Err(ReviewError::Invalid(format!(
            "{name} must be between 0 and 100."
        )));
    }
    Ok((val * 100.0).round() / 100.0)
}

fn map_comment_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReviewComment> {
    Ok(ReviewComment {
        id: r.get(0)?,
        project_id: r.get(1)?,
        thread_id: r.get(2)?,
        target_kind: r.get(3)?,
        artifact_id: r.get(4)?,
        file_path: r.get(5)?,
        hunk_id: r.get(6)?,
        line_start: r.get(7)?,
        line_end: r.get(8)?,
        quote_text: r.get(9)?,
        x_pct: r.get(10)?,
        y_pct: r.get(11)?,
        viewport: r.get(12)?,
        pin_number: r.get(13)?,
        version: r.get(14)?,
        body: r.get(15)?,
        voice_transcript: None,
        status: r.get(17)?,
        created_at: ts_to_iso(r.get(18)?),
        updated_at: ts_to_iso(r.get(19)?),
        worktree: r.get(20)?,
        anchor: r
            .get::<_, Option<String>>(21)?
            .and_then(|a| serde_json::from_str(&a).ok()),
        reply_to: r.get(22)?,
    })
}

pub fn list_review_comments(
    db: &Db,
    filter: &ReviewCommentFilter,
) -> ReviewResult<Vec<ReviewComment>> {
    let items = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project_id, thread_id, target_kind, artifact_id, file_path, hunk_id,
                    line_start, line_end, quote_text, x_pct, y_pct, viewport, pin_number,
                    version, body, voice_transcript, status, created_at, updated_at, worktree, anchor_json, reply_to
             FROM review_comments
             ORDER BY COALESCE(pin_number, 999999) ASC, created_at ASC",
        )?;
        let mut rows = stmt
            .query_map([], map_comment_row)?
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(ref pid) = filter.project_id
            && !pid.trim().is_empty()
        {
            rows.retain(|r| r.project_id == pid.trim());
        }
        if let Some(ref tid) = filter.thread_id
            && !tid.trim().is_empty()
        {
            rows.retain(|r| r.thread_id == tid.trim());
        }
        if let Some(ref aid) = filter.artifact_id
            && !aid.trim().is_empty()
        {
            rows.retain(|r| r.artifact_id.as_deref() == Some(aid.trim()));
        }
        if let Some(ref st) = filter.status
            && !st.trim().is_empty()
        {
            rows.retain(|r| r.status == st.trim());
        }
        Ok(rows)
    })?;
    Ok(items)
}

impl From<rusqlite::Error> for ReviewError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Db(err.into())
    }
}

// Keep the owner/version checks and every related write under a single SQLite
// writer lock, even when two desktop processes have the same database open.
fn review_transaction<T>(
    db: &Db,
    apply: impl FnOnce(&rusqlite::Connection) -> ReviewResult<T>,
) -> ReviewResult<T> {
    db.with(|conn| {
        let tx =
            rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
        let result = apply(&tx);
        if result.is_ok() {
            tx.commit()?;
        }
        Ok(result)
    })?
}

fn thread_scope(conn: &rusqlite::Connection, id: &str) -> ReviewResult<(String, String)> {
    let (project, copy) = conn
        .query_row(
            "SELECT project_id, worktree_path FROM threads
             WHERE id = ?1 AND archived = 0
               AND NOT EXISTS (SELECT 1 FROM projects p WHERE p.id = threads.project_id AND p.archived = 1)",
            [id],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
        .ok_or_else(|| ReviewError::Invalid("Open the original conversation first.".into()))?;
    let name = if copy.trim().is_empty() {
        "main"
    } else {
        copy.trim()
    };
    Ok((normalize_project_id(Some(&project)), name.to_owned()))
}

fn wrong_owner() -> ReviewError {
    ReviewError::Conflict(
        "Review target changed. Reopen the original project, conversation and working copy.".into(),
    )
}

fn stale_version() -> ReviewError {
    ReviewError::Conflict(
        "This version is no longer current. Reopen the preview and review the latest version."
            .into(),
    )
}

// An artifact with an owner cannot be detached and then sent to a different
// conversation. Unassigned notes remain eligible only in their project/copy.
fn comment_scope(
    conn: &rusqlite::Connection,
    project: &str,
    thread: &str,
    copy: Option<&str>,
    artifact: Option<&str>,
    version: i64,
) -> ReviewResult<(String, String)> {
    let mut owner = thread.to_owned();
    if let Some(aid) = artifact {
        let (pid, tid, current) = conn
            .query_row(
                "SELECT project_id, thread_id, version FROM artifacts WHERE id = ?1",
                [aid],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(stale_version)?;
        if current != version {
            return Err(stale_version());
        }
        if normalize_project_id(Some(&pid)) != project
            || (!tid.is_empty() && !owner.is_empty() && owner != tid)
        {
            return Err(wrong_owner());
        }
        if owner.is_empty() {
            owner = tid;
        }
    }
    let requested = copy.map(str::trim).filter(|s| !s.is_empty());
    let worktree = if owner.is_empty() {
        requested.unwrap_or("main").to_string()
    } else {
        let (pid, wt) = thread_scope(conn, &owner)?;
        if pid != project || requested.is_some_and(|value| value != wt) {
            return Err(wrong_owner());
        }
        wt
    };
    if let Some(aid) = artifact {
        let recorded: Option<String> = conn
            .query_row(
                "SELECT worktree FROM review_versions WHERE artifact_id=?1 AND version=?2",
                params![aid, version],
                |r| r.get(0),
            )
            .optional()?;
        if recorded.is_some_and(|s| s != worktree) {
            return Err(wrong_owner());
        }
    }
    Ok((owner, worktree))
}

pub fn create_review_comment(
    db: &Db,
    input: CreateReviewCommentInput,
    masker: &SecretMasker,
) -> ReviewResult<ReviewComment> {
    let target_kind = validate_target_kind(input.target_kind.trim())?;
    let status = validate_comment_status(input.status.as_deref().unwrap_or("draft").trim())?;
    let body_trimmed = input.body.trim();
    if body_trimmed.is_empty() {
        return Err(ReviewError::Invalid(
            "Review comment body cannot be empty.".into(),
        ));
    }

    let masked_body = masker.mask(body_trimmed);
    let masked_quote = input
        .quote_text
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| masker.mask(s));
    // Dictation is input, never an extra hidden note. Only the edited body survives.
    if status != "draft" {
        return Err(ReviewError::Invalid(
            "Save the draft before sending it.".into(),
        ));
    }
    if body_trimmed.chars().count() > 16000 {
        return Err(ReviewError::Invalid(
            "Split this note into shorter comments.".into(),
        ));
    }
    let request = input.request_id.as_deref().map(str::trim);
    if request.is_some_and(|v| {
        v.len() < 8
            || v.len() > 80
            || !v
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    }) {
        return Err(ReviewError::Invalid(
            "Invalid draft request identifier.".into(),
        ));
    }
    let anchor = input.anchor.as_ref().map(|a| json!(a).to_string());
    let reply_to = input
        .reply_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let x_pct = match input.x_pct {
        Some(v) => Some(validate_pct("xPct", v)?),
        None if target_kind == "artifact_pin" => {
            return Err(ReviewError::Invalid(
                "xPct (0..100) is required for artifact_pin comments.".into(),
            ));
        }
        None => None,
    };
    let y_pct = match input.y_pct {
        Some(v) => Some(validate_pct("yPct", v)?),
        None if target_kind == "artifact_pin" => {
            return Err(ReviewError::Invalid(
                "yPct (0..100) is required for artifact_pin comments.".into(),
            ));
        }
        None => None,
    };
    let viewport = match input
        .viewport
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(vp) => Some(validate_viewport(vp)?.to_string()),
        None if target_kind == "artifact_pin" => Some("desktop".to_string()),
        None => None,
    };

    let artifact_id = input
        .artifact_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if (target_kind == "artifact_pin" || target_kind == "artifact_note" || input.anchor.is_some())
        && artifact_id.is_none()
    {
        return Err(ReviewError::Invalid(
            "artifactId is required for artifact_pin comments.".into(),
        ));
    }

    let version = input.version.unwrap_or(1);
    if version < 1 {
        return Err(ReviewError::Invalid("Version must be positive.".into()));
    }
    let id = format!("rc_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let pid = normalize_project_id(input.project_id.as_deref());
    review_transaction(db, |c| {
        let (tid, worktree) = comment_scope(
            c,
            &pid,
            input.thread_id.as_deref().unwrap_or("").trim(),
            input.worktree.as_deref(),
            artifact_id.as_deref(),
            version,
        )?;
        if let (Some(a), Some(artifact)) = (&input.anchor, &artifact_id) {
            a.validate(c, artifact, version)?;
        }
        if let Some(parent) = reply_to {
            let original = read_comment(c, parent)?.ok_or_else(|| {
                ReviewError::Conflict("The original note is no longer available.".into())
            })?;
            if original.thread_id != tid
                || original.project_id != pid
                || original.worktree.as_deref() != Some(&worktree)
                || original.version != version
                || original.artifact_id != artifact_id
                || artifact_id.is_none()
            {
                return Err(wrong_owner());
            }
        }
        if let Some(key) = request {
            let existing: Option<String> = c
                .query_row(
                    "SELECT id FROM review_comments WHERE request_id=?1",
                    [key],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(old) = existing {
                let saved = read_comment(c, &old)?.ok_or_else(wrong_owner)?;
                if saved.status == "draft"
                    && saved.body == masked_body
                    && saved.artifact_id == artifact_id
                    && saved.version == version
                    && saved.project_id == pid
                    && saved.thread_id == tid
                    && saved.worktree.as_deref() == Some(&worktree)
                    && saved.reply_to.as_deref() == reply_to
                    && saved.anchor == input.anchor
                    && saved.quote_text == masked_quote
                    && saved.target_kind == target_kind
                    && saved.viewport == viewport
                    && saved.x_pct == x_pct
                    && saved.y_pct == y_pct
                    && saved.file_path == input.file_path
                    && saved.hunk_id == input.hunk_id
                    && saved.line_start == input.line_start
                    && saved.line_end == input.line_end
                {
                    return Ok(saved);
                }
                return Err(ReviewError::Conflict(
                    "This save already completed. Reload the review before editing it.".into(),
                ));
            }
        }
        let pin_number = match (target_kind, input.pin_number) {
            ("artifact_pin", None) => Some(c.query_row(
                "SELECT COALESCE(MAX(pin_number), 0) + 1 FROM review_comments WHERE artifact_id = ?1",
                [&artifact_id],
                |r| r.get::<_, i64>(0),
            )?),
            ("artifact_pin", Some(number)) => Some(number.max(1)),
            _ => input.pin_number,
        };
        let now = now_ms();
        c.execute(
            "INSERT INTO review_comments (
                id, project_id, thread_id, target_kind, artifact_id, file_path, hunk_id,
                line_start, line_end, quote_text, x_pct, y_pct, viewport, pin_number,
                version, body, voice_transcript, status, created_at, updated_at, worktree, anchor_json, reply_to,request_id
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?19, ?20,?21,?22,?23
             )",
            params![
                id,
                pid,
                tid,
                target_kind,
                artifact_id,
                input.file_path,
                input.hunk_id,
                input.line_start,
                input.line_end,
                masked_quote,
                x_pct,
                y_pct,
                viewport,
                pin_number,
                version,
                masked_body,
                Option::<String>::None,
                status,
                now,
                worktree, anchor, reply_to, request
            ],
        )?;
        read_comment(c, &id)?.ok_or_else(|| ReviewError::NotFound("Comment not found.".into()))
    })
}

fn read_comment(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<ReviewComment>> {
    conn.query_row(
        "SELECT id, project_id, thread_id, target_kind, artifact_id, file_path, hunk_id,
                line_start, line_end, quote_text, x_pct, y_pct, viewport, pin_number,
                version, body, voice_transcript, status, created_at, updated_at, worktree, anchor_json, reply_to
         FROM review_comments WHERE id = ?1",
        params![id],
        map_comment_row,
    )
    .optional()
}

pub fn get_review_comment(db: &Db, id: &str) -> ReviewResult<Option<ReviewComment>> {
    Ok(db.with(|c| Ok(read_comment(c, id)?))?)
}

pub fn patch_review_comment(
    db: &Db,
    id: &str,
    patch: PatchReviewCommentInput,
    masker: &SecretMasker,
) -> ReviewResult<ReviewComment> {
    review_transaction(db, |c| {
        let Some(mut cur) = read_comment(c, id)? else {
            return Err(ReviewError::NotFound(format!(
                "Review comment '{id}' not found."
            )));
        };
        if cur.status != "draft"
            && (!matches!(
                (cur.status.as_str(), patch.status.as_deref()),
                ("sent", Some("resolved")) | ("resolved", Some("sent"))
            ) || patch.body.is_some()
                || patch.voice_transcript.is_some()
                || patch.x_pct.is_some()
                || patch.y_pct.is_some()
                || patch.viewport.is_some())
        {
            return Err(ReviewError::Conflict(
                "This comment is already sent or resolved.".into(),
            ));
        }
        comment_scope(
            c,
            &cur.project_id,
            &cur.thread_id,
            cur.worktree.as_deref(),
            cur.artifact_id.as_deref(),
            cur.version,
        )?;
        if let Some(ref b) = patch.body {
            let trimmed = b.trim();
            if trimmed.is_empty() {
                return Err(ReviewError::Invalid(
                    "Review comment body cannot be empty.".into(),
                ));
            }
            cur.body = masker.mask(trimmed);
        }
        cur.voice_transcript = None;
        if let Some(ref st) = patch.status {
            if cur.status == "draft" && st != "draft" {
                return Err(ReviewError::Invalid("Use Send to deliver a draft.".into()));
            }
            cur.status = validate_comment_status(st.trim())?.to_string();
        }
        if let Some(x) = patch.x_pct {
            cur.x_pct = Some(validate_pct("xPct", x)?);
        }
        if let Some(y) = patch.y_pct {
            cur.y_pct = Some(validate_pct("yPct", y)?);
        }
        if let Some(ref vp) = patch.viewport {
            cur.viewport = Some(validate_viewport(vp.trim())?.to_string());
        }
        let now = now_ms();
        c.execute(
            "UPDATE review_comments
             SET body = ?1, voice_transcript = ?2, status = ?3, x_pct = ?4, y_pct = ?5, viewport = ?6, updated_at = ?7
             WHERE id = ?8",
            params![
                cur.body,
                cur.voice_transcript,
                cur.status,
                cur.x_pct,
                cur.y_pct,
                cur.viewport,
                now,
                id
            ],
        )?;
        cur.updated_at = ts_to_iso(now);
        Ok(cur)
    })
}

pub fn delete_review_comment(db: &Db, id: &str) -> ReviewResult<bool> {
    review_transaction(db, |c| {
        let n = c.execute(
            "DELETE FROM review_comments WHERE id=?1 AND status='draft' AND NOT EXISTS
          (SELECT 1 FROM review_comments WHERE reply_to=?1)",
            [id],
        )?;
        if n == 0 {
            return Err(ReviewError::Conflict(
                "Only a draft without replies can be deleted. Reload the notes.".into(),
            ));
        }
        Ok(true)
    })
}

pub fn send_review_batch(
    db: &Db,
    thread_id: &str,
    comment_ids: &[String],
    intro: Option<&str>,
    masker: &SecretMasker,
) -> ReviewResult<SendBatchResult> {
    let tid = thread_id.trim();
    if tid.is_empty() {
        return Err(ReviewError::Invalid("threadId is required.".into()));
    }
    if comment_ids.is_empty() {
        return Err(ReviewError::Invalid(
            "commentIds must include at least one review comment.".into(),
        ));
    }

    let mut unique = std::collections::HashSet::new();
    for id in comment_ids {
        if id.trim().is_empty() || !unique.insert(id.trim()) {
            return Err(ReviewError::Invalid(
                "Each review note must appear exactly once.".into(),
            ));
        }
    }

    review_transaction(db, |conn| {
        let (project_id, worktree) = thread_scope(conn, tid)?;
        let mut comments = Vec::with_capacity(comment_ids.len());
        for cid in comment_ids {
            let comment = read_comment(conn, cid.trim())?.ok_or_else(|| {
                ReviewError::Conflict(
                    "A selected review note is missing. Reload your drafts.".into(),
                )
            })?;
            if comment.status != "draft" {
                return Err(ReviewError::Conflict(
                    "One of these notes was already sent or resolved. Reload your drafts.".into(),
                ));
            }
            if normalize_project_id(Some(&comment.project_id)) != project_id
                || (!comment.thread_id.is_empty() && comment.thread_id != tid)
                || comment.worktree.as_deref().is_some_and(|wt| wt != worktree)
            {
                return Err(wrong_owner());
            }
            if comment.worktree.is_none()
                && comment.artifact_id.is_none()
                && matches!(comment.target_kind.as_str(), "file_selection" | "diff_hunk")
            {
                return Err(ReviewError::Conflict("An older note has no recorded working copy. Reattach it to the intended file before sending.".into()));
            }
            if comment.artifact_id.is_some() {
                comment_scope(
                    conn,
                    &project_id,
                    tid,
                    Some(&worktree),
                    comment.artifact_id.as_deref(),
                    comment.version,
                )?;
            }
            comments.push(comment);
        }

        let now = now_ms();
        let now_iso = ts_to_iso(now);
        let mut lines = Vec::new();
        let header = intro
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| masker.mask(s))
            .unwrap_or_else(|| "Review feedback:".to_string());
        lines.push(header);

        for c in &mut comments {
            c.status = "sent".to_string();
            c.updated_at = now_iso.clone();
            c.thread_id = tid.to_owned();
            c.worktree = Some(worktree.clone());
            let changed = conn.execute(
                "UPDATE review_comments SET status = 'sent', thread_id = ?1, worktree = ?2, updated_at = ?3
                 WHERE id = ?4 AND status = 'draft'",
                params![tid, worktree, now, c.id],
            )?;
            if changed != 1 {
                return Err(ReviewError::Conflict(
                    "Review notes changed. Reload your drafts.".into(),
                ));
            }
            let bullet = format_comment_bullet(c);
            if let Some(aid) = &c.artifact_id {
                let (title, kind): (String, String) =
                    conn.query_row("SELECT title,kind FROM artifacts WHERE id=?1", [aid], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?;
                let scope = c
                    .anchor
                    .as_ref()
                    .map(|a| a.label(&kind))
                    .filter(|v| !v.is_empty())
                    .map(|s| format!(" · {s}"))
                    .unwrap_or_default();
                let reply = c
                    .reply_to
                    .as_deref()
                    .map(|id| format!(" · reply to {id}"))
                    .unwrap_or_default();
                lines.push(format!(
                    "- {title} ({aid}) · v{} · {}{scope}{reply}: {}",
                    c.version,
                    c.id,
                    bullet.trim_start_matches("- ")
                ));
            } else {
                lines.push(bullet)
            }
        }

        let formatted = masker.mask(&lines.join("\n"));
        let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let sent_ids: Vec<String> = comments.iter().map(|c| c.id.clone()).collect();
        let meta = json!({ "commentIds": sent_ids, "worktree": worktree });
        let tokens = (formatted.len() / 4).max(16) as i64;

        conn.execute(
            "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
             VALUES (?1, ?2, 'user', 'user', ?3, 'review_feedback', ?4, ?5, ?6)",
            params![msg_id, tid, formatted, meta.to_string(), tokens, now],
        )?;
        conn.execute(
            "UPDATE threads SET tokens_used = tokens_used + ?1, updated_at = ?2, last_prompt_at = ?2 WHERE id = ?3",
            params![tokens, now, tid],
        )?;

        let message = json!({
            "id": msg_id,
            "threadId": tid,
            "role": "user",
            "kind": "review_feedback",
            "content": formatted,
            "meta": meta,
            "createdAt": now_iso
        });

        Ok(SendBatchResult {
            ok: true,
            sent_count: comments.len(),
            project_id,
            message,
            comments,
        })
    })
}

fn format_comment_bullet(c: &ReviewComment) -> String {
    let line_span = match (c.line_start, c.line_end) {
        (Some(s), Some(e)) if e > s => format!(" L{s}-{e}"),
        (Some(s), _) => format!(" L{s}"),
        _ => String::new(),
    };
    match c.target_kind.as_str() {
        "artifact_pin" => {
            let pin = c.pin_number.unwrap_or(1);
            let vp = c.viewport.as_deref().unwrap_or("desktop");
            let x = c.x_pct.unwrap_or(0.0);
            let y = c.y_pct.unwrap_or(0.0);
            format!("- Pin #{pin} ({vp}, {x:.1}%, {y:.1}%): {}", c.body)
        }
        "artifact_note" => match c.quote_text.as_deref() {
            Some(q) => format!("- “{q}” — {}", c.body),
            None => format!("- {}", c.body),
        },
        "thread_quote" => {
            let quote = c.quote_text.as_deref().unwrap_or("");
            if quote.is_empty() {
                format!("- Quote note: {}", c.body)
            } else {
                format!("- Quote \"{quote}\": {}", c.body)
            }
        }
        "diff_hunk" => {
            let fp = c.file_path.as_deref().unwrap_or("diff");
            let hunk = c
                .hunk_id
                .as_deref()
                .map(|h| format!(" [{h}]"))
                .unwrap_or_default();
            format!("- Diff `{fp}`{hunk}{line_span}: {}", c.body)
        }
        "file_selection" => {
            let fp = c.file_path.as_deref().unwrap_or("file");
            let q = c
                .quote_text
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| format!(" \"{s}\""))
                .unwrap_or_default();
            format!("- File `{fp}`{line_span}{q}: {}", c.body)
        }
        _ => format!("- {}", c.body),
    }
}

pub struct DecisionTarget<'a> {
    pub thread_id: Option<&'a str>,
    pub expected_version: i64,
    pub expected_status: Option<&'a str>,
}

pub fn record_artifact_decision(
    db: &Db,
    artifact_id: &str,
    decision: &str,
    note: &str,
    target: DecisionTarget<'_>,
    masker: &SecretMasker,
) -> ReviewResult<(Value, ReviewDecision)> {
    let decision = match decision.trim() {
        "approved" => "approved",
        "reopen" => "pending",
        "changes_requested" => "changes_requested",
        "rejected" => "rejected",
        other => {
            return Err(ReviewError::Invalid(format!(
                "Invalid decision '{other}'. Expected approved, changes_requested, rejected or reopen."
            )));
        }
    };
    let clean_note = masker.mask(note.trim());
    if decision == "changes_requested" && clean_note.is_empty() {
        return Err(ReviewError::Invalid(
            "A note is required when requesting changes on an artifact.".into(),
        ));
    }

    if target.expected_version < 1 {
        return Err(ReviewError::Invalid(
            "Provide the version you reviewed in expectedVersion.".into(),
        ));
    }
    review_transaction(db, |c| {
        let current = c.query_row(
            "SELECT id, project_id, thread_id, title, kind, path, content, version, created_at, status
             FROM artifacts WHERE id = ?1",
            [artifact_id],
            |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?,
                r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?,
                r.get::<_, String>(6)?, r.get::<_, i64>(7)?, r.get::<_, i64>(8)?, r.get::<_, String>(9)?
            )),
        ).optional()?;
        let Some((
            id,
            project_id,
            art_thread_id,
            title,
            kind,
            path,
            content,
            version,
            art_created_at,
            status,
        )) = current
        else {
            return Err(ReviewError::NotFound("Artifact not found.".into()));
        };
        if target.expected_version != version {
            return Err(stale_version());
        }
        if target
            .expected_status
            .is_some_and(|expected| expected != status)
        {
            return Err(ReviewError::Conflict(
                "Another decision was recorded. Reopen this review before deciding.".into(),
            ));
        }
        let target_thread = target
            .thread_id
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(&art_thread_id)
            .to_owned();
        if (!art_thread_id.is_empty() && target_thread != art_thread_id)
            || (!target_thread.is_empty()
                && thread_scope(c, &target_thread)?.0 != normalize_project_id(Some(&project_id)))
        {
            return Err(wrong_owner());
        }

        if decision == status {
            return Err(ReviewError::Conflict(
                "This decision is already recorded.".into(),
            ));
        }
        comment_scope(
            c,
            &normalize_project_id(Some(&project_id)),
            &target_thread,
            None,
            Some(id.as_str()),
            version,
        )?;
        let dec_id = format!("dec_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let now = now_ms();
        let now_iso = ts_to_iso(now);

        c.execute(
            "UPDATE artifacts SET status = ?1, updated_at = ?2 WHERE id = ?3 AND version = ?4",
            params![decision, now, id, version],
        )?;
        c.execute(
            "INSERT INTO review_decisions (id, artifact_id, project_id, thread_id, decision, note, decided_by, created_at, version)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'user', ?7, ?8)",
            params![dec_id, id, project_id, target_thread, decision, clean_note, now, version],
        )?;

        if !target_thread.is_empty() {
            let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
            let label = match decision {
                "approved" => "Approved",
                "pending" => "Reopened",
                "changes_requested" => "Changes requested",
                _ => "Rejected",
            };
            let msg_text = if clean_note.is_empty() {
                format!("Review decision on \"{title}\": {label}.")
            } else {
                format!("Review decision on \"{title}\": {label} — {clean_note}")
            };
            let meta = json!({
                "artifactId": id,
                "decisionId": dec_id,
                "version": version,
                "decision": decision,
                "note": clean_note
            });
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                 VALUES (?1, ?2, 'system', 'system', ?3, 'review_checkpoint', ?4, 16, ?5)",
                params![msg_id, target_thread, msg_text, meta.to_string(), now],
            )?;
            c.execute(
                "UPDATE threads SET updated_at = ?1 WHERE id = ?2",
                params![now, target_thread],
            )?;
        }

        let artifact_json = json!({
            "id": id,
            "projectId": project_id,
            "threadId": art_thread_id,
            "title": title,
            "kind": kind,
            "path": path,
            "content": content,
            "status": decision,
            "version": version,
            "createdAt": ts_to_iso(art_created_at)
        });
        let decision_obj = ReviewDecision {
            version,
            id: dec_id,
            artifact_id: artifact_id.to_string(),
            project_id,
            thread_id: target_thread,
            decision: decision.to_string(),
            note: clean_note,
            decided_by: "user".to_string(),
            created_at: now_iso,
        };

        Ok((artifact_json, decision_obj))
    })
}

/// Validates a live preview URL against `browser.allowlist` and localhost dev-server rules.
/// Explicitly blocks `file://`, `javascript:`, `data:`, and non-allowlisted external hosts.
pub fn validate_preview_url(raw_url: &str, effective_settings: &Value) -> PreviewUrlValidation {
    let trimmed = raw_url.trim();
    if trimmed.is_empty() {
        return PreviewUrlValidation {
            allowed: false,
            reason: "Please enter a preview URL.".into(),
            normalized_url: None,
        };
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("javascript:") || lower.starts_with("file:") || lower.starts_with("data:")
    {
        return PreviewUrlValidation {
            allowed: false,
            reason:
                "Blocked unsafe URL scheme. Only http:// and https:// preview URLs are permitted."
                    .into(),
            normalized_url: None,
        };
    }

    let parsed = match Url::parse(trimmed) {
        Ok(u) => u,
        Err(_) => {
            return PreviewUrlValidation {
                allowed: false,
                reason: "Invalid URL format. Include http:// or https://.".into(),
                normalized_url: None,
            };
        }
    };

    if !matches!(parsed.scheme(), "http" | "https") {
        return PreviewUrlValidation {
            allowed: false,
            reason: format!(
                "URL scheme '{}' is blocked. Only http:// and https:// are permitted.",
                parsed.scheme()
            ),
            normalized_url: None,
        };
    }

    let Some(host) = parsed.host_str() else {
        return PreviewUrlValidation {
            allowed: false,
            reason: "Preview URL is missing a hostname.".into(),
            normalized_url: None,
        };
    };

    let clean_host = host.trim_matches(['[', ']']);
    let is_localhost = clean_host.eq_ignore_ascii_case("localhost")
        || clean_host
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback());

    if is_localhost {
        return PreviewUrlValidation {
            allowed: true,
            reason: "Localhost preview URL permitted.".into(),
            normalized_url: Some(parsed.to_string()),
        };
    }

    let allowlist: Vec<String> = effective_settings["browser"]["allowlist"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    let host_allowed = allowlist.iter().any(|entry| {
        let e = entry.trim().to_ascii_lowercase();
        if e.is_empty() {
            return false;
        }
        e == "*"
            || clean_host.eq_ignore_ascii_case(&e)
            || clean_host.to_ascii_lowercase().ends_with(&format!(".{e}"))
    });

    if host_allowed {
        PreviewUrlValidation {
            allowed: true,
            reason: format!("Host '{clean_host}' is permitted by browser.allowlist."),
            normalized_url: Some(parsed.to_string()),
        }
    } else {
        PreviewUrlValidation {
            allowed: false,
            reason: format!(
                "Host '{clean_host}' is not in browser.allowlist. Add it under Settings -> Browser to preview it."
            ),
            normalized_url: None,
        }
    }
}

pub fn detect_media_mime_and_kind(rel_path: &str) -> (&'static str, &'static str) {
    let ext = Path::new(rel_path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "mp4" => ("video/mp4", "video"),
        "webm" => ("video/webm", "video"),
        "mov" => ("video/quicktime", "video"),
        "mkv" => ("video/x-matroska", "video"),
        "mp3" => ("audio/mpeg", "audio"),
        "wav" => ("audio/wav", "audio"),
        "m4a" => ("audio/mp4", "audio"),
        "ogg" => ("audio/ogg", "audio"),
        "flac" => ("audio/flac", "audio"),
        "png" => ("image/png", "image"),
        "jpg" | "jpeg" => ("image/jpeg", "image"),
        "gif" => ("image/gif", "image"),
        "webp" => ("image/webp", "image"),
        "svg" => ("image/svg+xml", "image"),
        "pdf" => ("application/pdf", "document"),
        "md" | "markdown" => ("text/markdown; charset=utf-8", "document"),
        "txt" | "log" | "csv" => ("text/plain; charset=utf-8", "document"),
        "html" | "htm" => ("text/html; charset=utf-8", "document"),
        "json" => ("application/json; charset=utf-8", "document"),
        _ => ("application/octet-stream", "other"),
    }
}

pub fn is_text_mime(mime: &str) -> bool {
    mime.starts_with("text/")
        || mime.starts_with("application/json")
        || mime.starts_with("image/svg+xml")
}

pub fn inspect_local_media(
    wt_dir: &Path,
    project_id: &str,
    worktree: &str,
    rel_path: &str,
) -> ReviewResult<MediaInspectResult> {
    let (rel, file) = media::open_media(wt_dir, rel_path)?;
    let full = Path::new(&rel);
    let meta = file.metadata()?;
    let size_bytes = meta.len();
    let name = full
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&rel)
        .to_string();
    let (mime, kind) = detect_media_mime_and_kind(&rel);
    let encoded_path = percent_encode_query(&rel);
    let encoded_wt = percent_encode_query(worktree);
    let encoded_pid = percent_encode_query(project_id);
    let stream_url = format!(
        "/api/media/stream?project_id={encoded_pid}&worktree={encoded_wt}&path={encoded_path}"
    );

    let provider_routing_note = match kind {
        "video" | "audio" => {
            "Review timed clips locally. Only selected excerpts and supported images can be shared with a model."
        }
        _ => "This preview reads the original file from your working copy.",
    };

    Ok(MediaInspectResult {
        path: rel,
        name,
        size_bytes,
        mime: mime.to_string(),
        kind: kind.to_string(),
        local_only_cap: false,
        stream_url,
        provider_routing_note: provider_routing_note.to_string(),
    })
}

fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub fn render_raw_artifact(kind: &str, content: &str, masker: &SecretMasker) -> (String, Vec<u8>) {
    match kind {
        "html" => (
            "text/html; charset=utf-8".to_string(),
            masker.mask(content).into_bytes(),
        ),
        "markdown" => (
            "text/markdown; charset=utf-8".to_string(),
            masker.mask(content).into_bytes(),
        ),
        "diagram" => (
            "text/plain; charset=utf-8".to_string(),
            masker.mask(content).into_bytes(),
        ),
        "image" => {
            let trimmed = content.trim();
            if trimmed.starts_with("<svg") || trimmed.starts_with("<?xml") {
                return (
                    "image/svg+xml; charset=utf-8".to_string(),
                    masker.mask(trimmed).into_bytes(),
                );
            }
            if let Some(rest) = trimmed.strip_prefix("data:")
                && let Some((meta, data)) = rest.split_once(',')
                && let Some(mime) = meta.strip_suffix(";base64")
                && let Ok(bytes) = B64.decode(data.trim())
            {
                return (mime.to_string(), bytes);
            }
            (
                "text/plain; charset=utf-8".to_string(),
                masker.mask(content).into_bytes(),
            )
        }
        _ => (
            "text/plain; charset=utf-8".to_string(),
            masker.mask(content).into_bytes(),
        ),
    }
}

/// Parses an HTTP `Range: bytes=start-end` header into inclusive `(start, end)` bounds.
pub fn parse_byte_range(header: &str, total_len: u64) -> Option<(u64, u64)> {
    if total_len == 0 {
        return None;
    }
    let spec = header.trim().strip_prefix("bytes=")?;
    let first = spec.split(',').next()?.trim();
    let (start_str, end_str) = first.split_once('-')?;
    if start_str.is_empty() {
        // Suffix range: bytes=-500
        let suffix: u64 = end_str.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let start = total_len.saturating_sub(suffix);
        return Some((start, total_len - 1));
    }
    let start: u64 = start_str.trim().parse().ok()?;
    if start >= total_len {
        return None;
    }
    let end = if end_str.trim().is_empty() {
        total_len - 1
    } else {
        let e: u64 = end_str.trim().parse().ok()?;
        if e < start {
            return None;
        }
        e.min(total_len - 1)
    };
    Some((start, end))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSession {
    pub id: String,
    pub project_id: String,
    pub url: String,
    pub task: String,
    pub viewport: String,
    pub isolated_profile_dir: String,
    pub downloads_path: String,
    pub save_history: bool,
    pub status: String,
    pub dry_run: bool,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateBrowserSessionInput {
    #[serde(default)]
    pub project_id: Option<String>,
    pub url: String,
    #[serde(default)]
    pub task: String,
    pub viewport: Option<String>,
}

pub fn launch_browser_session(
    db: &Db,
    input: CreateBrowserSessionInput,
    effective_settings: &Value,
    test_adapter_mode: bool,
) -> ReviewResult<BrowserSession> {
    let check = validate_preview_url(&input.url, effective_settings);
    if !check.allowed {
        return Err(ReviewError::UrlNotAllowlisted(check.reason));
    }
    let normalized_url = check
        .normalized_url
        .unwrap_or_else(|| input.url.trim().to_string());
    let viewport = match input
        .viewport
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(v) => validate_viewport(v)?.to_string(),
        None => "desktop".to_string(),
    };
    let downloads_path = effective_settings["browser"]["downloadsPath"]
        .as_str()
        .unwrap_or("")
        .to_string();
    let save_history = effective_settings["browser"]["saveHistory"]
        .as_bool()
        .unwrap_or(true);

    let id = format!("brw_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let profile_dir = db.data_dir.join("browser-profiles").join(&id);
    std::fs::create_dir_all(&profile_dir)?;

    let mut dry_run = test_adapter_mode;
    if !test_adapter_mode {
        let win_size = if viewport == "phone" {
            "--window-size=390,844"
        } else {
            "--window-size=1440,900"
        };
        let launched = spawn_isolated_browser(&profile_dir, &normalized_url, win_size);
        if !launched {
            dry_run = true;
        }
    }

    let now = now_ms();
    let pid = normalize_project_id(input.project_id.as_deref());
    let session = BrowserSession {
        id: id.clone(),
        project_id: pid.clone(),
        url: normalized_url.clone(),
        task: input.task.trim().to_string(),
        viewport: viewport.clone(),
        isolated_profile_dir: format!("browser-profiles/{id}"),
        downloads_path: downloads_path.clone(),
        save_history,
        status: "running".to_string(),
        dry_run,
        created_at: ts_to_iso(now),
    };

    if save_history {
        db.with(|c| {
            c.execute(
                "INSERT INTO browser_sessions (id, project_id, url, task, viewport, isolated_profile_dir, downloads_path, save_history, status, dry_run, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 1, 'running', ?8, ?9)",
                params![
                    session.id,
                    session.project_id,
                    session.url,
                    session.task,
                    session.viewport,
                    session.isolated_profile_dir,
                    session.downloads_path,
                    if session.dry_run { 1 } else { 0 },
                    now
                ],
            )?;
            Ok(())
        })?;
    }

    Ok(session)
}

pub fn list_persisted_browser_sessions(
    db: &Db,
    project_id: Option<&str>,
) -> ReviewResult<Vec<BrowserSession>> {
    let rows = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project_id, url, task, viewport, isolated_profile_dir, downloads_path, save_history, status, dry_run, created_at
             FROM browser_sessions ORDER BY created_at DESC LIMIT 50",
        )?;
        let mut items = stmt
            .query_map([], |r| {
                Ok(BrowserSession {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    url: r.get(2)?,
                    task: r.get(3)?,
                    viewport: r.get(4)?,
                    isolated_profile_dir: r.get(5)?,
                    downloads_path: r.get(6)?,
                    save_history: r.get::<_, i64>(7)? != 0,
                    status: r.get(8)?,
                    dry_run: r.get::<_, i64>(9)? != 0,
                    created_at: ts_to_iso(r.get(10)?),
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
            items.retain(|s| s.project_id == pid);
        }
        Ok(items)
    })?;
    Ok(rows)
}

fn spawn_isolated_browser(profile_dir: &Path, url: &str, win_size: &str) -> bool {
    let mut candidates: Vec<std::path::PathBuf> = Vec::new();
    if let Some(discovered) = crate::browser::discover_chromium_binary() {
        candidates.push(discovered);
    }
    let fallback: &[&str] = if cfg!(windows) {
        &[
            "msedge",
            "chrome",
            "chromium",
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ]
    } else if cfg!(target_os = "macos") {
        &[
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "chromium",
        ]
    } else {
        &[
            "chromium",
            "chromium-browser",
            "google-chrome",
            "microsoft-edge",
        ]
    };
    for c in fallback {
        let p = std::path::PathBuf::from(c);
        if !candidates.contains(&p) {
            candidates.push(p);
        }
    }

    let user_data_arg = format!("--user-data-dir={}", profile_dir.to_string_lossy());
    for bin in candidates {
        if let Ok(child) = std::process::Command::new(&bin)
            .args([
                &user_data_arg,
                "--no-first-run",
                "--no-default-browser-check",
                win_size,
                url,
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
        {
            let pid = child.id();
            if pid != 0 {
                let _ = std::fs::write(profile_dir.join("browser.pid"), pid.to_string());
            }
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Db;
    use crate::vault::SecretMasker;

    fn decision_target() -> DecisionTarget<'static> {
        DecisionTarget {
            thread_id: Some("thr_1"),
            expected_version: 1,
            expected_status: Some("pending"),
        }
    }

    #[test]
    fn review_delivery_checks_the_whole_destination_and_rolls_back_failures() {
        let dir = std::env::temp_dir();
        let db = Db::open_in_memory(&dir).unwrap();
        let masker = SecretMasker::new();
        let sql = |s: &str| db.with(|c| Ok(c.execute_batch(s)?)).unwrap();
        let count = |s: &str| {
            db.with(|c| Ok(c.query_row(s, [], |r| r.get::<_, i64>(0))?))
                .unwrap()
        };
        sql("INSERT INTO threads (id, project_id, worktree_path, title, created_at, updated_at)
                VALUES ('thr_1','p','safe','One',1,1), ('two','p','safe','Two',1,1),
                       ('other','q','safe','Other',1,1), ('free','default','','General',1,1);
             INSERT INTO artifacts (id, project_id, thread_id, title, kind, content, status, version, created_at, updated_at)
                VALUES ('a','p','thr_1','Page','html','content','pending',1,1,1),
                       ('b','p','','Document','markdown','text','pending',1,1,1);");
        let make = |value: Value| {
            create_review_comment(&db, serde_json::from_value(value).unwrap(), &masker)
        };
        let send =
            |thread: &str, ids: &[String]| send_review_batch(&db, thread, ids, None, &masker);
        let pin = json!({"projectId":"p","targetKind":"artifact_pin","artifactId":"a",
            "xPct":10,"yPct":20,"version":1,"body":"Move the heading"});
        let mut invalid = pin.clone();
        invalid["threadId"] = json!("two");
        assert!(matches!(make(invalid), Err(ReviewError::Conflict(_))));
        let note = make(pin.clone()).unwrap();
        assert_eq!(note.thread_id, "thr_1");
        assert_eq!(note.worktree.as_deref(), Some("safe"));
        let unclaimed = make(
            json!({"projectId":"p","worktree":"safe","targetKind":"file_selection",
            "filePath":"readme.md","body":"Fix the example"}),
        )
        .unwrap();
        let ids = vec![unclaimed.id.clone(), note.id.clone()];
        assert!(send("thr_1", &[ids[0].clone(), ids[0].clone()]).is_err());
        assert!(send("thr_1", &[ids[0].clone(), "missing".into()]).is_err());
        assert!(send("other", &ids[..1]).is_err());
        assert!(send("two", &ids).is_err());
        sql("UPDATE threads SET archived=1 WHERE id='thr_1'");
        assert!(send("thr_1", &ids).is_err());
        sql("UPDATE threads SET archived=0 WHERE id='thr_1'");
        sql("UPDATE threads SET worktree_path='second' WHERE id='thr_1'");
        assert!(send("thr_1", &ids).is_err());
        sql("UPDATE threads SET worktree_path='safe' WHERE id='thr_1';
             UPDATE artifacts SET version=2 WHERE id='a'");
        assert!(make(pin).is_err());
        assert!(
            patch_review_comment(
                &db,
                &note.id,
                PatchReviewCommentInput {
                    body: Some("new".into()),
                    ..Default::default()
                },
                &masker
            )
            .is_err()
        );
        assert!(send("thr_1", &ids).is_err());
        assert!(
            record_artifact_decision(&db, "a", "approved", "", decision_target(), &masker).is_err()
        );
        sql("UPDATE artifacts SET version=1 WHERE id='a';
             CREATE TRIGGER stop_insert BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'test failure'); END;");
        assert!(send("thr_1", &ids).is_err());
        assert!(
            record_artifact_decision(&db, "a", "approved", "", decision_target(), &masker).is_err()
        );
        assert_eq!(
            count("SELECT count(*) FROM artifacts WHERE status='pending'"),
            2
        );
        assert_eq!(count("SELECT count(*) FROM review_decisions"), 0);
        assert_eq!(count("SELECT count(*) FROM messages"), 0);
        assert_eq!(
            count("SELECT count(*) FROM review_comments WHERE status='draft'"),
            2
        );
        assert_eq!(
            count("SELECT count(*) FROM review_comments WHERE thread_id=''"),
            1
        );
        sql("DROP TRIGGER stop_insert");
        let sent = send("thr_1", &ids).unwrap();
        assert_eq!(sent.comments[0].thread_id, "thr_1");
        assert!(send("thr_1", &ids).is_err());
        assert_eq!(
            count("SELECT count(*) FROM messages WHERE kind='review_feedback'"),
            1
        );
        assert!(
            patch_review_comment(
                &db,
                &note.id,
                PatchReviewCommentInput {
                    status: Some("draft".into()),
                    ..Default::default()
                },
                &masker
            )
            .is_err()
        );
        let wrong = DecisionTarget {
            thread_id: Some("two"),
            ..decision_target()
        };
        assert!(record_artifact_decision(&db, "a", "approved", "", wrong, &masker).is_err());
        let other = DecisionTarget {
            thread_id: Some("other"),
            ..decision_target()
        };
        assert!(record_artifact_decision(&db, "b", "approved", "", other, &masker).is_err());
        let (_, decision) =
            record_artifact_decision(&db, "b", "approved", "", decision_target(), &masker).unwrap();
        assert_eq!(decision.thread_id, "thr_1");
        assert_eq!(decision.version, 1);
        assert!(
            record_artifact_decision(&db, "b", "rejected", "", decision_target(), &masker).is_err()
        );
        assert_eq!(
            count("SELECT count(*) FROM review_decisions WHERE version=1"),
            1
        );
        let general = make(
            json!({"projectId":"","threadId":"free","targetKind":"thread_quote","body":"Good"}),
        )
        .unwrap();
        assert_eq!(send("free", &[general.id]).unwrap().sent_count, 1);
    }

    #[test]
    fn pins_batch_send_decisions_allowlist_and_media_range() {
        let dir = std::env::temp_dir().join(format!("vc-review-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let masker = SecretMasker::new();
        masker.add_secret("secret-pin-token-42");

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, created_at, updated_at)
                 VALUES ('thr_1', 'proj_1', 'Review Thread', ?1, ?1)",
                params![now],
            )?;
            c.execute(
                "INSERT INTO artifacts (id, project_id, thread_id, title, kind, content, status, version, created_at, updated_at)
                 VALUES ('art_1', 'proj_1', 'thr_1', 'Hero Preview', 'html', '<h1>Hi</h1>', 'pending', 1, ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        // Auto-assign sequential pin numbers + mask secret in body
        let p1 = create_review_comment(
            &db,
            CreateReviewCommentInput {
                project_id: Some("proj_1".into()),
                thread_id: Some("thr_1".into()),
                worktree: None,
                target_kind: "artifact_pin".into(),
                artifact_id: Some("art_1".into()),
                file_path: None,
                hunk_id: None,
                line_start: None,
                line_end: None,
                quote_text: None,
                x_pct: Some(25.5),
                y_pct: Some(40.0),
                viewport: Some("desktop".into()),
                pin_number: None,
                anchor: None,
                reply_to: None,
                request_id: None,
                version: Some(1),
                body: "Tighten spacing near secret-pin-token-42".into(),
                voice_transcript: None,
                status: None,
            },
            &masker,
        )
        .unwrap();
        assert_eq!(p1.pin_number, Some(1));
        assert!(!p1.body.contains("secret-pin-token-42"));
        assert!(p1.body.contains("***"));

        let p2 = create_review_comment(
            &db,
            CreateReviewCommentInput {
                project_id: Some("proj_1".into()),
                thread_id: Some("thr_1".into()),
                worktree: None,
                target_kind: "artifact_pin".into(),
                artifact_id: Some("art_1".into()),
                file_path: None,
                hunk_id: None,
                line_start: None,
                line_end: None,
                quote_text: None,
                x_pct: Some(60.0),
                y_pct: Some(80.0),
                viewport: Some("phone".into()),
                pin_number: None,
                anchor: None,
                reply_to: None,
                request_id: None,
                version: Some(1),
                body: "Increase CTA contrast".into(),
                voice_transcript: None,
                status: None,
            },
            &masker,
        )
        .unwrap();
        assert_eq!(p2.pin_number, Some(2));

        // Send batch -> posts structured message into thr_1 and marks sent
        let batch = send_review_batch(
            &db,
            "thr_1",
            &[p1.id.clone(), p2.id.clone()],
            Some("Please address:"),
            &masker,
        )
        .unwrap();
        assert_eq!(batch.sent_count, 2);
        assert!(
            batch.message["content"]
                .as_str()
                .unwrap()
                .contains("Pin #1")
        );
        assert!(
            batch.message["content"]
                .as_str()
                .unwrap()
                .contains("Pin #2")
        );

        // Decision: changes_requested requires note; approved succeeds
        assert!(
            record_artifact_decision(
                &db,
                "art_1",
                "changes_requested",
                "",
                decision_target(),
                &masker
            )
            .is_err()
        );
        let (art, dec) = record_artifact_decision(
            &db,
            "art_1",
            "approved",
            "Looks great",
            decision_target(),
            &masker,
        )
        .unwrap();
        assert_eq!(art["status"], "approved");
        assert_eq!(dec.decision, "approved");

        // Preview URL allowlist validation
        let eff =
            json!({ "browser": { "allowlist": ["localhost", "127.0.0.1", "staging.local"] } });
        assert!(validate_preview_url("http://127.0.0.1:3000", &eff).allowed);
        assert!(validate_preview_url("https://app.staging.local/demo", &eff).allowed);
        assert!(!validate_preview_url("file:///etc/passwd", &eff).allowed);
        assert!(!validate_preview_url("javascript:alert(1)", &eff).allowed);
        assert!(!validate_preview_url("https://evil.example.com", &eff).allowed);

        // Byte range parser
        assert_eq!(parse_byte_range("bytes=0-9", 100), Some((0, 9)));
        assert_eq!(parse_byte_range("bytes=50-", 100), Some((50, 99)));
        assert_eq!(parse_byte_range("bytes=-10", 100), Some((90, 99)));
        assert_eq!(parse_byte_range("bytes=200-300", 100), None);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
