mod timing;
use crate::db::{Db, DbResult, normalize_project_id, now_ms};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;
pub use timing::next_occurrence;

#[derive(Debug, Error)]
pub enum ScheduleError {
    #[error("{0}")]
    Invalid(String),
    #[error("db error: {0}")]
    Db(#[from] crate::db::DbError),
}

pub type ScheduleResult<T> = Result<T, ScheduleError>;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleItem {
    pub id: String,
    pub project_id: String,
    pub name: String,
    pub cron: String,
    pub cron_tz: String,
    pub prompt: String,
    pub enabled: bool,
    pub worktree: String,
    pub max_iterations: i64,
    pub run_count: i64,
    pub kind: String,
    pub interval_secs: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateScheduleInput {
    pub project_id: String,
    pub name: String,
    #[serde(default)]
    pub cron: String,
    #[serde(default = "default_tz")]
    pub cron_tz: String,
    pub prompt: String,
    /// Paused by default (`enabled: false`) unless explicitly enabled.
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_wt")]
    pub worktree: String,
    #[serde(default = "default_max_iter")]
    pub max_iterations: i64,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default)]
    pub interval_secs: i64,
}

fn default_tz() -> String {
    "UTC".to_string()
}

fn default_wt() -> String {
    "main".to_string()
}

fn default_max_iter() -> i64 {
    10
}

fn default_kind() -> String {
    "cron".to_string()
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchScheduleInput {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub cron: Option<String>,
    pub cron_tz: Option<String>,
    pub prompt: Option<String>,
    pub worktree: Option<String>,
    pub max_iterations: Option<i64>,
}

pub fn validate_cron_tz(tz: &str) -> ScheduleResult<String> {
    let trimmed = tz.trim();
    if trimmed.is_empty() {
        return Ok("UTC".to_string());
    }
    trimmed.parse::<chrono_tz::Tz>().map_err(|_| {
        ScheduleError::Invalid(format!(
            "Invalid CRON_TZ '{trimmed}'. Provide a valid IANA timezone such as UTC or America/New_York."
        ))
    })?;
    Ok(trimmed.to_string())
}

pub fn validate_cron_expr(expr: &str, kind: &str) -> ScheduleResult<()> {
    if kind == "loop" {
        return Ok(());
    }
    timing::check_calendar(expr)
}

pub fn parse_interval_secs(spec: &str) -> ScheduleResult<i64> {
    let s = spec.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err(ScheduleError::Invalid(
            "Provide an interval like 30s, 5m, or 1h.".into(),
        ));
    }
    let (num_str, mult) = if let Some(v) = s.strip_suffix('s') {
        (v, 1i64)
    } else if let Some(v) = s.strip_suffix('m') {
        (v, 60i64)
    } else if let Some(v) = s.strip_suffix('h') {
        (v, 3600i64)
    } else {
        (s.as_str(), 60i64)
    };
    let n: i64 = num_str
        .trim()
        .parse()
        .map_err(|_| ScheduleError::Invalid(format!("Invalid interval '{spec}'.")))?;
    let total = n
        .checked_mul(mult)
        .filter(|n| n.checked_mul(1000).is_some())
        .ok_or_else(|| ScheduleError::Invalid("Choose a shorter interval.".into()))?;
    if total < 5 {
        return Err(ScheduleError::Invalid(
            "Loop interval must be at least 5 seconds.".into(),
        ));
    }
    Ok(total)
}

pub fn list_schedules(db: &Db, project_id: Option<&str>) -> DbResult<Vec<ScheduleItem>> {
    db.with(|c| {
        let mut items = Vec::new();
        if let Some(pid) = project_id.filter(|s| !s.trim().is_empty()) {
            let mut stmt = c.prepare(
                "SELECT id, project_id, name, cron_expr, cron_tz, prompt, paused, worktree_branch, max_iterations, run_count, kind, interval_secs
                 FROM schedules WHERE project_id = ?1 OR (?1 = 'default' AND project_id = '') ORDER BY created_at DESC",
            )?;
            let rows = stmt.query_map(params![pid], map_schedule_row)?;
            for r in rows {
                items.push(r?);
            }
        } else {
            let mut stmt = c.prepare(
                "SELECT id, project_id, name, cron_expr, cron_tz, prompt, paused, worktree_branch, max_iterations, run_count, kind, interval_secs
                 FROM schedules ORDER BY created_at DESC",
            )?;
            let rows = stmt.query_map([], map_schedule_row)?;
            for r in rows {
                items.push(r?);
            }
        }
        Ok(items)
    })
}

fn map_schedule_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ScheduleItem> {
    let paused: i64 = r.get(6)?;
    Ok(ScheduleItem {
        id: r.get(0)?,
        project_id: r.get(1)?,
        name: r.get(2)?,
        cron: r.get(3)?,
        cron_tz: r.get(4)?,
        prompt: r.get(5)?,
        enabled: paused == 0,
        worktree: r.get(7)?,
        max_iterations: r.get(8)?,
        run_count: r.get(9)?,
        kind: r.get(10)?,
        interval_secs: r.get(11)?,
    })
}

pub fn create_schedule(db: &Db, input: CreateScheduleInput) -> ScheduleResult<ScheduleItem> {
    if input.name.trim().is_empty() || input.prompt.trim().is_empty() {
        return Err(ScheduleError::Invalid(
            "Schedule name and prompt are required.".into(),
        ));
    }
    let tz = validate_cron_tz(&input.cron_tz)?;
    let kind = if input.kind == "loop" { "loop" } else { "cron" };
    if kind == "loop" && input.interval_secs < 5 {
        return Err(ScheduleError::Invalid(
            "Choose an interval of at least 5 seconds.".into(),
        ));
    }
    let project_id = normalize_project_id(Some(&input.project_id));
    validate_cron_expr(&input.cron, kind)?;

    let id = format!("sch_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let paused: i64 = if input.enabled { 0 } else { 1 };
    let wt = if input.worktree.trim().is_empty() {
        "main".to_string()
    } else {
        input.worktree.trim().to_string()
    };

    db.with(|c| {
        c.execute(
            "INSERT INTO schedules (id, project_id, name, cron_expr, cron_tz, prompt, mode, worktree_branch, paused, max_iterations, run_count, kind, interval_secs, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'Quick', ?7, ?8, ?9, 0, ?10, ?11, ?12, ?12)",
            params![
                id,
                project_id,
                input.name.trim(),
                input.cron.trim(),
                tz,
                input.prompt.trim(),
                wt,
                paused,
                input.max_iterations.max(0),
                kind,
                input.interval_secs.max(0),
                now
            ],
        )?;
        Ok(())
    })?;

    Ok(ScheduleItem {
        id,
        project_id,
        name: input.name.trim().to_string(),
        cron: input.cron.trim().to_string(),
        cron_tz: tz,
        prompt: input.prompt.trim().to_string(),
        enabled: input.enabled,
        worktree: wt,
        max_iterations: input.max_iterations.max(0),
        run_count: 0,
        kind: kind.to_string(),
        interval_secs: input.interval_secs.max(0),
    })
}

pub fn update_schedule(
    db: &Db,
    schedule_id: &str,
    patch: PatchScheduleInput,
) -> ScheduleResult<ScheduleItem> {
    let existing = db.with(|c| {
        c.query_row(
            "SELECT id, project_id, name, cron_expr, cron_tz, prompt, paused, worktree_branch, max_iterations, run_count, kind, interval_secs
             FROM schedules WHERE id = ?1",
            params![schedule_id],
            map_schedule_row,
        )
        .optional()
        .map_err(Into::into)
    })?;
    let Some(mut cur) = existing else {
        return Err(ScheduleError::Invalid(format!(
            "Schedule '{schedule_id}' not found."
        )));
    };

    if let Some(n) = patch.name {
        cur.name = n.trim().to_string();
    }
    if let Some(e) = patch.enabled {
        cur.enabled = e;
    }
    if let Some(cr) = patch.cron {
        validate_cron_expr(&cr, &cur.kind)?;
        cur.cron = cr.trim().to_string();
    }
    if let Some(tz) = patch.cron_tz {
        cur.cron_tz = validate_cron_tz(&tz)?;
    }
    if let Some(pr) = patch.prompt {
        cur.prompt = pr.trim().to_string();
    }
    if let Some(wt) = patch.worktree {
        cur.worktree = wt.trim().to_string();
    }
    if let Some(mi) = patch.max_iterations {
        cur.max_iterations = mi.max(0);
    }

    if cur.name.is_empty() || cur.prompt.is_empty() {
        return Err(ScheduleError::Invalid(
            "Schedule name and prompt are required.".into(),
        ));
    }
    let paused: i64 = if cur.enabled { 0 } else { 1 };
    let now = now_ms();
    db.with(|c| {
        c.execute(
            "UPDATE schedules SET name=?1, cron_expr=?2, cron_tz=?3, prompt=?4, paused=?5, worktree_branch=?6, max_iterations=?7, updated_at=?8 WHERE id=?9",
            params![
                cur.name,
                cur.cron,
                cur.cron_tz,
                cur.prompt,
                paused,
                cur.worktree,
                cur.max_iterations,
                now,
                cur.id
            ],
        )?;
        Ok(())
    })?;

    Ok(cur)
}

pub fn delete_schedule(db: &Db, schedule_id: &str) -> DbResult<bool> {
    db.with(|c| {
        let changed = c.execute("DELETE FROM schedules WHERE id = ?1", params![schedule_id])?;
        Ok(changed > 0)
    })
}
