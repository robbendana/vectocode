//! A reviewed Path turn pauses between planning and execution. No approval
//! survives cancellation, a restart or a change in the approved inputs.
use super::*;
use crate::routing::Target;
use sha2::{Digest, Sha256};
use tokio::sync::oneshot;

const TTL_MS: i64 = 10 * 60_000;
const STALE: &str =
    "This plan is no longer current. Review the updated task and request a new plan.";
pub(super) struct Pending {
    thread: String,
    plan: String,
    token: String,
    expires: i64,
    tx: Option<oneshot::Sender<()>>,
}

pub(super) fn binding(
    p: &ThreadRunParams,
    cwd: &std::path::Path,
) -> Result<(String, crate::connector_grants::Access), String> {
    binding_for(p, cwd, true)
}

pub(super) fn binding_for(
    p: &ThreadRunParams,
    cwd: &Path,
    include_revision: bool,
) -> Result<(String, crate::connector_grants::Access), String> {
    let settings = p
        .settings
        .resolve(Some(&p.project_id), p.project_root.as_deref());
    let context=p.db.with(|c|Ok(c.query_row(
        "SELECT t.model,t.provider,t.effort,t.mode,t.shield_mode,t.worktree_path,COALESCE(p.path,''),t.executor_model,t.executor_effort
         FROM threads t LEFT JOIN projects p ON p.id=t.project_id WHERE t.id=?1 AND t.project_id=?2
         AND t.archived=0 AND (t.project_id='default' OR p.archived=0)",
        params![p.thread_id,p.project_id],|r|Ok(json!([r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
            r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,
            r.get::<_,String>(7)?,r.get::<_,String>(8)?]))
    ).optional()?)).map_err(|_|STALE)?.ok_or(STALE)?;
    if context[5]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
        != p.worktree
        || p.project_root
            .as_ref()
            .is_some_and(|root| context[6].as_str().map(Path::new) != Some(root))
        || context[4] != p.shield_mode
        || (settings.effective["shieldMode"] == "Plan" && p.shield_mode != "Plan")
        || (settings.effective["shieldMode"] == "Guarded"
            && !matches!(p.shield_mode.as_str(), "Guarded" | "Plan"))
        || (settings
            .provenance
            .get("model")
            .is_some_and(|v| matches!(v.as_str(), "managed" | "cli"))
            && settings.effective["model"] != p.model)
    {
        return Err(STALE.into());
    }
    let revision = if include_revision {
        evidence::review_fingerprint(cwd)
    } else {
        evidence::checkout_key(cwd)
    }
    .ok_or(STALE)?;
    let (exec_provider, exec_model) = if let Some((ep, em, _)) = resolved_executor(p) {
        (ep, em)
    } else {
        (p.provider.clone(), p.model.clone())
    };
    let access = crate::adapters::launch_access(
        &p.db,
        &p.settings,
        Some(&p.project_id),
        p.project_root.as_deref(),
        &exec_provider,
        &exec_model,
        &p.shield_mode,
    )?;
    let values = json!([
        context,
        revision,
        settings.effective,
        settings.provenance,
        access.inherit_cli,
        access.enabled_native,
        access.disabled_native,
        access.native_servers,
        access.servers
    ]);
    Ok((format!("{:x}", Sha256::digest(values.to_string())), access))
}

pub(super) async fn eligible(
    provider: &str,
    model: &str,
    endpoint: &Option<String>,
) -> Result<(), String> {
    let t = Target {
        provider: provider.into(),
        model: model.into(),
    };
    let snapshot = if provider == "local" {
        crate::adapters::ProvidersSnapshot {
            providers: vec![],
            local_endpoints: crate::adapters::detect_local_endpoints().await,
        }
    } else {
        tokio::task::spawn_blocking(crate::adapters::list_providers)
            .await
            .map_err(|_| STALE)?
    };
    let current = crate::fleet::resolve_target(&snapshot, &t, false)?;
    if provider == "local" && &current != endpoint {
        return Err(STALE.into());
    }
    Ok(())
}

impl RunRegistry {
    pub fn plan_status(&self, db: &Db, thread: &str, run: &str) -> OrchResult<Value> {
        let running = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT status FROM runs WHERE id=?1 AND thread_id=?2 AND gear='VectoFlow'",
                    params![run, thread],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
            })?
            .ok_or_else(|| OrchError::Invalid("The plan was not found in this chat.".into()))?
            == "running";
        let pending = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = pending.get(run).filter(|p| p.thread == thread) {
            let open = running && p.tx.is_some() && p.expires > now_ms();
            let status = if open {
                "awaiting_approval"
            } else if running && p.tx.is_none() {
                "approved"
            } else {
                "stopped"
            };
            Ok(
                json!({"status":status,"plan":p.plan,"approvalId":open.then_some(&p.token),"expiresAtMs":open.then_some(p.expires)}),
            )
        } else {
            Ok(
                json!({"status":if running{"planning"}else{"stopped"},"plan":"","approvalId":null,"expiresAtMs":null}),
            )
        }
    }
    pub fn approve_plan(&self, thread: &str, run: &str, token: &str) -> OrchResult<()> {
        let mut plans = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        plans
            .get_mut(run)
            .filter(|p| p.thread == thread && p.expires > now_ms() && p.token == token)
            .and_then(|p| p.tx.take())
            .ok_or_else(|| OrchError::Conflict(STALE.into()))?
            .send(())
            .map_err(|()| OrchError::Conflict(STALE.into()))
    }
    pub(super) async fn review_plan(
        &self,
        p: &ThreadRunParams,
        run: &str,
        summary: &str,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<(), String> {
        if summary.trim().is_empty() {
            return Err("The planner returned no steps. Execution stayed paused.".into());
        }
        let (tx, rx) = oneshot::channel();
        let pending = Pending {
            thread: p.thread_id.clone(),
            plan: summary.to_owned(),
            token: uuid::Uuid::new_v4().to_string(),
            expires: now_ms() + TTL_MS,
            tx: Some(tx),
        };
        self.plans
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(run.to_string(), pending);
        super::emit_event(
            &p.events_tx,
            json!({"type":"run.plan_ready","threadId":p.thread_id,"runId":run}),
        );
        if *cancel.borrow() {
            return Err("Stopped before execution.".into());
        }
        tokio::select! {
            _=cancel.changed()=>Err("Stopped before execution.".into()),
            result=tokio::time::timeout(std::time::Duration::from_millis(TTL_MS as u64),rx)=>match result{
                Ok(Ok(()))=>Ok(()),
                _=>Err("The plan expired. No executor was launched.".into()),
            }
        }
    }
}
