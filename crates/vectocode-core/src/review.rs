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

pub const RAW_ARTIFACT_CSP: &str = "default-src 'self' 'unsafe-inline' data: blob:; img-src * data: blob:; style-src * 'unsafe-inline'; script-src 'unsafe-inline' 'unsafe-eval'; frame-ancestors 'self'";

#[derive(Debug, Error)]
pub enum ReviewError {
    #[error("{0}")]
    Invalid(String),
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
    pub version: Option<i64>,
    pub body: String,
    pub voice_transcript: Option<String>,
    pub status: Option<String>,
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
        other => Err(ReviewError::Invalid(format!(
            "Invalid targetKind '{other}'. Expected thread_quote, file_selection, diff_hunk, or artifact_pin."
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
        voice_transcript: r.get(16)?,
        status: r.get(17)?,
        created_at: ts_to_iso(r.get(18)?),
        updated_at: ts_to_iso(r.get(19)?),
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
                    version, body, voice_transcript, status, created_at, updated_at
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
    let masked_voice = input
        .voice_transcript
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| masker.mask(s));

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
    let viewport = match input.viewport.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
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
    if target_kind == "artifact_pin" && artifact_id.is_none() {
        return Err(ReviewError::Invalid(
            "artifactId is required for artifact_pin comments.".into(),
        ));
    }

    let pin_number = if target_kind == "artifact_pin" {
        if let Some(explicit) = input.pin_number {
            Some(explicit.max(1))
        } else {
            let aid = artifact_id.as_deref().unwrap_or("");
            let next: i64 = db.with(|c| {
                let max_pin: i64 = c
                    .query_row(
                        "SELECT COALESCE(MAX(pin_number), 0) FROM review_comments WHERE artifact_id = ?1",
                        params![aid],
                        |r| r.get(0),
                    )
                    .unwrap_or(0);
                Ok(max_pin + 1)
            })?;
            Some(next)
        }
    } else {
        input.pin_number
    };

    let version = input.version.unwrap_or(1).max(1);
    let id = format!("rc_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let pid = normalize_project_id(input.project_id.as_deref());
    let tid = input
        .thread_id
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();

    db.with(|c| {
        c.execute(
            "INSERT INTO review_comments (
                id, project_id, thread_id, target_kind, artifact_id, file_path, hunk_id,
                line_start, line_end, quote_text, x_pct, y_pct, viewport, pin_number,
                version, body, voice_transcript, status, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?19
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
                masked_voice,
                status,
                now
            ],
        )?;
        Ok(())
    })?;

    get_review_comment(db, &id)?.ok_or_else(|| ReviewError::NotFound("Comment not found.".into()))
}

pub fn get_review_comment(db: &Db, id: &str) -> ReviewResult<Option<ReviewComment>> {
    let item = db.with(|c| {
        c.query_row(
            "SELECT id, project_id, thread_id, target_kind, artifact_id, file_path, hunk_id,
                    line_start, line_end, quote_text, x_pct, y_pct, viewport, pin_number,
                    version, body, voice_transcript, status, created_at, updated_at
             FROM review_comments WHERE id = ?1",
            params![id],
            map_comment_row,
        )
        .optional()
        .map_err(Into::into)
    })?;
    Ok(item)
}

pub fn patch_review_comment(
    db: &Db,
    id: &str,
    patch: PatchReviewCommentInput,
    masker: &SecretMasker,
) -> ReviewResult<ReviewComment> {
    let Some(mut cur) = get_review_comment(db, id)? else {
        return Err(ReviewError::NotFound(format!(
            "Review comment '{id}' not found."
        )));
    };
    if let Some(ref b) = patch.body {
        let trimmed = b.trim();
        if trimmed.is_empty() {
            return Err(ReviewError::Invalid(
                "Review comment body cannot be empty.".into(),
            ));
        }
        cur.body = masker.mask(trimmed);
    }
    if let Some(ref vt) = patch.voice_transcript {
        let trimmed = vt.trim();
        cur.voice_transcript = if trimmed.is_empty() {
            None
        } else {
            Some(masker.mask(trimmed))
        };
    }
    if let Some(ref st) = patch.status {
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
    db.with(|c| {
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
        Ok(())
    })?;
    cur.updated_at = ts_to_iso(now);
    Ok(cur)
}

pub fn delete_review_comment(db: &Db, id: &str) -> ReviewResult<bool> {
    let changed = db.with(|c| {
        let n = c.execute("DELETE FROM review_comments WHERE id = ?1", params![id])?;
        Ok(n)
    })?;
    Ok(changed > 0)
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

    let thread_project: Option<String> = db.with(|c| {
        c.query_row(
            "SELECT project_id FROM threads WHERE id = ?1",
            params![tid],
            |r| r.get(0),
        )
        .optional()
        .map_err(Into::into)
    })?;
    let Some(project_id) = thread_project else {
        return Err(ReviewError::Invalid(format!("Thread '{tid}' was not found.")));
    };

    let mut comments = Vec::new();
    for cid in comment_ids {
        if let Some(c) = get_review_comment(db, cid.trim())? {
            comments.push(c);
        }
    }
    if comments.is_empty() {
        return Err(ReviewError::Invalid(
            "None of the requested review comment IDs were found.".into(),
        ));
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
        db.with(|conn| {
            conn.execute(
                "UPDATE review_comments SET status = 'sent', thread_id = CASE WHEN thread_id = '' THEN ?1 ELSE thread_id END, updated_at = ?2 WHERE id = ?3",
                params![tid, now, c.id],
            )?;
            Ok(())
        })?;
        lines.push(format_comment_bullet(c));
    }

    let formatted = masker.mask(&lines.join("\n"));
    let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let sent_ids: Vec<String> = comments.iter().map(|c| c.id.clone()).collect();
    let meta = json!({ "commentIds": sent_ids });
    let tokens = (formatted.len() / 4).max(16) as i64;

    db.with(|conn| {
        conn.execute(
            "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
             VALUES (?1, ?2, 'user', 'user', ?3, 'review_feedback', ?4, ?5, ?6)",
            params![msg_id, tid, formatted, meta.to_string(), tokens, now],
        )?;
        conn.execute(
            "UPDATE threads SET tokens_used = tokens_used + ?1, updated_at = ?2, last_prompt_at = ?2 WHERE id = ?3",
            params![tokens, now, tid],
        )?;
        Ok(())
    })?;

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
}

fn format_comment_bullet(c: &ReviewComment) -> String {
    let line_span = match (c.line_start, c.line_end) {
        (Some(s), Some(e)) if e > s => format!(" L{s}-{e}"),
        (Some(s), _) => format!(" L{s}"),
        _ => String::new(),
    };
    let voice_suffix = match c.voice_transcript.as_deref() {
        Some(vt) if !vt.is_empty() && vt != c.body => format!(" (voice: {vt})"),
        _ => String::new(),
    };
    match c.target_kind.as_str() {
        "artifact_pin" => {
            let pin = c.pin_number.unwrap_or(1);
            let vp = c.viewport.as_deref().unwrap_or("desktop");
            let x = c.x_pct.unwrap_or(0.0);
            let y = c.y_pct.unwrap_or(0.0);
            format!("- Pin #{pin} ({vp}, {x:.1}%, {y:.1}%): {}{voice_suffix}", c.body)
        }
        "thread_quote" => {
            let quote = c.quote_text.as_deref().unwrap_or("");
            if quote.is_empty() {
                format!("- Quote note: {}{voice_suffix}", c.body)
            } else {
                format!("- Quote \"{quote}\": {}{voice_suffix}", c.body)
            }
        }
        "diff_hunk" => {
            let fp = c.file_path.as_deref().unwrap_or("diff");
            let hunk = c
                .hunk_id
                .as_deref()
                .map(|h| format!(" [{h}]"))
                .unwrap_or_default();
            format!("- Diff `{fp}`{hunk}{line_span}: {}{voice_suffix}", c.body)
        }
        "file_selection" => {
            let fp = c.file_path.as_deref().unwrap_or("file");
            let q = c
                .quote_text
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|s| format!(" \"{s}\""))
                .unwrap_or_default();
            format!("- File `{fp}`{line_span}{q}: {}{voice_suffix}", c.body)
        }
        _ => format!("- {}{voice_suffix}", c.body),
    }
}

pub fn record_artifact_decision(
    db: &Db,
    artifact_id: &str,
    decision: &str,
    note: &str,
    thread_id: Option<&str>,
    masker: &SecretMasker,
) -> ReviewResult<(Value, ReviewDecision)> {
    let decision = match decision.trim() {
        "approved" => "approved",
        "changes_requested" => "changes_requested",
        "rejected" => "rejected",
        other => {
            return Err(ReviewError::Invalid(format!(
                "Invalid decision '{other}'. Expected approved, changes_requested, or rejected."
            )));
        }
    };
    let clean_note = masker.mask(note.trim());
    if decision == "changes_requested" && clean_note.is_empty() {
        return Err(ReviewError::Invalid(
            "A note is required when requesting changes on an artifact.".into(),
        ));
    }

    let existing: Option<(String, String, String, String, String, String, String, i64, i64)> = db
        .with(|c| {
            c.query_row(
                "SELECT id, project_id, thread_id, title, kind, path, content, version, created_at
                 FROM artifacts WHERE id = ?1",
                params![artifact_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        r.get(7)?,
                        r.get(8)?,
                    ))
                },
            )
            .optional()
            .map_err(Into::into)
        })?;

    let Some((id, project_id, art_thread_id, title, kind, path, content, version, art_created_at)) =
        existing
    else {
        return Err(ReviewError::NotFound(format!(
            "Artifact '{artifact_id}' not found."
        )));
    };

    let target_thread = thread_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| art_thread_id.clone());

    let dec_id = format!("dec_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let now_iso = ts_to_iso(now);

    db.with(|c| {
        c.execute(
            "UPDATE artifacts SET status = ?1, updated_at = ?2 WHERE id = ?3",
            params![decision, now, id],
        )?;
        c.execute(
            "INSERT INTO review_decisions (id, artifact_id, project_id, thread_id, decision, note, decided_by, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'user', ?7)",
            params![dec_id, id, project_id, target_thread, decision, clean_note, now],
        )?;

        if !target_thread.is_empty() {
            let thread_exists: bool = c
                .query_row(
                    "SELECT 1 FROM threads WHERE id = ?1",
                    params![target_thread],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false);
            if thread_exists {
                let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                let label = match decision {
                    "approved" => "Approved",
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
        }
        Ok(())
    })?;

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
            reason: "Blocked unsafe URL scheme. Only http:// and https:// preview URLs are permitted."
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
            || clean_host
                .to_ascii_lowercase()
                .ends_with(&format!(".{e}"))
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
    let rel = rel_path.trim().trim_start_matches('/').replace('\\', "/");
    if rel.is_empty() || !is_safe_relative_path(&rel) {
        return Err(ReviewError::Forbidden(
            "Path traversal outside the project folder is blocked.".into(),
        ));
    }
    if is_forbidden_secret_path(&rel) {
        return Err(ReviewError::Forbidden(format!(
            "Inspecting secret file '{rel}' is blocked by Safety Shield."
        )));
    }
    let full = wt_dir.join(&rel);
    if !full.exists() || !full.is_file() {
        return Err(ReviewError::NotFound(format!(
            "Local file '{rel}' was not found."
        )));
    }
    let meta = std::fs::metadata(&full)?;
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
    let stream_url =
        format!("/api/media/stream?project_id={encoded_pid}&worktree={encoded_wt}&path={encoded_path}");

    let provider_routing_note = match kind {
        "video" => "Zero VectoCode file size cap. Gemini BYOK Files API accepts raw video up to 2 GB/20 GB; CLI adapters use local frame/transcript extraction.",
        "audio" => "Zero VectoCode file size cap. Gemini BYOK Files API ingests raw audio directly; CLI adapters transcribe locally and attach @path context.",
        "document" => "Zero VectoCode file size cap. Read straight off disk for all providers (Gemini BYOK accepts raw PDFs up to 2 GB/20 GB).",
        "image" => "Zero VectoCode file size cap. Previewed directly off disk and ready for numbered visual review pins.",
        _ => "Zero VectoCode file size cap. File stays local on disk and streams directly with HTTP Range support.",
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaKeyframe {
    pub timestamp_sec: f64,
    pub label: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaExtractResult {
    pub path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub duration_seconds: Option<f64>,
    pub extractor: String,
    pub keyframes: Vec<MediaKeyframe>,
    pub transcript_excerpt: String,
    pub provider_routing_note: String,
}

/// Extracts local document excerpt or video/audio duration & timestamped keyframes
/// via local `ffprobe`/`ffmpeg` when available, with graceful pure-Rust fallback.
/// Rejects `..` path traversal and secret files with `403`.
pub fn extract_local_media(
    wt_dir: &Path,
    data_dir: &Path,
    rel_path: &str,
    max_frames: usize,
    masker: &SecretMasker,
) -> ReviewResult<MediaExtractResult> {
    let rel = rel_path.trim().trim_start_matches('/').replace('\\', "/");
    if rel.is_empty() || !is_safe_relative_path(&rel) {
        return Err(ReviewError::Forbidden(
            "Path traversal outside the project folder is blocked.".into(),
        ));
    }
    if is_forbidden_secret_path(&rel) {
        return Err(ReviewError::Forbidden(format!(
            "Extracting secret file '{rel}' is blocked by Safety Shield."
        )));
    }
    let full = wt_dir.join(&rel);
    if !full.exists() || !full.is_file() {
        return Err(ReviewError::NotFound(format!(
            "Local file '{rel}' was not found."
        )));
    }

    let size_bytes = std::fs::metadata(&full)?.len();
    let (mime, kind) = detect_media_mime_and_kind(&rel);
    let max_frames = max_frames.clamp(1, 12);

    if kind == "document" && is_text_mime(mime) {
        let raw = std::fs::read(&full).unwrap_or_default();
        let slice = &raw[..raw.len().min(4096)];
        let excerpt: String = masker
            .mask(&String::from_utf8_lossy(slice))
            .chars()
            .take(1000)
            .collect();
        return Ok(MediaExtractResult {
            path: rel,
            kind: kind.to_string(),
            size_bytes,
            duration_seconds: None,
            extractor: "rust_fallback".to_string(),
            keyframes: Vec::new(),
            transcript_excerpt: excerpt,
            provider_routing_note: "Extracted local text excerpt directly from disk; zero VectoCode upload cap.".to_string(),
        });
    }

    // Video/audio: probe duration via ffprobe and attempt ffmpeg keyframe extraction
    let mut duration_seconds: Option<f64> = None;
    let mut extractor = "rust_fallback".to_string();
    let mut keyframes = Vec::new();

    if matches!(kind, "video" | "audio") {
        let mut probe_cmd = std::process::Command::new("ffprobe");
        crate::adapters::no_window_std(&mut probe_cmd);
        if let Ok(out) = probe_cmd
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "default=noprint_wrappers=1:nokey=1",
            ])
            .arg(&full)
            .stdin(std::process::Stdio::null())
            .output()
        && out.status.success()
        {
            let txt = String::from_utf8_lossy(&out.stdout);
            if let Ok(sec) = txt.trim().parse::<f64>()
                && sec.is_finite()
                && sec > 0.0
            {
                duration_seconds = Some((sec * 100.0).round() / 100.0);
                extractor = "ffmpeg".to_string();
            }
        }
    }

    if kind == "video" && extractor == "ffmpeg" {
        let dur = duration_seconds.unwrap_or(1.0);
        let frames_dir = data_dir
            .join("media-frames")
            .join(&uuid::Uuid::new_v4().simple().to_string()[..8]);
        let _ = std::fs::create_dir_all(&frames_dir);
        let step = (dur / max_frames as f64).max(0.5);
        for i in 0..max_frames {
            let ts = ((i as f64) * step).min((dur - 0.1).max(0.0));
            let frame_file = frames_dir.join(format!("frame_{i}.jpg"));
            let mut ff_cmd = std::process::Command::new("ffmpeg");
            crate::adapters::no_window_std(&mut ff_cmd);
            let ok = ff_cmd
                .args(["-y", "-ss", &format!("{ts:.2}"), "-i"])
                .arg(&full)
                .args(["-frames:v", "1", "-q:v", "4"])
                .arg(&frame_file)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success() && frame_file.is_file());
            let mins = (ts as u64) / 60;
            let secs = (ts as u64) % 60;
            keyframes.push(MediaKeyframe {
                timestamp_sec: (ts * 100.0).round() / 100.0,
                label: format!("{mins:02}:{secs:02}"),
                path: ok.then(|| {
                    let dir_name = frames_dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    format!("media-frames/{dir_name}/frame_{i}.jpg")
                }),
            });
        }
    }

    if keyframes.is_empty() && kind == "video" {
        keyframes.push(MediaKeyframe {
            timestamp_sec: 0.0,
            label: "00:00".to_string(),
            path: None,
        });
    }

    Ok(MediaExtractResult {
        path: rel,
        kind: kind.to_string(),
        size_bytes,
        duration_seconds,
        extractor,
        keyframes,
        transcript_excerpt: String::new(),
        provider_routing_note: "Extracted local metadata/keyframes for Claude/Codex/Antigravity; Gemini BYOK supports direct video upload.".to_string(),
    })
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
    let normalized_url = check.normalized_url.unwrap_or_else(|| input.url.trim().to_string());
    let viewport = match input.viewport.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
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
        &["chromium", "chromium-browser", "google-chrome", "microsoft-edge"]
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
        assert!(batch.message["content"].as_str().unwrap().contains("Pin #1"));
        assert!(batch.message["content"].as_str().unwrap().contains("Pin #2"));

        // Decision: changes_requested requires note; approved succeeds
        assert!(
            record_artifact_decision(&db, "art_1", "changes_requested", "", Some("thr_1"), &masker)
                .is_err()
        );
        let (art, dec) = record_artifact_decision(
            &db,
            "art_1",
            "approved",
            "Looks great",
            Some("thr_1"),
            &masker,
        )
        .unwrap();
        assert_eq!(art["status"], "approved");
        assert_eq!(dec.decision, "approved");

        // Preview URL allowlist validation
        let eff = json!({ "browser": { "allowlist": ["localhost", "127.0.0.1", "staging.local"] } });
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
