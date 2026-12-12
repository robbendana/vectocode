//! Context for a new turn after an interrupted local run. No original prompt
//! is executed automatically and no provider's native session ID is transferred.
use crate::db::{Db, DbResult};
use crate::evidence::GitEvidence;
use crate::orchestrator::{ToolTraceEvent, WorkerTraceEvent};
use crate::vault::SecretMasker;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

pub struct PriorRun {
    pub provider: String,
    pub status: String,
    pub output: String,
    pub worktree: Option<String>,
    pub check: Option<GitEvidence>,
    pub checkout_key: Option<String>,
    pub base_commit: Option<String>,
    pub stage: Option<String>,
    pub request: Option<String>,
    provider_pid: Option<u32>,
    workers: Vec<WorkerTraceEvent>,
    tools: Vec<ToolTraceEvent>,
}

impl PriorRun {
    pub fn load(db: &Db, project: &str, thread: &str, id: &str) -> DbResult<Option<Self>> {
        db.with(|c| {
            Ok(c.query_row(
                "SELECT r.provider, r.status, r.output_text, r.worktree_label, r.git_evidence_json,
                        r.checkout_key, r.base_commit, r.checkpoint_stage, m.content,
                        r.provider_pid, r.worker_events_json, r.tool_events_json
                 FROM runs r LEFT JOIN messages m ON m.id = r.request_message_id
                    AND m.thread_id = r.thread_id AND m.role = 'user'
                 WHERE r.id = ?1 AND r.thread_id = ?2 AND r.project_id = ?3",
                params![id, thread, project],
                |row| {
                    Ok(Self {
                        provider: row.get(0)?,
                        status: row.get(1)?,
                        output: row.get(2)?,
                        worktree: row.get(3)?,
                        check: row
                            .get::<_, Option<String>>(4)?
                            .and_then(|raw| serde_json::from_str(&raw).ok()),
                        checkout_key: row.get(5)?,
                        base_commit: row.get(6)?,
                        stage: row.get(7)?,
                        request: row.get(8)?,
                        provider_pid: row.get(9)?,
                        workers: serde_json::from_str(&row.get::<_, String>(10)?)
                            .unwrap_or_default(),
                        tools: serde_json::from_str(&row.get::<_, String>(11)?).unwrap_or_default(),
                    })
                },
            )
            .optional()?)
        })
    }

    pub fn process_active(&self) -> bool {
        let Some(pid) = self.provider_pid.map(sysinfo::Pid::from_u32) else {
            return false;
        };
        let mut system = sysinfo::System::new();
        system.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
        system
            .process(pid)
            .is_some_and(|p| p.status() != sysinfo::ProcessStatus::Zombie)
    }

    pub fn checkpoint(&self, masker: &SecretMasker) -> Value {
        let redact = |s: &str, n| masker.mask(s).chars().take(n).collect::<String>();
        let completed: Vec<_> = self
            .workers
            .iter()
            .filter(|w| w.status == "completed")
            .rev()
            .take(5)
            .map(|w| {
                json!({
                    "worker": redact(&w.worker, 60),
                    "summary": redact(&w.summary, 240),
                })
            })
            .collect();
        let tools: Vec<_> = self
            .tools
            .iter()
            .rev()
            .take(6)
            .map(|t| {
                json!({
                    "name": redact(&t.name, 64), "status": redact(&t.status, 24)
                })
            })
            .collect();
        json!({
            "interruptedAt": self.stage,
            "earlierRequest": redact(self.request.as_deref().unwrap_or_default(), 2600),
            "completedStages": completed,
            "recentToolStates": tools,
        })
    }
}
