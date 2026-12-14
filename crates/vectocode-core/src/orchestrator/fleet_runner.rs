//! Parallel VectoFleet / VectoHive team execution, folder leases, hive board posts,
//! and RAM-scaled heavy build concurrency limits.
use super::planner::resolve_local_endpoint_url;
use super::triage::create_triage_item;
use super::{
    OrchError, OrchResult, RunRegistry, ThreadRunParams, WorkerTraceEvent, director, emit_event,
    save_run_checkpoint, ts_to_iso,
};
use crate::adapters::{AdapterRunRequest, StreamEvent, StreamRunRequest, run_prompt_stream};
use crate::commands::context;
use crate::db::{Db, DbResult, general_workspace_dir, normalize_project_id, now_ms};
use crate::evidence::{self, CheckStatus};
use crate::git::{create_worktree, resolve_worktree_path};
use crate::settings::{SettingsStore, detect_system_ram};
use crate::vault::SecretVault;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use tokio::sync::{Semaphore, broadcast, mpsc, watch};
use tokio::task::JoinSet;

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
    pub run_id: Option<String>,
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
            match self
                .active
                .compare_exchange(cur, cur + 1, Ordering::SeqCst, Ordering::SeqCst)
            {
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
            .split('/')
            .filter(|part| !matches!(*part, "" | "." | "*" | "**"))
            .collect::<Vec<_>>()
            .join("/")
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
            "SELECT id, project_id, worker, glob_path, worktree_path, created_at, NULLIF(run_id, '')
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
                    run_id: r.get(6)?,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
}

fn lease_conflict(
    tx: &rusqlite::Transaction,
    project: &str,
    prefix: &str,
) -> DbResult<Option<String>> {
    let mut stmt = tx.prepare(
        "SELECT glob_path, worker FROM folder_leases WHERE project_id = ?1 AND active = 1",
    )?;
    let mut rows = stmt.query([project])?;
    while let Some(row) = rows.next()? {
        let existing: String = row.get(0)?;
        if paths_overlap(&existing, prefix) {
            let owner: String = row.get(1)?;
            return Ok(Some(format!(
                "Folder '{prefix}' overlaps '{existing}' assigned to '{owner}'."
            )));
        }
    }
    Ok(None)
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
    let id = format!("lease_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    db.with(|c| {
        let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        if let Some(message) = lease_conflict(&tx, project_id, prefix)? {
            return Ok(Err(OrchError::Conflict(message)));
        }
        tx.execute(
            "INSERT INTO folder_leases (id, project_id, thread_id, worker, glob_path, worktree_path, active, created_at)
             VALUES (?1, ?2, '', ?3, ?4, ?5, 1, ?6)",
            params![id, project_id, owner, prefix, worktree, now],
        )?;
        tx.commit()?;
        Ok(Ok(()))
    })??;
    Ok(FolderLease {
        id,
        project_id: project_id.to_string(),
        owner: owner.to_string(),
        path_prefix: prefix.to_string(),
        worktree: worktree.to_string(),
        run_id: None,
        created_at: ts_to_iso(now),
    })
}

/// A canceled team can still be winding down. Its worker join or startup
/// reconciliation owns release, even when the run no longer says "running".
pub fn release_lease(db: &Db, lease_id: &str) -> OrchResult<bool> {
    let (changed, reserved) = db.with(|c| {
        let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE folder_leases SET active = 0, released_at = ?1
             WHERE id = ?2 AND active = 1 AND NULLIF(run_id, '') IS NULL",
            params![now_ms(), lease_id],
        )?;
        let reserved = changed == 0
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM folder_leases WHERE id = ?1 AND active = 1)",
                [lease_id],
                |r| r.get::<_, bool>(0),
            )?;
        tx.commit()?;
        Ok((changed, reserved))
    })?;
    if reserved {
        return Err(OrchError::Conflict(
            "This folder belongs to a team run. Stop the run and wait for its helpers to finish."
                .into(),
        ));
    }
    Ok(changed > 0)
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
/// - Checks each worker's tracked diff and records its readiness for human review.
pub fn start_hive_run(p: HiveRunParams) -> OrchResult<Value> {
    start_team(p, None)
}

pub(crate) fn start_team(
    mut p: HiveRunParams,
    fleet: Option<Arc<crate::fleet::Dispatch>>,
) -> OrchResult<Value> {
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
        let folder = a.folder.trim().replace('\\', "/");
        if a.name.trim().is_empty()
            || folder.is_empty()
            || folder.contains(':')
            || folder.split('/').any(|part| part == "..")
            || !crate::git::is_safe_relative_path(&folder)
            || !matches!(
                a.provider.as_str(),
                "agy" | "antigravity" | "claude" | "codex" | "local"
            )
        {
            return Err(OrchError::Invalid(
                "Each worker needs a name, a supported provider and a folder inside this project."
                    .into(),
            ));
        }
        for (j, b) in p.workers.iter().enumerate().skip(i + 1) {
            if a.name.trim().eq_ignore_ascii_case(b.name.trim()) {
                return Err(OrchError::Conflict(
                    "Each worker needs a distinct name.".into(),
                ));
            }
            if paths_overlap(&a.folder, &b.folder)
                && !fleet.as_ref().is_some_and(|f| f.reader(i) || f.reader(j))
            {
                return Err(OrchError::Conflict(format!(
                    "Worker '{}' folder '{}' overlaps worker '{}' folder '{}'.",
                    a.name, a.folder, b.name, b.folder
                )));
            }
        }
    }

    let worktree = if !p.thread_id.is_empty() {
        p.db.with(|c| {
            Ok(c.query_row(
                "SELECT worktree_path FROM threads WHERE id = ?1 AND project_id = ?2",
                params![p.thread_id, p.project_id],
                |row| row.get::<_, String>(0),
            )
            .optional()?)
        })?
        .ok_or_else(|| {
            OrchError::Conflict(
                "The selected task belongs to another project or no longer exists.".into(),
            )
        })?
    } else {
        "main".into()
    };
    let root = match p.project_root.as_deref() {
        Some(root) => resolve_worktree_path(root, Some(&worktree)).map_err(|_| {
            OrchError::Conflict("The selected team worktree is unavailable.".into())
        })?,
        None if p.project_id == "default" => general_workspace_dir(&p.db.data_dir),
        None => {
            return Err(OrchError::Conflict(
                "The team project is unavailable.".into(),
            ));
        }
    };
    if !root.is_dir() {
        return Err(OrchError::Conflict(
            "The team folder is unavailable.".into(),
        ));
    }
    let base = evidence::head_commit(&root).ok_or_else(|| {
        OrchError::Conflict(
            "Parallel workers need a Git project with a starting commit for isolated worktrees."
                .into(),
        )
    })?;

    if let Some(f) = &fleet
        && f.source() != (root.as_path(), base.as_str())
    {
        return Err(OrchError::Conflict("The reviewed checkout changed.".into()));
    }
    let run_id = fleet
        .as_ref()
        .map(|f| f.id().to_owned())
        .unwrap_or_else(|| {
            format!(
                "run_hive_{}",
                &uuid::Uuid::new_v4().simple().to_string()[..8]
            )
        });
    let resolved = p
        .settings
        .resolve(Some(&p.project_id), p.project_root.as_deref());
    let ram = detect_system_ram();
    let ram_cap = resolved.effective["ramHeavyBuildCap"]
        .as_u64()
        .unwrap_or(ram.recommended_heavy_build_cap as u64)
        .clamp(1, u64::from(crate::settings::MAX_HEAVY_TASKS)) as usize;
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

    let wt_base = p.db.data_dir.join("worktrees").join(&p.project_id);
    let started_ms = now_ms();
    // A team has many worker contexts. Count the coordinator's own goal and
    // result in chat history, leaving worker inference in the usage records.
    let team_context = if p.thread_id.is_empty() {
        None
    } else {
        let chat = context::current(&p.db, &p.thread_id)?;
        context::scope(
            &chat.provider,
            &chat.model,
            evidence::checkout_key(&root).as_deref(),
        )
    };
    let masked_goal = masker.mask(&p.goal);

    // Claim all folders and persist their actual checkout names in one transaction.
    let mut prepared = Vec::with_capacity(p.workers.len());
    let mut assignments = Vec::with_capacity(p.workers.len());
    for (index, w) in p.workers.iter().enumerate() {
        let safe_name: String = w
            .name
            .trim()
            .chars()
            .take(24)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' {
                    c
                } else {
                    '-'
                }
            })
            .collect();
        let wt_label = fleet
            .as_ref()
            .map(|f| f.label(index))
            .unwrap_or_else(|| format!("vc-{}-{index}-{safe_name}", &run_id["run_hive_".len()..]));
        let lease_id = format!("lease_{}", uuid::Uuid::new_v4().simple());
        assignments.push(WorkerTraceEvent {
            git_evidence: None,
            worker: w.name.clone(),
            provider: w.provider.clone(),
            model: None,
            effort: None,
            worktree: wt_label.clone(),
            status: "queued".into(),
            summary: masker.mask(w.folder.trim()),
        });
        prepared.push((w.clone(), wt_label, root.clone(), lease_id));
    }
    p.db.with(|c| {
        let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
        if !p.thread_id.is_empty() && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id = ?1 AND status = 'running')",
            [&p.thread_id], |row| row.get::<_, bool>(0),
        )? {
            return Ok(Err(OrchError::Conflict("This conversation already has work running.".into())));
        }
        if let Some(f)=&fleet && let Err(reason)=f.reserve(&tx){return Ok(Err(OrchError::Conflict(reason)));}
        for (index,(worker, label, _, lease)) in prepared.iter().enumerate() {
            // Read-only assignments have no write ownership. Their individual
            // checkouts are still checked for changes before integration.
            if fleet.as_ref().is_some_and(|f|f.reader(index)){continue;}
            let prefix = worker.folder.trim();
            if let Some(message) = lease_conflict(&tx, &p.project_id, prefix)? {
                return Ok(Err(OrchError::Conflict(message)));
            }
            tx.execute(
                "INSERT INTO folder_leases (id, project_id, thread_id, worker, glob_path, worktree_path, active, created_at, run_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8)",
                params![lease, p.project_id, p.thread_id, worker.name.trim(), prefix, label, started_ms, run_id],
            )?;
        }
        tx.execute(
            "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at,
                               execution_owner, checkpoint_at, checkpoint_stage, worker_events_json)
             VALUES (?1, ?2, ?3, 'VectoHive', 'multi', 'multi', 'running', ?4, ?5, ?4, 'preparing', ?6)",
            params![run_id, p.project_id, p.thread_id, started_ms, p.registry.execution_owner(), json!(assignments).to_string()],
        )?;
        if let Some(f)=&fleet{
            tx.execute("UPDATE runs SET checkout_key=?1,worktree_label=?2,base_commit=?3 WHERE id=?4",
                params![f.checkout_key(),worktree,base,run_id])?;
            f.record(&tx,&masker)?;
        }
        if !p.thread_id.is_empty() {
            tx.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at, context_key)
                 VALUES (?1, ?2, 'user', 'user', ?3, 'chat', ?4, ?5, ?6, ?7)",
                params![format!("msg_{}", uuid::Uuid::new_v4().simple()), p.thread_id, masked_goal,
                    json!({"runId":run_id, "gear":"VectoHive"}).to_string(), context::estimate(&masked_goal), started_ms, team_context],
            )?;
        }
        tx.execute(
            "UPDATE threads SET status = 'running', updated_at = ?1, tokens_used = tokens_used + ?4
             WHERE id = ?2 AND project_id = ?3",
            params![started_ms, p.thread_id, p.project_id, context::estimate(&masked_goal)],
        )?;
        tx.commit()?;
        Ok(Ok(()))
    })??;
    let cancel_rx = p.registry.register(&run_id);
    let active =
        p.db.with(|c| {
            Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE id=?1 AND status='running')",
                [&run_id],
                |r| r.get::<_, bool>(0),
            )?)
        })
        .unwrap_or(false);
    if !active {
        p.registry.cancel(&run_id);
    }
    for (_, label, path, _) in &mut prepared {
        let stopped =
            *cancel_rx.borrow() || fleet.as_ref().is_some_and(|f| now_ms() >= f.deadline());
        let isolated = (!stopped)
            .then(|| {
                create_worktree(
                    &root,
                    &wt_base,
                    label,
                    Some(&base),
                    if fleet.is_some() { &[] } else { &includes },
                    &[],
                    &[],
                    &[],
                    true,
                    &[],
                    &masker,
                    false,
                )
                .ok()
            })
            .flatten()
            .map(|(info, _, _)| PathBuf::from(info.path))
            .filter(|dir| dir.is_dir() && evidence::head_commit(dir).as_ref() == Some(&base));
        let Some(dir) = isolated else {
            p.registry.unregister(&run_id);
            let detail = if stopped {
                "The team stopped while preparing its copies. No worker started.".into()
            } else {
                format!("Could not prepare isolated worktree '{label}'. No worker started.")
            };
            let now = now_ms();
            p.db.with(|c| {
                let tx = c.unchecked_transaction()?;
                tx.execute(
                    "UPDATE runs SET status = 'error', output_text = ?1, finished_at = ?2 WHERE id = ?3 AND status = 'running'",
                    params![detail, now, run_id],
                )?;
                tx.execute("UPDATE folder_leases SET active = 0, released_at = ?1 WHERE run_id = ?2", params![now, run_id])?;
                tx.execute(
                    "UPDATE threads SET status = 'waiting', updated_at = ?1 WHERE id = ?2 AND status = 'running'
                     AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?2 AND status = 'running')",
                    params![now, p.thread_id],
                )?;
                tx.commit()?;
                Ok(())
            })?;
            return Err(OrchError::Conflict(detail));
        };
        *path = dir;
    }
    save_run_checkpoint(&p.db, &run_id, "building", &[], &assignments);

    if let Err(error) = create_hive_post(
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
    ) {
        tracing::warn!(%error, run_id = %run_id, "Could not record VectoHive start post.");
    }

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

    let response = if let Some(f) = &fleet {
        f.initial(&masker)
    } else {
        response
    };
    emit_event(&p.events_tx, json!({
        "type": "run.started",
        "runId": run_id,
        "threadId": p.thread_id,
        "gear": "VectoHive",
        "provider": "multi",
        "model": "multi"
    }));

    let run_id_bg = run_id.clone();
    tokio::spawn(async move {
        execute_hive_run_bg(
            run_id_bg,
            started_ms,
            ram_cap,
            p,
            prepared,
            cancel_rx,
            (team_context, fleet),
        )
        .await;
    });

    Ok(response)
}

pub(super) async fn execute_hive_run_bg(
    run_id: String,
    started_ms: i64,
    ram_cap: usize,
    p: HiveRunParams,
    prepared: Vec<(HiveWorkerSpec, String, PathBuf, String)>,
    cancel_rx: watch::Receiver<bool>,
    context_and_plan: (Option<String>, Option<Arc<crate::fleet::Dispatch>>),
) {
    let (team_context, fleet) = context_and_plan;
    let sem = Arc::new(Semaphore::new(
        fleet
            .as_ref()
            .map_or(ram_cap, |f| f.parallel().min(ram_cap))
            .max(1),
    ));
    let watchdog = fleet.as_ref().map(|f| {
        if f.request_review().is_err() {
            f.stop_all();
        }
        let plan = Arc::downgrade(f);
        let mut global = cancel_rx.clone();
        let timed = f.deadline() != i64::MAX;
        let remaining = if timed {
            (f.deadline() - now_ms()).max(0) as u64
        } else {
            0
        };
        tokio::spawn(async move {
            if !*global.borrow() {
                tokio::select! {
                    _=global.changed()=>{},
                    _=tokio::time::sleep(std::time::Duration::from_millis(remaining)), if timed =>{}
                }
            }
            if let Some(f) = plan.upgrade() {
                f.stop_all();
            }
        })
    });
    let masker = p.vault.masker();
    let clean_pid = if p.project_id.trim().is_empty() || p.project_id == "default" {
        None
    } else {
        Some(p.project_id.as_str())
    };
    let resolved = p.settings.resolve(clean_pid, p.project_root.as_deref());
    let mut base_env_vars: Vec<(String, String)> = if fleet.is_some() {
        vec![]
    } else {
        p.settings
            .env_with_provenance(p.project_root.as_deref())
            .into_iter()
            .map(|(k, v, _)| (k, v))
            .collect()
    };
    if fleet.is_none() {
        base_env_vars.extend(p.vault.runtime_env_map(Some(&p.project_id)));
    }
    let effort = resolved.effective["effort"]
        .as_str()
        .unwrap_or("medium")
        .to_string();
    let shield_mode = resolved.effective["shieldMode"]
        .as_str()
        .unwrap_or("Balanced")
        .to_string();

    let worker_count = prepared.len();
    let mut join_set = JoinSet::new();
    let mut triage_ids: Vec<(String, usize)> = Vec::new();
    let mut lease_ids: Vec<String> = Vec::new();
    let mut workers: Vec<_> = prepared
        .iter()
        .map(|(w, worktree, _, _)| WorkerTraceEvent {
            git_evidence: None,
            worker: w.name.clone(),
            provider: w.provider.clone(),
            model: None,
            effort: None,
            worktree: worktree.clone(),
            status: "queued".into(),
            summary: masker.mask(w.folder.trim()),
        })
        .collect();

    for (index, (w, wt_label, wt_dir, lease_id)) in prepared.into_iter().enumerate() {
        lease_ids.push(lease_id);
        let tri = create_triage_item(
            &p.db,
            &p.project_id,
            &p.thread_id,
            &w.name,
            &w.provider,
            &wt_label,
            &format!("{} ({})", w.name, w.folder),
            &masker.mask(
                &fleet
                    .as_ref()
                    .map(|f| format!("Queued · {}", f.brief(index)))
                    .unwrap_or_else(|| p.goal.clone()),
            ),
            "Active",
        );
        let tri_id = tri.ok().map(|t| t.id).unwrap_or_default();
        if !tri_id.is_empty() {
            if let Err(error) = p.db.with(|c| {
                c.execute(
                    "UPDATE triage_items SET run_id = ?1 WHERE id = ?2",
                    params![run_id, tri_id],
                )?;
                Ok(())
            }) {
                tracing::warn!(%error, run_id = %run_id, triage_id = %tri_id, "Could not link triage item to VectoHive run.");
            }
            triage_ids.push((tri_id, index));
        }

        let sem_c = sem.clone();
        let db_c = p.db.clone();
        let limiter_c = p.limiter.clone();
        let events_c = p.events_tx.clone();
        let masker_c = masker.clone();
        let fleet_c = fleet.clone();
        let mut cancel_c = fleet_c
            .as_ref()
            .map_or_else(|| cancel_rx.clone(), |f| f.receiver(index));
        let run_id_c = run_id.clone();
        let pid_c = p.project_id.clone();
        let tid_c = p.thread_id.clone();
        let goal_c = p.goal.clone();
        let state_dir_c = p.db.data_dir.join("adapter-state");
        let resolved_c = resolved.clone();
        let env_vars_c = base_env_vars.clone();
        let effort_c = effort.clone();
        let shield_c = shield_mode.clone();
        let settings_c = p.settings.clone();
        let project_root_c = p.project_root.clone();

        join_set.spawn(async move {
            let blocked = |reason: String| {
                (
                    WorkerTraceEvent {
                        git_evidence: None,
                        worker: w.name.clone(),
                        provider: w.provider.clone(),
                        model: None,
                        effort: None,
                        worktree: wt_label.clone(),
                        status: "blocked".into(),
                        summary: masker_c.mask(&reason),
                    },
                    0,
                )
            };
            if let Some(f) = &fleet_c
                && let Err(reason) = f.wait(index).await
                && !*cancel_c.borrow()
            {
                return blocked(reason);
            }
            let _permit = if *cancel_c.borrow() {
                None
            } else {
                tokio::select! {
                    permit=sem_c.acquire_owned()=>permit.ok(),
                    _=cancel_c.changed()=>None,
                }
            };
            let _guard = loop {
                if *cancel_c.borrow() {
                    break None;
                }
                if let Some(guard) = limiter_c.try_acquire(ram_cap as u32) {
                    break Some(guard);
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            };
            if *cancel_c.borrow() || _permit.is_none() {
                return (
                    WorkerTraceEvent {
                        git_evidence: None,
                        worker: w.name,
                        provider: w.provider,
                        model: None,
                        effort: None,
                        worktree: wt_label,
                        status: "canceled".to_string(),
                        summary: "Canceled before start".to_string(),
                    },
                    0,
                );
            }
            let launch = if let Some(f) = &fleet_c {
                match f.prepare(index, &wt_dir, &masker_c).await {
                    Ok(launch) => Some(launch),
                    Err(reason) => return blocked(reason),
                }
            } else {
                None
            };
            emit_event(&events_c, json!({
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
                emit_event(&events_c, json!({ "type": "hive.post", "post": post }));
            }

            let check_base = evidence::head_commit(&wt_dir);
            crate::verification::baseline(&db_c, &run_id_c, Some(&w.name), &wt_dir);
            let (model, local_endpoint_url, connections, shield_c, prompt, effort_c, env_vars_c) =
                if let Some(approved) = launch {
                    let effort = fleet_c
                        .as_ref()
                        .map(|f| f.effort().to_string())
                        .unwrap_or(effort_c);
                    (
                        approved.model,
                        approved.endpoint,
                        Ok(approved.access),
                        approved.shield,
                        approved.prompt,
                        effort,
                        vec![],
                    )
                } else {
                    // Legacy teams retain the selected provider's default model.
                    let model = crate::adapters::default_model_for_provider(&w.provider);
                    let endpoint =
                        resolve_local_endpoint_url(&resolved_c, &env_vars_c, &w.provider, &model)
                            .await;
                    let access = crate::adapters::launch_access(
                        &db_c,
                        &settings_c,
                        Some(&pid_c),
                        project_root_c.as_deref(),
                        &w.provider,
                        &model,
                        &shield_c,
                    );
                    let prompt = format!(
                        "Worker {} owning `{}` in `{}`: {}",
                        w.name, w.folder, wt_label, goal_c
                    );
                    (
                        model, endpoint, access, shield_c, prompt, effort_c, env_vars_c,
                    )
                };
            if *cancel_c.borrow() {
                return blocked("Stopped before launching the provider.".into());
            }
            let (ev_tx, mut ev_rx) = mpsc::channel::<StreamEvent>(64);
            let req = StreamRunRequest {
                base: AdapterRunRequest {
                    provider: w.provider.clone(),
                    model,
                    effort: effort_c,
                    gear: "VectoHive".to_string(),
                    shield_mode: shield_c,
                    prompt,
                    cwd: wt_dir.clone(),
                    connections,
                    env_vars: env_vars_c,
                },
                session_id: None,
                state_dir: state_dir_c,
                local_endpoint_url,
                system_prompt: None,
                thread_id: None,
            };
            let masker_stream = masker_c.clone();
            let cancel_stream = cancel_c.clone();
            let stream_h = tokio::spawn(async move {
                run_prompt_stream(req, masker_stream, ev_tx, cancel_stream).await;
            });

            let step = format!("worker-{index}");
            let mut usage = crate::quota::CallUsage::begin(&db_c, &run_id_c, &step, &w.provider);
            let mut out_text = String::new();
            let mut provider_error = None;
            let mut finished = false;
            let mut logged_tools = 0;
            while let Some(ev) = ev_rx.recv().await {
                usage.observe(&ev);
                if *cancel_c.borrow() {
                    break;
                }
                match ev {
                    StreamEvent::Delta(d) => out_text.push_str(&d),
                    StreamEvent::Thinking(_) => {}
                    StreamEvent::Tool { name, .. } if logged_tools < 16 => {
                        if let Some(f) = &fleet_c {
                            f.tool_update(index, &masker_c.mask(&name));
                        }
                        logged_tools += 1;
                    }
                    StreamEvent::Done { final_text, .. } => {
                        finished = true;
                        if out_text.is_empty() {
                            out_text = final_text;
                        }
                    }
                    StreamEvent::Error(error) => provider_error = Some(error),
                    StreamEvent::RateLimit(parsed) => {
                        crate::quota::merge_and_save_quota(
                            &db_c,
                            "claude",
                            "Claude",
                            parsed,
                            "From live Claude run",
                        );
                    }
                    _ => {}
                }
            }
            drop(ev_rx);
            let stream_exited = stream_h.await.is_ok();
            let tokens = usage.finish();
            crate::verification::evaluate(
                &db_c,
                &run_id_c,
                Some(&w.name),
                &wt_label,
                &wt_dir,
                check_base.as_deref(),
                &masker_c,
            )
            .await;
            if *cancel_c.borrow() {
                return (
                    WorkerTraceEvent {
                        git_evidence: None,
                        worker: w.name,
                        provider: w.provider,
                        model: None,
                        effort: None,
                        worktree: wt_label,
                        status: "canceled".to_string(),
                        summary: "Canceled".to_string(),
                    },
                    tokens,
                );
            }
            let (status, evidence, git_evidence) = if let Some(error) = provider_error {
                (
                    "failed",
                    masker_c.mask(&format!("Provider failed: {error}")),
                    None,
                )
            } else if !finished || !stream_exited {
                (
                    "failed",
                    "The provider stopped without reporting completion.".into(),
                    None,
                )
            } else {
                let observation =
                    evidence::check_candidate(&wt_dir, check_base.as_deref(), &masker_c).await;
                let status = if observation.status == CheckStatus::Passed
                    || (fleet_c.is_some() && observation.status == CheckStatus::Incomplete)
                {
                    "completed"
                } else {
                    "failed"
                };
                (status, observation.summary.clone(), Some(observation))
            };
            let summary: String = masker_c
                .mask(&out_text)
                .chars()
                .take(if fleet_c.is_some() { 1300 } else { 180 })
                .collect();
            let summary = if summary.is_empty() {
                evidence
            } else {
                format!("{evidence}\n{summary}")
            };
            if let Ok(post) = create_hive_post(
                &db_c,
                &pid_c,
                &tid_c,
                &w.name,
                &format!("`{}` — {summary}", w.folder),
            ) {
                emit_event(&events_c, json!({ "type": "hive.post", "post": post }));
            }
            if fleet_c.is_none() {
                emit_event(&events_c, json!({
                    "type": "run.worker",
                    "runId": run_id_c,
                    "threadId": tid_c,
                    "worker": w.name,
                    "provider": w.provider,
                    "worktree": wt_label,
                    "status": status,
                    "summary": summary
                }));
            }
            (
                WorkerTraceEvent {
                    git_evidence,
                    worker: w.name,
                    provider: w.provider,
                    model: None,
                    effort: None,
                    worktree: wt_label,
                    status: status.to_string(),
                    summary,
                },
                tokens,
            )
        });
    }

    let mut trees = HashMap::new();
    let mut tokens_est = 0i64;
    while let Some(res) = join_set.join_next().await {
        if res.is_err()
            && let Some(f) = &fleet
        {
            f.stop_all();
        }
        if let Ok((mut ev, tokens)) = res
            && let Some((index, slot)) = workers
                .iter_mut()
                .enumerate()
                .find(|(_, row)| row.worktree == ev.worktree)
        {
            if let Some(f) = &fleet {
                if ev.status == "completed" {
                    let path =
                        p.db.data_dir
                            .join("worktrees")
                            .join(&p.project_id)
                            .join(&ev.worktree);
                    match f.check_scope(index, &path) {
                        Ok(tree) => {
                            trees.insert(ev.worktree.clone(), tree);
                        }
                        Err(reason) => {
                            ev.status = "blocked".into();
                            ev.summary = reason;
                        }
                    }
                }
                f.finish(&mut ev);
                let _=p.events_tx.send(json!({"type":"run.worker","runId":run_id,"threadId":p.thread_id,
                    "worker":ev.worker,"provider":ev.provider,"worktree":ev.worktree,"status":ev.status,"summary":ev.summary}));
            }
            tokens_est = tokens_est.saturating_add(tokens);
            *slot = ev;
            save_run_checkpoint(&p.db, &run_id, "building", &[], &workers);
        }
    }

    let canceled = *cancel_rx.borrow();
    for worker in &mut workers {
        if worker.status == "queued" {
            worker.status = if canceled { "canceled" } else { "failed" }.into();
            worker.summary = "No completion was received from this worker.".into();
        }
    }
    let checked_count = workers
        .iter()
        .filter(|worker| worker.status == "completed")
        .count();
    let stopped = workers.iter().filter(|w| w.status == "canceled").count();
    let failed = worker_count - checked_count - stopped;
    let mut team_blocked = false;
    let mut selective_stop = false;
    let summary_text = if let Some(f) = &fleet {
        selective_stop = stopped > 0 && failed == 0 && now_ms() < f.deadline() && !canceled;
        let result = if !canceled && checked_count == worker_count {
            f.combine(&trees, &masker).await
        } else if selective_stop {
            Err("Integration was withheld. Completed copies are available for review.".into())
        } else if now_ms() >= f.deadline() {
            Err("The team time limit was reached. Inspect any saved work before retrying.".into())
        } else {
            Err(
                "Integration is blocked. Inspect the unfinished assignments before retrying."
                    .into(),
            )
        };
        // Only after the approved workers have produced a valid combined
        // candidate may the selected chat model continue in that isolated copy.
        let result = match (result, f.goal_followup()) {
            (Ok(base), Some((target, grant, copy))) => {
                let mut trace = workers.clone();
                let outcome = async {
                    let cwd = crate::git::resolve_worktree_path(
                        p.project_root.as_ref().ok_or("Missing goal project.")?,
                        Some(&copy),
                    )
                    .map_err(|_| "Missing combined copy.")?;
                    let lead = ThreadRunParams {
                        director: None,
                        db: p.db.clone(),
                        settings: p.settings.clone(),
                        vault: p.vault.clone(),
                        registry: p.registry.clone(),
                        events_tx: p.events_tx.clone(),
                        project_id: p.project_id.clone(),
                        project_root: p.project_root.clone(),
                        thread_id: p.thread_id.clone(),
                        worktree: f.goal_worktree().into(),
                        gear: "VectoHive".into(),
                        provider: target.provider,
                        model: target.model,
                        effort: f.effort().into(),
                        executor_model: String::new(),
                        executor_effort: String::new(),
                        shield_mode: f.goal_shield().into(),
                        prompt: format!(
                            "{}\nWork only on the combined copy within these approved paths: {}.",
                            p.goal, grant["scopes"]
                        ),
                        token_budget: 0,
                        simulate_tokens: 0,
                        user_message: None,
                        handoff: None,
                        routing: None,
                        auto_drain_depth: 0,
                    };
                    let review = director::run_goal(
                        &lead,
                        &run_id,
                        &cwd,
                        cancel_rx.clone(),
                        &grant,
                        (&mut trace, &[], &mut tokens_est),
                    )
                    .await;
                    crate::verification::evaluate(
                        &p.db,
                        &run_id,
                        None,
                        &copy,
                        &cwd,
                        Some(f.source().1),
                        &masker,
                    )
                    .await;
                    let (outcome, detail) = review?;
                    if let Err(error) = p.db.with(|c| {
                        Ok(c.execute(
                            "UPDATE work_goals SET outcome=?1 WHERE run_id=?2",
                            params![outcome, run_id],
                        )?)
                    }) {
                        tracing::warn!(%error, run_id = %run_id, "Could not save team goal outcome.");
                    }
                    if !outcome.starts_with("Project checks passed.") || f.stopped() {
                        return Err(format!("{copy} · {outcome}\n{detail}"));
                    }
                    Ok::<String, String>(format!("{base}\n{outcome}\n{detail}"))
                }
                .await;
                workers = trace;
                outcome
            }
            (result, _) => result,
        };
        team_blocked = result.is_err();
        let message = result.unwrap_or_else(|m| m);
        f.save_integration(!team_blocked, &message);
        format!(
            "{checked_count} of {worker_count} assignments completed. {stopped} stopped, {failed} failed or blocked. {message}"
        )
    } else {
        format!(
            "{checked_count} of {worker_count} worker slices finished and passed their tracked Git diff checks. Project tests and integrated review are still separate."
        )
    };
    if let Some(w) = watchdog {
        w.abort();
    }
    let now = now_ms();
    let elapsed_ms = (now - started_ms).max(1);
    let canceled = *cancel_rx.borrow();
    let review_bucket = if checked_count == worker_count && !team_blocked {
        "Active"
    } else {
        "Needs OK"
    };
    let final_msg_id =
        (!p.thread_id.is_empty()).then(|| format!("msg_{}", uuid::Uuid::new_v4().simple()));
    let worker_json = json!(workers).to_string();
    let saved = p.db.with(|c| {
        let tx = c.unchecked_transaction()?;
        for lease_id in &lease_ids {
            tx.execute("UPDATE folder_leases SET active = 0, released_at = ?1 WHERE id = ?2 AND active = 1",
                params![now, lease_id])?;
        }
        let changed = tx.execute(
            "UPDATE runs SET status = CASE WHEN ?10 THEN 'canceled' WHEN ?9 THEN 'error' ELSE 'completed' END, output_text = ?1, worker_events_json = ?2,
                tokens_estimate = ?8, elapsed_ms = ?3, final_message_id = ?4, finished_at = ?5,
                checkpoint_at = ?5, checkpoint_stage = 'checking'
             WHERE id = ?6 AND status = 'running' AND ?7 = 0
               AND (thread_id = '' OR EXISTS (SELECT 1 FROM threads WHERE id = runs.thread_id))",
            params![summary_text, worker_json, elapsed_ms, final_msg_id, now, run_id, canceled, tokens_est,team_blocked,selective_stop],
        )?;
        if changed == 0 {
            tx.execute(
                "UPDATE runs SET status = 'canceled', worker_events_json = ?1, elapsed_ms = ?2, finished_at = ?3
                 WHERE id = ?4 AND status IN ('running','canceled')",
                params![worker_json, elapsed_ms, now, run_id],
            )?;
        } else if let Some(msg_id) = &final_msg_id {
            tx.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at, context_key)
                 VALUES (?1, ?2, 'assistant', 'coordinator', ?3, 'chat', ?4, ?6, ?5, ?7)",
                params![msg_id, p.thread_id, summary_text, json!({ "runId": run_id, "gear": "VectoHive" }).to_string(), now,
                    context::estimate(&summary_text), team_context],
            )?;
            tx.execute("UPDATE threads SET tokens_used = tokens_used + ?1 WHERE id = ?2",
                params![context::estimate(&summary_text), p.thread_id])?;
        }
        for (id,index) in &triage_ids {
            let row=&workers[*index];
            let own=format!("{} · {}",row.status,row.summary);
            let (bucket, note) = if fleet.is_some() {
                (if row.status=="completed" {"Review"} else {"Needs OK"},own.as_str())
            } else if changed == 0 { ("Active", "Team run canceled.") }
                else { (review_bucket, summary_text.as_str()) };
            tx.execute(
                "UPDATE triage_items SET status = ?1, summary = ?2, updated_at = ?3 WHERE id = ?4 AND decision = 'pending'",
                params![bucket, note, now, id],
            )?;
        }
        tx.execute(
            "UPDATE threads SET status = 'idle', updated_at = ?1 WHERE id = ?2 AND status = 'running'
             AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?2 AND status = 'running')",
            params![now, p.thread_id],
        )?;
        tx.commit()?;
        Ok(changed > 0)
    });
    p.registry.unregister(&run_id);
    match saved {
        Err(error) => {
            tracing::error!(%error, "Could not save the team outcome.");
            return;
        }
        Ok(false) => {
            emit_event(&p.events_tx, json!({
                "type": "run.canceled", "runId": run_id, "threadId": p.thread_id
            }));
            return;
        }
        Ok(true) => {}
    }
    emit_event(&p.events_tx, json!({ "type": "triage.updated", "projectId": p.project_id }));
    if final_msg_id.is_some()
        && let Ok(chat) = context::current(&p.db, &p.thread_id)
    {
        if let Err(error) = context::maybe_compact(
            &p.db,
            &p.thread_id,
            Some(&p.project_id),
            p.project_root.as_deref(),
            &chat.worktree,
            &resolved.effective,
            chat.tokens,
            crate::adapters::model_budget_for(&chat.provider, &chat.model).tokens,
            &p.events_tx,
            &masker,
        ) {
            tracing::warn!(%error, thread_id = %p.thread_id, "Could not auto-compact thread after team run.");
        }
    }
    if let Ok(post) = create_hive_post(
        &p.db,
        &p.project_id,
        &p.thread_id,
        "local-checks",
        &summary_text,
    ) {
        emit_event(&p.events_tx, json!({ "type": "hive.post", "post": post }));
    }
    emit_event(&p.events_tx, json!({
        "type": if selective_stop{"run.canceled"}else if team_blocked{"run.error"}else{"run.completed"},
        "runId": run_id,
        "threadId": p.thread_id,
        "message": summary_text,
        "messageId": final_msg_id,
        "tokensEstimate": tokens_est,
        "elapsedMs": elapsed_ms
    }));
    emit_event(&p.events_tx, json!({
        "type": "quota.updated"
    }));
}
