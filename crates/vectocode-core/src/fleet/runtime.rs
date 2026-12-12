use super::*;
use crate::db::{DbError, DbResult};
use crate::orchestrator::WorkerTraceEvent;
use crate::vault::SecretMasker;
use rusqlite::Connection;
use tokio::sync::watch;

pub(crate) struct Dispatch {
    pub(super) plan: Preview,
    pub(super) db: Db,
    pub(super) settings: SettingsStore,
    workers: Mutex<Vec<Value>>,
    stops: Vec<watch::Sender<bool>>,
    started: i64,
}

pub(crate) struct Launch {
    pub model: String,
    pub shield: String,
    pub prompt: String,
    pub endpoint: Option<String>,
    pub access: Access,
}

fn setup(c: &Connection) -> DbResult<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS fleet_runs (
        run_id TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,
        details TEXT NOT NULL, reviewer_endpoint TEXT, review_deadline INTEGER NOT NULL
    )",
    )?;
    Ok(())
}

pub fn detail(db: &Db, id: &str) -> OrchResult<Option<Value>> {
    if !id.starts_with("run_fleet_") {
        return Ok(None);
    }
    Ok(db.with(|c|{
        setup(c)?;
        let row=c.query_row("SELECT f.details,r.status,r.output_text FROM fleet_runs f JOIN runs r ON r.id=f.run_id WHERE f.run_id=?1",
            [id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?))).optional()?;
        let Some((details,status,summary))=row else {return Ok(None);};
        let mut data:Value=serde_json::from_str(&details).map_err(|_|DbError::Other("This team's record is unavailable.".into()))?;
        data["status"]=json!(status);
        data["summary"]=json!(summary);
        if status!="running" && let Some(list)=data["workers"].as_array_mut() {
            for w in list.iter_mut().filter(|w|w["status"]=="queued"||w["status"]=="running"){
                w["status"]=json!(if status=="canceled"{"canceled"}else{"blocked"});
                w["summary"]=json!("Execution stopped before a result was recorded. Inspect this working copy.");
            }
        }
        Ok(Some(data))
    })?)
}

pub async fn check_review(db: &Db, id: &str, target: &Target) -> Result<Option<String>, String> {
    let Some(data) = detail(db, id).map_err(|_| CHANGED)? else {
        return Err(CHANGED.into());
    };
    if data["status"] != "completed"
        || data["integrationStatus"] != "ready"
        || data["reviewer"] != json!(target)
        || data["workers"].as_array().is_none_or(|workers| {
            workers.iter().any(|w| {
                serde_json::from_value::<Target>(w["selected"].clone())
                    .ok()
                    .is_none_or(|t| same_model(&t, target))
            })
        })
    {
        return Err("This model cannot independently review this candidate.".into());
    }
    let snapshot = catalog(target.provider == "local", target.provider != "local").await;
    let endpoint = resolve_target(&snapshot, target, data["localOnly"] == true)?;
    let (saved, deadline) = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT reviewer_endpoint,review_deadline FROM fleet_runs WHERE run_id=?1",
                [id],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, i64>(1)?)),
            )?)
        })
        .map_err(|_| CHANGED)?;
    if saved != endpoint || now_ms() >= deadline {
        return Err("The approval has expired or the reviewer endpoint changed.".into());
    }
    db.with(|c| Ok(routing::fleet_capacity(c, target, None)))
        .map_err(|_| CHANGED)??;
    Ok(endpoint)
}

/// Reserve the call once at dispatch. Failed or interrupted attempts still use
/// an allowance, even if the provider never reports token usage.
pub fn reserve_review(db: &Db, id: &str) -> Result<(), String> {
    let updated=db.with(|c|Ok(c.execute(
        "UPDATE fleet_runs SET details=json_set(details,'$.reviewCalls',
             max(coalesce(json_extract(details,'$.reviewCalls'),0),
                 (SELECT count(*) FROM run_token_usage WHERE run_id=?1 AND step GLOB 'review-*'))+1)
         WHERE run_id=?1 AND review_deadline>?2
             AND json_extract(details,'$.independentReview')=1 AND json_extract(details,'$.integrationStatus')='ready'
             AND EXISTS(SELECT 1 FROM runs WHERE id=?1 AND status='completed')
             AND json_array_length(details,'$.workers')+
                 max(coalesce(json_extract(details,'$.reviewCalls'),0),
                    (SELECT count(*) FROM run_token_usage WHERE run_id=?1 AND step GLOB 'review-*'))<json_extract(details,'$.maxCalls')",
        params![id,now_ms()])?)).map_err(|_|CHANGED)?;
    if updated != 1 {
        return Err("No approved review calls remain or this team's deadline passed. Review the job budget.".into());
    }
    Ok(())
}

impl Dispatch {
    pub(super) fn new(plan: Preview, db: Db, settings: SettingsStore) -> Self {
        let workers = plan
            .workers
            .iter()
            .map(|a| {
                let mut row = json!(a);
                row["provider"] = row["selected"]["provider"].clone();
                row["model"] = row["selected"]["model"].clone();
                row["status"] = json!("queued");
                row["summary"] = json!("Waiting for dependencies and capacity.");
                row
            })
            .collect();
        let stops = plan
            .workers
            .iter()
            .map(|_| watch::channel(false).0)
            .collect();
        Self {
            plan,
            db,
            settings,
            workers: Mutex::new(workers),
            stops,
            started: now_ms(),
        }
    }
    pub(crate) fn id(&self) -> &str {
        &self.plan.run_id
    }
    pub(crate) fn parallel(&self) -> usize {
        self.plan.max_parallel as usize
    }
    pub(crate) fn effort(&self) -> &str {
        &self.plan.effort
    }
    pub(crate) fn label(&self, index: usize) -> String {
        self.plan.workers[index].worktree.clone()
    }
    pub(crate) fn source(&self) -> (&Path, &str) {
        (&self.plan.binding.source, &self.plan.base_commit)
    }
    pub(crate) fn deadline(&self) -> i64 {
        self.started + i64::from(self.plan.max_minutes) * 60_000
    }
    pub(crate) fn receiver(&self, i: usize) -> watch::Receiver<bool> {
        self.stops[i].subscribe()
    }
    pub(crate) fn initial(&self, masker: &SecretMasker) -> Value {
        let mut data = json!(self.plan);
        data["id"] = json!(self.id());
        data["status"] = json!("running");
        data["integrationStatus"] = json!("waiting");
        data["approvalId"] = Value::Null;
        data["expiresAtMs"] = Value::Null;
        data["deadlineAtMs"] = json!(self.deadline());
        data["workers"] = json!(*self.workers.lock().unwrap_or_else(|e| e.into_inner()));
        redact(data, masker)
    }
    pub(crate) fn record(&self, c: &Connection, masker: &SecretMasker) -> DbResult<()> {
        setup(c)?;
        let clean = self.initial(masker);
        let endpoint = self
            .plan
            .reviewer
            .as_ref()
            .and_then(|t| self.plan.models.iter().find(|m| &m.target == t))
            .and_then(|m| m.endpoint.as_ref());
        c.execute("INSERT INTO fleet_runs(run_id,details,reviewer_endpoint,review_deadline) VALUES(?1,?2,?3,?4)",
            params![self.id(),clean.to_string(),endpoint,self.deadline()])?;
        Ok(())
    }
    pub(crate) fn reserve(&self, c: &Connection) -> Result<(), String> {
        let p = &self.plan;
        if p.expires_at_ms.is_none_or(|e| e <= now_ms())
            || p.workers.len() + usize::from(p.independent_review) > p.max_calls as usize
        {
            return Err("The approval expired or its call allowance is insufficient.".into());
        }
        if c.query_row(
            "SELECT EXISTS(SELECT 1 FROM runs WHERE status='running' AND checkout_key=?1)",
            [&p.binding.key],
            |r| r.get::<_, bool>(0),
        )
        .unwrap_or(true)
        {
            return Err("This checkout is already in use.".into());
        }
        if !c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM threads t JOIN projects p ON t.project_id=p.id
            WHERE t.id=?1 AND p.id=?2 AND p.path=?3 AND t.archived=0 AND p.archived=0
            AND COALESCE(NULLIF(t.worktree_path,''),'main')=?4)",
                params![
                    p.thread_id,
                    p.project_id,
                    p.binding.root.to_string_lossy(),
                    p.worktree
                ],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(false)
        {
            return Err(CHANGED.into());
        }
        for t in p
            .workers
            .iter()
            .filter_map(|a| a.selected.as_ref())
            .chain(p.reviewer.iter())
        {
            routing::fleet_capacity(c, t, None)?;
        }
        Ok(())
    }
    pub(crate) fn request_review(&self) -> Result<(), String> {
        if let Some(reviewer) = &self.plan.reviewer {
            crate::verification::request_review(&self.db, self.id(), Some(reviewer))?;
        }
        Ok(())
    }
    pub(crate) fn checkout_key(&self) -> &str {
        &self.plan.binding.key
    }
    pub(crate) fn stop(&self, id: &str, project: &str, thread: &str) -> OrchResult<()> {
        if project != self.plan.project_id || thread != self.plan.thread_id {
            return Err(conflict(CHANGED));
        }
        let index = self
            .plan
            .workers
            .iter()
            .position(|a| a.worker.id == id)
            .ok_or_else(|| conflict("Unknown assignment."))?;
        let rows = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        if !matches!(rows[index]["status"].as_str(), Some("queued" | "running"))
            || self.stops[index].send_replace(true)
        {
            return Err(conflict("This worker has already stopped or finished."));
        }
        Ok(())
    }
    pub(crate) fn stop_all(&self) {
        for stop in &self.stops {
            stop.send_replace(true);
        }
    }
    pub(crate) fn stopped(&self) -> bool {
        self.stops.iter().any(|stop| *stop.borrow()) || now_ms() >= self.deadline()
    }
    pub(crate) async fn wait(&self, index: usize) -> Result<(), String> {
        let deps = &self.plan.workers[index].worker.depends_on;
        loop {
            if *self.stops[index].borrow() {
                return Err("Assignment stopped.".into());
            }
            if now_ms() >= self.deadline() {
                return Err("The team time limit has been reached.".into());
            }
            {
                let rows = self.workers.lock().unwrap_or_else(|e| e.into_inner());
                let mut pending = false;
                for dep in deps {
                    let row = rows.iter().find(|w| w["id"] == *dep).ok_or(CHANGED)?;
                    match row["status"].as_str() {
                        Some("completed") => {}
                        Some("queued" | "running") => pending = true,
                        Some("canceled") => {
                            self.stops[index].send_replace(true);
                            return Err(format!("Dependency {dep} stopped."));
                        }
                        _ => {
                            return Err(format!(
                                "Waiting for a successful result from assignment {dep}."
                            ));
                        }
                    }
                }
                if !pending {
                    return Ok(());
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    }
    fn status(
        &self,
        rows: &mut [Value],
        index: usize,
        status: &str,
        summary: &str,
    ) -> Result<(), String> {
        rows[index]["status"] = json!(status);
        rows[index]["summary"] = json!(summary);
        self.db
            .with(|c| {
                let changed = c.execute(
                    "UPDATE fleet_runs SET details=json_set(details,?1,?2,?3,?4) WHERE run_id=?5",
                    params![
                        format!("$.workers[{index}].status"),
                        status,
                        format!("$.workers[{index}].summary"),
                        summary,
                        self.id()
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Other("The team record has changed.".into()));
                }
                Ok(())
            })
            .map_err(|_| "Unable to save the worker state.".to_string())
    }
    pub(crate) fn finish(&self, event: &mut WorkerTraceEvent) {
        if let Some(i) = self
            .plan
            .workers
            .iter()
            .position(|a| a.worktree == event.worktree)
        {
            let mut rows = self.workers.lock().unwrap_or_else(|e| e.into_inner());
            if *self.stops[i].borrow() && event.status != "failed" {
                event.status = "canceled".into();
                event.summary = "Stopped. Inspect any work already saved in this copy.".into();
            }
            let saved = self.status(&mut rows, i, &event.status, &event.summary);
            if saved.is_err()
                || (self.plan.stop_on_blocker
                    && matches!(event.status.as_str(), "blocked" | "failed"))
            {
                self.stop_all();
            }
        }
    }
    pub(crate) async fn prepare(&self, i: usize, cwd: &Path) -> Result<Launch, String> {
        let a = &self.plan.workers[i];
        let w = &a.worker;
        let target = a.selected.as_ref().ok_or(CHANGED)?;
        let snapshot = catalog(target.provider == "local", target.provider != "local").await;
        if resolve_target(&snapshot, target, self.plan.local_only)? != a.endpoint {
            return Err(CHANGED.into());
        }
        let b = binding(
            &self.db,
            &self.settings,
            &self.plan.project_id,
            &self.plan.thread_id,
        )
        .map_err(|_| CHANGED)?;
        if b != self.plan.binding
            || git::resolve_worktree_path(&b.root, Some(&a.worktree))
                .as_deref()
                .ok()
                != Some(cwd)
            || evidence::head_commit(cwd).as_ref() != Some(&b.head)
            || run_git(cwd, &["symbolic-ref", "--short", "HEAD"])
                .map_err(|_| CHANGED)?
                .trim()
                != format!("worktree/{}", a.worktree)
            || !run_git(cwd, &["status", "--porcelain", "--untracked-files=all"])
                .map_err(|_| CHANGED)?
                .is_empty()
        {
            return Err(
                "The source or queued working copy changed. Review it before continuing.".into(),
            );
        }
        let access = grant(
            &self.db,
            &self.settings,
            &self.plan.project_id,
            &b,
            w,
            target,
        )?;
        if access_digest(&access) != a.grants {
            return Err(
                "Connector permissions changed while this worker waited. Review the team again."
                    .into(),
            );
        }
        self.db
            .with(|c| {
                if !c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM runs WHERE id=?1 AND status='running')",
                    [self.id()],
                    |r| r.get::<_, bool>(0),
                )? {
                    return Ok(Err(CHANGED.into()));
                }
                Ok(routing::fleet_capacity(c, target, Some(self.id())))
            })
            .map_err(|_| CHANGED)??;
        if now_ms() >= self.deadline() || *self.stops[i].borrow() {
            return Err("Worker stopped before dispatch.".into());
        }
        let limit = if w.read_only {
            "Read-only assignment. Do not change files or use external tools."
        } else {
            "Only change files within the assigned path. Preserve other work."
        };
        let prompt = format!(
            "Team goal: {}\nRole: {}. Responsible owner: {}.\nAssigned path: {}. {}\nTask: {}\nAcceptance check: {}\nDo not publish, delegate, switch branches or increase access. Report missing inputs or permissions.",
            self.plan.goal, w.role, w.name, w.folder, limit, w.task, w.check
        );
        let mut rows = self.workers.lock().unwrap_or_else(|e| e.into_inner());
        if *self.stops[i].borrow() {
            return Err("This worker was stopped before launch.".into());
        }
        self.status(
            &mut rows,
            i,
            "running",
            "Working on the approved assignment.",
        )?;
        Ok(Launch {
            model: target.model.clone(),
            shield: if w.read_only { "Plan".into() } else { b.shield },
            prompt,
            access,
            endpoint: a.endpoint.clone(),
        })
    }
}

fn redact(value: Value, masker: &SecretMasker) -> Value {
    match value {
        Value::String(s) => Value::String(masker.mask(&s)),
        Value::Array(rows) => Value::Array(rows.into_iter().map(|v| redact(v, masker)).collect()),
        Value::Object(rows) => Value::Object(
            rows.into_iter()
                .map(|(k, v)| (k, redact(v, masker)))
                .collect(),
        ),
        v => v,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn review_retry_cannot_exceed_call_budget_even_if_usage_is_missing() {
        let db = Db::open_in_memory(Path::new(".")).unwrap();
        let id = "run_fleet_fixture";
        db.with(|c|{
            setup(c)?;
            c.execute("INSERT INTO runs(id,thread_id,started_at,status) VALUES(?1,'fixture',0,'completed')",[id])?;
            let data=json!({"independentReview":true,"integrationStatus":"ready","workers":[{},{}],"maxCalls":3});
            c.execute("INSERT INTO fleet_runs(run_id,details,review_deadline) VALUES(?1,?2,?3)",params![id,data.to_string(),now_ms()+60000])?;
            Ok(())
        }).unwrap();
        let granted = std::thread::scope(|s| {
            let jobs = (0..4)
                .map(|_| s.spawn(|| reserve_review(&db, id)))
                .collect::<Vec<_>>();
            jobs.into_iter()
                .map(|h| h.join().unwrap())
                .filter(Result::is_ok)
                .count()
        });
        assert_eq!(granted, 1);
        assert!(reserve_review(&db, id).is_err());
    }
}
