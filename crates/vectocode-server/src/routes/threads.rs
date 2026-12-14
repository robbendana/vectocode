use crate::*;

// =========================================================================
// 3. Threads, Messages, Steering & Auto-Compacting
// =========================================================================

pub(crate) fn thread_row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let raw_pid: String = r.get(1)?;
    let pid_json = if raw_pid.trim().is_empty() || raw_pid == "default" {
        Value::Null
    } else {
        Value::String(raw_pid)
    };
    let plan_raw: String = r.get(12)?;
    let plan: Vec<String> = serde_json::from_str(&plan_raw).unwrap_or_default();
    let model: String = r.get(5)?;
    let context_model = r
        .get::<_, Option<String>>(17)?
        .unwrap_or_else(|| model.clone());
    let context_provider = r
        .get::<_, Option<String>>(18)?
        .unwrap_or(r.get::<_, String>(16)?);
    let budget = vectocode_core::adapters::model_budget_for(&context_provider, &context_model);
    Ok(json!({
        "id": r.get::<_, String>(0)?,
        "projectId": pid_json,
        "worktree": r.get::<_, String>(2)?,
        "title": r.get::<_, String>(3)?,
        "gear": r.get::<_, String>(4)?,
        "model": model,
        "effort": r.get::<_, String>(6)?,
        "executorModel": r.get::<_, String>(19)?,
        "executorEffort": r.get::<_, String>(20)?,
        "parentThreadId": r.get::<_, String>(21)?,
        "forkedFromMessageId": r.get::<_, String>(22)?,
        "forkLabel": r.get::<_, String>(23)?,
        "shieldMode": r.get::<_, String>(7)?,
        "pinned": r.get::<_, i64>(8)? != 0,
        "archived": r.get::<_, i64>(9)? != 0,
        "status": r.get::<_, String>(10)?,
        "tokenCount": r.get::<_, i64>(11)?,
        "tokenBudget": budget.tokens,
        "contextModel": context_model,
        "contextProvider": context_provider,
        "usageSource": "estimated",
        "budgetSource": budget.source,
        "providerContextWindow": budget.provider_window,
        "planChecklist": plan,
        "createdAt": ts_to_iso(r.get::<_, i64>(14)?),
        "updatedAt": ts_to_iso(r.get::<_, i64>(15)?),
        "provider": r.get::<_, String>(16)?
    }))
}

pub(crate) fn load_thread_json(db: &Db, thread_id: &str) -> Result<Option<Value>, ApiError> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT id, project_id, worktree_path, title, mode, model, effort, shield_mode, pinned, archived, status, tokens_used, plan_checklist_json, context_window, created_at, updated_at, provider, context_model, context_provider, executor_model, executor_effort, parent_thread_id, forked_from_message_id, fork_label
             FROM threads WHERE id = ?1",
            [thread_id],
            thread_row_to_json,
        )
        .ok())
    })
    .map_err(|e| ApiError::internal(e.to_string()))
}

pub(crate) async fn list_threads(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q
        .get("project_id")
        .map(String::as_str)
        .filter(|s| !s.is_empty());
    let archived_filter = q.get("archived").map(String::as_str);

    let threads = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, project_id, worktree_path, title, mode, model, effort, shield_mode, pinned, archived, status, tokens_used, plan_checklist_json, context_window, created_at, updated_at, provider, context_model, context_provider, executor_model, executor_effort, parent_thread_id, forked_from_message_id, fork_label
                 FROM threads ORDER BY pinned DESC, updated_at DESC",
            )?;
            let mut rows = stmt
                .query_map([], thread_row_to_json)?
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(pid) = pid {
                if pid == "default" {
                    rows.retain(|t| t["projectId"].is_null() || t["projectId"].as_str() == Some("default"));
                } else {
                    rows.retain(|t| t["projectId"].as_str() == Some(pid));
                }
            }
            if let Some(arch) = archived_filter {
                let want = arch == "true" || arch == "1";
                rows.retain(|t| t["archived"].as_bool() == Some(want));
            }
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "threads": threads })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateThreadReq {
    #[serde(default)]
    pub(crate) project_id: Option<String>,
    #[serde(default)]
    pub(crate) worktree: Option<String>,
    #[serde(default)]
    pub(crate) title: Option<String>,
    #[serde(default)]
    pub(crate) gear: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    #[serde(default)]
    pub(crate) executor_model: Option<String>,
    #[serde(default)]
    pub(crate) executor_effort: Option<String>,
    pub(crate) shield_mode: Option<String>,
}

pub(crate) async fn create_thread(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateThreadReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let root = state.project_root(Some(&pid));
    let clean_pid = if pid == "default" {
        None
    } else {
        Some(pid.as_str())
    };
    let resolved = state.settings.resolve(clean_pid, root.as_deref());

    let model = req
        .model
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            resolved.effective["model"]
                .as_str()
                .unwrap_or("claude-sonnet-4-6")
                .to_string()
        });
    let effort = req
        .effort
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            resolved.effective["effort"]
                .as_str()
                .unwrap_or("medium")
                .to_string()
        });
    let shield = req
        .shield_mode
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            resolved.effective["shieldMode"]
                .as_str()
                .unwrap_or("Balanced")
                .to_string()
        });
    let gear = match req.gear.as_deref().map(str::trim).unwrap_or("Quick") {
        "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive" => {
            req.gear.as_deref().map(str::trim).unwrap_or("Quick")
        }
        _ => "Quick",
    };

    let id = format!("thr_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("New Chat");
    let wt = req
        .worktree
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main");
    let ctx_win = model_context_window(&model);
    let provider = infer_provider_for_model(&model, None);
    let executor_model = req
        .executor_model
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let executor_effort = if executor_model.is_empty() {
        String::new()
    } else {
        req.executor_effort
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .to_string()
    };
    if let Err(msg) =
        vectocode_core::orchestrator::validate_planner_executor_pairing(gear, &model, &executor_model)
    {
        return Err(ApiError::bad_request("invalid_model_pairing", msg));
    }

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, executor_model, executor_effort, shield_mode, worktree_path, branch, status, triage_status, provider, tokens_used, context_window, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?12, ?13, ?7, ?8, ?8, 'idle', 'Active', ?11, 0, ?10, ?9, ?9)",
                rusqlite::params![
                    id,
                    pid,
                    title,
                    gear,
                    model,
                    effort,
                    shield,
                    wt,
                    now,
                    ctx_win,
                    provider,
                    executor_model,
                    executor_effort
                ],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let thread = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::internal("Created thread could not be loaded."))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok((StatusCode::CREATED, Json(json!({ "thread": thread }))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PatchThreadReq {
    title: Option<String>,
    gear: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    executor_model: Option<String>,
    executor_effort: Option<String>,
    shield_mode: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
    worktree: Option<String>,
    plan_checklist: Option<Vec<String>>,
}

pub(crate) async fn patch_thread(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchThreadReq>,
) -> ApiResult {
    if req.archived == Some(true) && state.voice.desktop_call_active() {
        return Err(ApiError::conflict(
            "active_call",
            "End the voice call before archiving a chat.",
        ));
    }
    let existing_model: Option<String> = state
        .db
        .with(|c| {
            Ok(c.query_row("SELECT model FROM threads WHERE id = ?1", [&id], |r| {
                r.get::<_, String>(0)
            })
            .ok())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let next_model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(existing_model.as_deref())
        .unwrap_or("");
    if let Some(ref em) = req.executor_model {
        let trimmed = em.trim();
        if !trimmed.is_empty() {
            if vectocode_core::adapters::is_agy_orchestrator_model(trimmed) {
                return Err(ApiError::bad_request(
                    "invalid_model_pairing",
                    "Antigravity Orchestrator presets cannot be used as an Executor. Choose a standard model for the Executor.",
                ));
            }
            if vectocode_core::adapters::is_agy_orchestrator_model(next_model) {
                return Err(ApiError::bad_request(
                    "invalid_model_pairing",
                    "Antigravity Orchestrator presets already pair their own planner and executor. Choose a standard model to set a custom Executor.",
                ));
            }
        }
    }
    let now = now_ms();
    let safe = state.db.with(|c| {
            if req.archived == Some(true) && c.query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id=?1 AND status='running')", [&id], |row| row.get::<_,bool>(0))? {
                return Ok(false);
            }
            if let Some(ref v) = req.title {
                c.execute(
                    "UPDATE threads SET title = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v.trim(), now, id],
                )?;
            }
            if let Some(ref v) = req.gear {
                c.execute(
                    "UPDATE threads SET mode = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(ref v) = req.model {
                let ctx_win = model_context_window(v);
                let provider = infer_provider_for_model(v, None);
                let clear_exec = vectocode_core::adapters::is_agy_orchestrator_model(v);
                c.execute(
                    "UPDATE threads SET model = ?1, context_window = ?2, updated_at = ?3,
                         context_model = NULL, context_provider = NULL,
                         executor_model = CASE WHEN ?6 THEN '' ELSE executor_model END,
                         executor_effort = CASE WHEN ?6 THEN '' ELSE executor_effort END,
                         cli_session_id = CASE WHEN provider = ?5 AND model = ?1 THEN cli_session_id ELSE '' END,
                         provider = ?5 WHERE id = ?4",
                    rusqlite::params![v, ctx_win, now, id, provider, clear_exec],
                )?;
            }
            if let Some(ref v) = req.effort {
                c.execute(
                    "UPDATE threads SET effort = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(ref v) = req.executor_model {
                let trimmed = v.trim();
                let clear_effort = trimmed.is_empty() && req.executor_effort.is_none();
                c.execute(
                    "UPDATE threads SET executor_model = ?1,
                         executor_effort = CASE WHEN ?4 THEN '' ELSE executor_effort END,
                         updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![trimmed, now, id, clear_effort],
                )?;
            }
            if let Some(ref v) = req.executor_effort {
                c.execute(
                    "UPDATE threads SET executor_effort = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v.trim(), now, id],
                )?;
            }
            if let Some(ref v) = req.shield_mode {
                c.execute(
                    "UPDATE threads SET shield_mode = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(v) = req.pinned {
                c.execute(
                    "UPDATE threads SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![if v { 1 } else { 0 }, now, id],
                )?;
            }
            if let Some(v) = req.archived {
                c.execute(
                    "UPDATE threads SET archived = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![if v { 1 } else { 0 }, now, id],
                )?;
            }
            if let Some(ref v) = req.worktree {
                c.execute(
                    "UPDATE threads SET worktree_path = ?1, branch = ?1, updated_at = ?2,
                        cli_session_id = CASE WHEN worktree_path = ?1 THEN cli_session_id ELSE '' END WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(ref plan) = req.plan_checklist {
                let pj = serde_json::to_string(plan).unwrap_or_else(|_| "[]".into());
                c.execute(
                    "UPDATE threads SET plan_checklist_json = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![pj, now, id],
                )?;
            }
            Ok(true)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if !safe {
        return Err(ApiError::conflict(
            "active_run",
            "Wait for the run to finish before archiving this chat.",
        ));
    }
    if req.archived == Some(true) {
        match vectocode_core::orchestrator::dismiss_pending_triage_for_thread(
            &state.db,
            &id,
            "Thread archived.",
        ) {
            Ok(count) if count > 0 => {
                state.broadcast(json!({ "type": "triage.updated", "threadId": id }));
            }
            Ok(_) => {}
            Err(err) => {
                tracing::warn!(error = %err, thread_id = %id, "failed to dismiss pending triage on thread archive");
            }
        }
    }
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    if req.model.is_some()
        || req.effort.is_some()
        || req.shield_mode.is_some()
        || req.worktree.is_some()
        || req.archived == Some(true)
    {
        vectocode_core::adapters::evict_warm_worker(&id);
    }
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok(Json(json!({ "thread": thread })))
}

pub(crate) async fn delete_thread(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    if state.voice.desktop_call_active() {
        return Err(ApiError::conflict(
            "active_call",
            "End the voice call before deleting a chat.",
        ));
    }
    let deleted = state.db.with(|c| {
        let tx = c.unchecked_transaction()?;
        if tx.execute("DELETE FROM threads WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id=?1 AND status='running')", [&id])? == 0 {
            return Ok(false);
        }
        tx.execute("DELETE FROM messages WHERE thread_id = ?1", [&id])?;
        tx.execute("DELETE FROM steering_queue WHERE thread_id = ?1", [&id])?;
        tx.commit()?;
        Ok(true)
    }).map_err(|e| ApiError::internal(e.to_string()))?;
    if !deleted {
        return Err(ApiError::conflict(
            "delete_chat",
            "This chat is running or no longer available. Refresh and try again.",
        ));
    }
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok(Json(json!({ "ok": true, "id": id })))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ForkThreadReq {
    #[serde(default)]
    from_message_id: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    new_worktree: bool,
}

pub(crate) async fn post_fork_thread(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    body: Option<Json<ForkThreadReq>>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let from_msg_id = req
        .from_message_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    struct ParentThreadRow {
        project_id: String,
        title: String,
        mode: String,
        model: String,
        effort: String,
        executor_model: String,
        executor_effort: String,
        shield_mode: String,
        worktree_path: String,
        branch: String,
        provider: String,
        tokens_used: i64,
        context_window: i64,
        plan_checklist_json: String,
    }

    let parent: ParentThreadRow = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT project_id, title, mode, model, effort, executor_model, executor_effort, shield_mode, worktree_path, branch, provider, tokens_used, context_window, plan_checklist_json
                 FROM threads WHERE id = ?1",
                [&id],
                |r| {
                    Ok(ParentThreadRow {
                        project_id: r.get(0)?,
                        title: r.get(1)?,
                        mode: r.get(2)?,
                        model: r.get(3)?,
                        effort: r.get(4)?,
                        executor_model: r.get(5)?,
                        executor_effort: r.get(6)?,
                        shield_mode: r.get(7)?,
                        worktree_path: r.get(8)?,
                        branch: r.get(9)?,
                        provider: r.get(10)?,
                        tokens_used: r.get(11)?,
                        context_window: r.get(12)?,
                        plan_checklist_json: r.get(13)?,
                    })
                },
            )
            .ok())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;

    let parent_messages: Vec<(String, String, String, String, String, i64)> = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, role, kind, content, metadata_json, created_at
                 FROM messages WHERE thread_id = ?1 ORDER BY created_at ASC, rowid ASC",
            )?;
            let rows = stmt
                .query_map([&id], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let selected_messages: Vec<_> = if let Some(ref target_mid) = from_msg_id {
        let Some(pos) = parent_messages.iter().position(|m| &m.0 == target_mid) else {
            return Err(ApiError::not_found(
                "message_not_found",
                "Selected message was not found in this conversation.",
            ));
        };
        parent_messages[..=pos]
            .iter()
            .filter(|m| !matches!(m.2.as_str(), "deleted_chat" | "deleted_plan"))
            .cloned()
            .collect()
    } else {
        parent_messages
            .into_iter()
            .filter(|m| !matches!(m.2.as_str(), "deleted_chat" | "deleted_plan"))
            .collect()
    };

    let new_tid = format!("thr_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let mut fork_wt = parent.worktree_path.clone();
    let mut fork_branch = parent.branch.clone();

    if req.new_worktree
        && parent.project_id != "default"
        && let Some(root) = state.project_root(Some(&parent.project_id))
        && root.join(".git").exists()
    {
        let resolved = state
            .settings
            .resolve(Some(&parent.project_id), Some(&root));
        let includes: Vec<String> = resolved.effective["worktreeInclude"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let caches: Vec<String> = resolved.effective["sharedCachePaths"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let create_hooks = parse_hook_definitions(&resolved.effective["hooks"]["WorktreeCreate"]);
        let setup_hooks = parse_hook_definitions(&resolved.effective["hooks"]["Setup"]);
        let disable_all = resolved.effective["hooks"]["disableAllHooks"]
            .as_bool()
            .unwrap_or(false);
        let mut env_vars: Vec<(String, String)> = state
            .settings
            .env_with_provenance(Some(&root))
            .into_iter()
            .map(|(k, v, _)| (k, v))
            .collect();
        env_vars.extend(state.vault.runtime_env_map(Some(&parent.project_id)));
        let worktrees_base = state.db.data_dir.join("worktrees").join(&parent.project_id);
        let masker = state.vault.masker();
        let wt_name = format!("fork-{}", &new_tid["thr_".len()..]);
        let base_ref = if !parent.branch.trim().is_empty() && parent.branch != "main" {
            Some(parent.branch.as_str())
        } else {
            None
        };
        let (worktree, _, _) = create_worktree(
            &root,
            &worktrees_base,
            &wt_name,
            base_ref,
            &includes,
            &caches,
            &create_hooks,
            &setup_hooks,
            disable_all,
            &env_vars,
            &masker,
            false,
        )?;
        fork_wt = worktree.name;
        fork_branch = worktree.branch;
    }

    let fork_title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let base = parent.title.trim();
            if base.is_empty() {
                "Forked Chat".to_string()
            } else if base.ends_with("(Fork)") {
                base.to_string()
            } else {
                format!("{base} (Fork)")
            }
        });
    let fork_label = if from_msg_id.is_some() {
        "Forked from message".to_string()
    } else {
        "Forked conversation".to_string()
    };
    let forked_from_mid = from_msg_id.unwrap_or_default();
    let now = now_ms();

    let mut copied_messages = Vec::with_capacity(selected_messages.len());
    state
        .db
        .with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, executor_model, executor_effort, parent_thread_id, forked_from_message_id, fork_label, shield_mode, worktree_path, branch, status, triage_status, provider, tokens_used, context_window, plan_checklist_json, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, 'idle', 'Active', ?15, ?16, ?17, ?18, ?19, ?19)",
                rusqlite::params![
                    new_tid,
                    parent.project_id,
                    fork_title,
                    parent.mode,
                    parent.model,
                    parent.effort,
                    parent.executor_model,
                    parent.executor_effort,
                    id,
                    forked_from_mid,
                    fork_label,
                    parent.shield_mode,
                    fork_wt,
                    fork_branch,
                    parent.provider,
                    parent.tokens_used,
                    parent.context_window,
                    parent.plan_checklist_json,
                    now
                ],
            )?;
            for (idx, (_, role, kind, content, meta_raw, created_at)) in
                selected_messages.iter().enumerate()
            {
                let new_mid = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                let ts = if *created_at > 0 {
                    *created_at
                } else {
                    now + idx as i64
                };
                tx.execute(
                    "INSERT INTO messages (id, thread_id, role, kind, content, metadata_json, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    rusqlite::params![new_mid, new_tid, role, kind, content, meta_raw, ts],
                )?;
                let meta: Value =
                    serde_json::from_str(meta_raw).unwrap_or_else(|_| json!({}));
                copied_messages.push(json!({
                    "id": new_mid,
                    "threadId": new_tid,
                    "role": role,
                    "kind": kind,
                    "content": content,
                    "meta": meta,
                    "createdAt": ts_to_iso(ts)
                }));
            }
            tx.commit()?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let thread = load_thread_json(&state.db, &new_tid)?
        .ok_or_else(|| ApiError::internal("Forked thread could not be loaded."))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": new_tid }));
    Ok((
        StatusCode::CREATED,
        Json(json!({ "thread": thread, "messages": copied_messages })),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct MessageChange {
    project_id: String,
    worktree: String,
    action: String,
    expected_content: String,
    expected_reaction: String,
    expected_pinned: bool,
    reaction: String,
}

// Keep the original row for Restore, existing run provenance and checkpoints.
// Deleted messages are ineligible for new replies and chat compaction.
pub(crate) async fn patch_chat_message(
    State(state): State<Arc<AppState>>,
    UrlPath((tid, mid)): UrlPath<(String, String)>,
    Json(req): Json<MessageChange>,
) -> ApiResult {
    let invalid = || ApiError::bad_request("message_action", "Choose a supported message action.");
    if !req.reaction.is_empty() {
        let groups: Vec<[String; 3]> =
            serde_json::from_str(include_str!("../../../../ui/src/message-emoji.json"))
                .expect("emoji catalog");
        if req.action != "react"
            || !groups.iter().any(|group| {
                group[2].split('|').any(|entry| {
                    entry
                        .split_once(' ')
                        .is_some_and(|(glyph, _)| glyph == req.reaction)
                })
            })
        {
            return Err(invalid());
        }
    }
    if !matches!(
        req.action.as_str(),
        "delete" | "restore" | "react" | "pin" | "unpin"
    ) {
        return Err(invalid());
    }
    let changed = state.db.with(|c| Ok(c.execute(
        "UPDATE messages SET
            kind = CASE ?5 WHEN 'delete' THEN 'deleted_' || kind
                          WHEN 'restore' THEN substr(kind,9) ELSE kind END,
            metadata_json = CASE WHEN ?5 = 'pin' THEN json_set(metadata_json,'$.pinned',json('true'))
                            WHEN ?5 = 'unpin' THEN json_remove(metadata_json,'$.pinned')
                            WHEN ?5 != 'react' THEN metadata_json
                            WHEN ?6 = '' THEN json_remove(metadata_json,'$.reaction')
                            ELSE json_set(metadata_json,'$.reaction',?6) END
         WHERE thread_id=?1 AND id=?2 AND role IN ('user','assistant')
           AND EXISTS(SELECT 1 FROM threads t WHERE t.id=?1 AND t.project_id=?3 AND t.archived=0
             AND COALESCE(NULLIF(t.worktree_path,''),'main')=?4
             AND (t.project_id='default' OR EXISTS(SELECT 1 FROM projects p WHERE p.id=t.project_id AND p.archived=0)))
           AND ((?5='restore' AND kind IN ('deleted_chat','deleted_plan'))
             OR (?5!='restore' AND kind IN ('chat','plan') AND content=?7
               AND COALESCE(json_extract(metadata_json,'$.reaction'),'')=?8
               AND COALESCE(json_extract(metadata_json,'$.pinned'),0)=?9))",
        rusqlite::params![tid,mid,req.project_id,req.worktree,req.action,req.reaction,req.expected_content,req.expected_reaction,req.expected_pinned],
    )?)).map_err(|_| ApiError::internal("Could not save this message change."))?;
    if changed != 1 {
        return Err(ApiError::conflict(
            "stale_message",
            "The message or conversation changed. Reopen it and try again.",
        ));
    }
    Ok(Json(json!({"ok":true})))
}

pub(crate) async fn get_thread_messages(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let messages = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, thread_id, role, kind, content, metadata_json, created_at
                 FROM messages WHERE thread_id = ?1 ORDER BY created_at ASC",
            )?;
            let rows = stmt
                .query_map([&id], |r| {
                    if matches!(
                        r.get::<_, String>(3)?.as_str(),
                        "deleted_chat" | "deleted_plan"
                    ) {
                        return Ok(json!({"id":r.get::<_,String>(0)?, "threadId":id,
                            "role":r.get::<_,String>(2)?, "kind":"deleted", "content":"",
                            "createdAt":ts_to_iso(r.get::<_,i64>(6)?)}));
                    }
                    let meta_str: String = r.get(5)?;
                    let meta: Value = serde_json::from_str(&meta_str).unwrap_or_else(|_| json!({}));
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "threadId": r.get::<_, String>(1)?,
                        "role": r.get::<_, String>(2)?,
                        "kind": r.get::<_, String>(3)?,
                        "content": r.get::<_, String>(4)?,
                        "meta": meta,
                        "createdAt": ts_to_iso(r.get::<_, i64>(6)?)
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let queued = list_queued_steers(&state.db, &id);
    Ok(Json(
        json!({ "messages": messages, "queuedSteers": queued }),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PostMessageReq {
    #[serde(default)]
    stream: bool,
    #[serde(flatten)]
    run: PostRunReq,
}

pub(crate) async fn post_thread_message(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PostMessageReq>,
) -> ApiResult<Response> {
    let PostMessageReq { stream, run: req } = req;
    let content = req.content.trim();
    if stream || !(content.starts_with('/') || content.starts_with('!') || content == "?") {
        return legacy_chat::submit(state, id, req, stream).await;
    }
    if !req.documents.is_empty()
        || req.media_frames.is_some()
        || req.media_approval.is_some()
        || req.reply_to.is_some()
        || req.director.is_some()
        || req.independent_review
        || req.require_plan_approval
        || req.handoff.is_some()
        || req.routing.is_some()
    {
        return Err(ApiError::bad_request(
            "command_options",
            "Send this command separately from a run or attachment.",
        ));
    }
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    if thread["archived"] == true {
        return Err(ApiError::conflict(
            "archived_thread",
            "Restore the conversation first.",
        ));
    }
    let pid = thread["projectId"].as_str().unwrap_or("default");
    let wt = thread["worktree"].as_str().unwrap_or("main");
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["model"].as_str().unwrap_or("claude-sonnet-4-6"));
    let root = state.project_root(Some(pid));
    execution_dir(&state.db.data_dir, Some(pid), root.as_deref(), Some(wt))
        .map_err(|err| ApiError::conflict("workspace_unavailable", err.to_string()))?;
    let clean_pid = if pid == "default" { None } else { Some(pid) };
    let resolved = state.settings.resolve(clean_pid, root.as_deref());
    let masker = state.vault.masker();
    let masked_user_content = masker.mask(content);

    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let user_meta = json!({ "mentions": req.mentions });
    let provider = infer_provider_for_model(model, req.provider.as_deref());
    let token_budget = vectocode_core::adapters::model_budget_for(&provider, model).tokens;
    let key: Option<String> = None;

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at, context_key)
                 VALUES (?1, ?2, 'user', 'user', ?3, 'chat', ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    user_msg_id,
                    id,
                    masked_user_content,
                    user_meta.to_string(),
                    context::estimate(&masked_user_content),
                    now,
                    key
                ],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let user_message = json!({
        "id": user_msg_id,
        "threadId": id,
        "role": "user",
        "kind": "chat",
        "content": masked_user_content,
        "meta": user_meta,
        "createdAt": ts_to_iso(now)
    });

    // Dispatch slash command or !shell directly if sent through chat
    let (assistant_text, assistant_kind, assistant_meta, delta_tokens) = {
        let cmd_ctx = CommandContext {
            db: &state.db,
            settings: &state.settings,
            vault: &state.vault,
            limiter: &state.limiter,
            voice: &state.voice,
            project_id: Some(pid),
            project_root: root.as_deref(),
            thread_id: Some(&id),
            worktree: Some(wt),
        };
        match execute_command(&cmd_ctx, content).await {
            Ok(res) => {
                let kind = if content.starts_with('!') {
                    "shell"
                } else {
                    "chat"
                };
                (
                    masker.mask(&res.message),
                    kind,
                    json!({ "command": res.command, "uiAction": res.ui_action, "data": res.data }),
                    (res.message.len() / 4).max(16) as i64,
                )
            }
            Err(err) => (masker.mask(&err), "chat", json!({ "error": true }), 16),
        }
    };

    let asst_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let asst_now = now_ms();
    let simulated = if is_test_adapter_mode() {
        req.simulate_tokens.clamp(0, 10_000_000)
    } else {
        0
    };
    let added =
        context::estimate(&masked_user_content) + context::estimate(&assistant_text) + simulated;
    let new_total_tokens: i64 = state.db.with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at, context_key)
                 VALUES (?1, ?2, 'assistant', 'assistant', ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![
                    asst_msg_id,
                    id,
                    assistant_text,
                    assistant_kind,
                    assistant_meta.to_string(),
                    delta_tokens,
                    asst_now,
                    key
                ],
            )?;
            let count = tx.query_row(
                "UPDATE threads SET tokens_used = tokens_used + ?1, last_prompt_at = ?2, updated_at = ?2
                 WHERE id = ?3 RETURNING tokens_used",
                rusqlite::params![added, asst_now, id], |r| r.get(0)
            )?;
            tx.commit()?;
            Ok(count)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let assistant_message = json!({
        "id": asst_msg_id,
        "threadId": id,
        "role": "assistant",
        "kind": assistant_kind,
        "content": assistant_text,
        "meta": assistant_meta,
        "createdAt": ts_to_iso(asst_now)
    });

    let checkpoint = context::maybe_compact(
        &state.db,
        &id,
        Some(pid),
        root.as_deref(),
        wt,
        &resolved.effective,
        new_total_tokens,
        token_budget,
        &state.events_tx,
        &masker,
    );
    let compaction_error = checkpoint.as_ref().err();
    let compaction = checkpoint.as_ref().ok().and_then(|value| value.as_ref());

    let updated_thread = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));

    Ok(Json(json!({
        "userMessage": user_message,
        "assistantMessage": assistant_message,
        "autoCompacted": compaction.is_some(),
        "compaction": compaction,
        "compactionError": compaction_error,
        "thread": updated_thread
    }))
    .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PostRunReq {
    pub(crate) goal_id: Option<String>,
    pub(crate) director: Option<vectocode_core::orchestrator::DirectorApproval>,
    #[serde(default)]
    pub(crate) documents: Vec<documents::Document>,
    pub(crate) reply_to: Option<reply::Source>,
    pub(crate) media_frames: Option<Vec<vectocode_core::adapters::images::SelectedFrame>>,
    pub(crate) media_approval: Option<vectocode_core::adapters::images::Approval>,
    #[serde(default)]
    pub(crate) independent_review: bool,
    pub(crate) reviewer: Option<routing::Target>,
    #[serde(default)]
    pub(crate) require_plan_approval: bool,
    pub(crate) content: String,
    #[serde(default)]
    pub(crate) mentions: Vec<String>,
    pub(crate) gear: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) provider: Option<String>,
    #[serde(default)]
    pub(crate) effort: Option<String>,
    #[serde(default)]
    pub(crate) executor_model: Option<String>,
    #[serde(default)]
    pub(crate) executor_effort: Option<String>,
    #[serde(default)]
    pub(crate) simulate_tokens: i64,
    pub(crate) handoff: Option<RunHandoffReq>,
    pub(crate) routing: Option<RouteRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunHandoffReq {
    pub(crate) source_run_id: String,
    pub(crate) request_id: String,
    #[serde(default)]
    pub(crate) resume_interrupted: bool,
    #[serde(default)]
    pub(crate) previous_process_stopped: bool,
}

pub(crate) async fn choose_route(state: &AppState, request: &RouteRequest) -> ApiResult<Decision> {
    let providers = tokio::task::spawn_blocking(list_providers)
        .await
        .map_err(|_| ApiError::internal("Provider discovery was interrupted."))?;
    routing::choose(&state.db, request, &providers)
        .map_err(|message| ApiError::conflict("no_eligible_route", message))
}

pub(crate) async fn preview_thread_route(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(request): Json<RouteRequest>,
) -> ApiResult {
    if load_thread_json(&state.db, &id)?.is_none() {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    }
    Ok(Json(
        json!({"routing": choose_route(&state, &request).await?}),
    ))
}

pub(crate) async fn start_streaming_thread_run(
    state: Arc<AppState>,
    id: String,
    req: PostRunReq,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    run_in_thread(state, id, thread, req).await
}

// Review handoffs pass the exact thread snapshot checked against the saved report.
pub(crate) async fn run_in_thread(
    state: Arc<AppState>,
    id: String,
    thread: Value,
    mut req: PostRunReq,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if !req.documents.is_empty()
        && (req.handoff.is_some() || req.media_frames.is_some() || req.media_approval.is_some())
    {
        return Err(ApiError::bad_request(
            "documents_scope",
            "Send documents separately from images or a handoff.",
        ));
    }
    if req.director.is_some()
        && (req.gear.as_deref() != Some("Orchestrator")
            || req.handoff.is_some()
            || req.routing.is_some()
            || req.require_plan_approval
            || req.media_frames.is_some()
            || req.media_approval.is_some()
            || req.reply_to.is_some()
            || !req.documents.is_empty()
            || !req.mentions.is_empty()
            || req.model.is_none()
            || req.provider.is_none())
    {
        return Err(ApiError::bad_request(
            "director_scope",
            "Send the Director task separately, with the approved lead and no attachments.",
        ));
    }
    let frames = frame_input::prepare(&state, &thread, &mut req).await?;
    let content = req.content.trim();
    if content.is_empty() {
        return Err(ApiError::bad_request(
            "empty_message",
            "Prompt content cannot be empty.",
        ));
    }

    let pid = thread["projectId"]
        .as_str()
        .unwrap_or("default")
        .to_string();
    let wt = thread["worktree"].as_str().unwrap_or("main").to_string();
    let mut gear = req
        .gear
        .as_deref()
        .unwrap_or_else(|| thread["gear"].as_str().unwrap_or("Quick"))
        .to_string();
    match gear.as_str() {
        "Quick" | "VectoFlow" | "Orchestrator" => {}
        "VectoHive" if req.handoff.is_some() && req.gear.is_none() => {}
        "VectoHive" => {
            return Err(ApiError::bad_request(
                "team_approval_required",
                "Review and approve the Fleet assignments before starting a team. For one model, choose Spark.",
            ));
        }
        _ => {
            return Err(ApiError::bad_request(
                "unsupported_gear",
                "Select a supported work mode.",
            ));
        }
    }
    let mut model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["model"].as_str().unwrap_or("claude-sonnet-4-6"))
        .to_string();
    let mut provider = infer_provider_for_model(&model, req.provider.as_deref());
    let routing = if let Some(mut routing) = req.routing {
        if req.handoff.is_some()
            || gear == "VectoHive"
            || (routing.planner.is_some() && gear != "VectoFlow")
        {
            return Err(ApiError::bad_request(
                "incompatible_route",
                "Start a separate run for automatic assignment. A separate planner requires VectoFlow.",
            ));
        }
        // A normal explicit model/provider choice remains binding even with a list of alternatives.
        if req.provider.is_some() || req.model.is_some() {
            if routing
                .candidates
                .first()
                .is_none_or(|first| first.model != model || first.provider != provider)
            {
                return Err(ApiError::bad_request(
                    "route_conflicts_with_pin",
                    "The first candidate must match the explicitly selected provider and model.",
                ));
            }
            routing.pinned = true;
        }
        let decision = choose_route(&state, &routing).await?;
        provider = decision.selected.target.provider.clone();
        model = decision.selected.target.model.clone();
        Some(decision)
    } else {
        None
    };
    let effort = req
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["effort"].as_str().unwrap_or("medium"))
        .to_string();
    let mut executor_model = match req.executor_model.as_deref() {
        Some(v) => v.trim().to_string(),
        None => thread["executorModel"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string(),
    };
    let mut executor_effort = match req.executor_effort.as_deref() {
        Some(v) => v.trim().to_string(),
        None => thread["executorEffort"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string(),
    };
    if req.executor_model.is_none()
        && (routing.is_some()
            || req.handoff.is_some()
            || (req.model.is_some() && vectocode_core::adapters::is_agy_orchestrator_model(&model)))
    {
        executor_model.clear();
        executor_effort.clear();
    }
    if let Err(msg) =
        vectocode_core::orchestrator::validate_planner_executor_pairing(&gear, &model, &executor_model)
    {
        return Err(ApiError::bad_request("invalid_model_pairing", msg));
    }
    let shield = thread["shieldMode"]
        .as_str()
        .unwrap_or("Balanced")
        .to_string();
    let token_budget = vectocode_core::adapters::model_budget_for(&provider, &model).tokens;
    let root = state.project_root(Some(&pid));
    let masker = state.vault.masker();
    let masked_user_content = masker.mask(content);
    let handoff = if let Some(handoff) = req.handoff {
        let request_id = uuid::Uuid::parse_str(&handoff.request_id).map_err(|_| {
            ApiError::bad_request("invalid_handoff", "The handoff needs a valid request ID.")
        })?;
        if req
            .model
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
            || req.provider.is_none()
        {
            return Err(ApiError::bad_request(
                "invalid_handoff",
                "Choose a model from another connected provider.",
            ));
        }
        let Some(prior) = PriorRun::load(&state.db, &pid, &id, &handoff.source_run_id)
            .map_err(|e| ApiError::internal(e.to_string()))?
        else {
            return Err(ApiError::not_found(
                "handoff_source_not_found",
                "The source run is not in this conversation.",
            ));
        };
        if prior.worktree.as_deref() != Some(wt.as_str()) {
            return Err(ApiError::conflict(
                "handoff_worktree_changed",
                "Return to the earlier run's worktree before continuing with its result.",
            ));
        }
        let checkpoint = if handoff.resume_interrupted {
            if prior.status != "interrupted"
                || prior.stage.is_none()
                || prior.request.is_none()
                || prior.checkout_key.is_none()
            {
                return Err(ApiError::conflict(
                    "checkpoint_unavailable",
                    "This run has no recoverable interruption in the selected worktree.",
                ));
            }
            if !handoff.previous_process_stopped || prior.process_active() {
                return Err(ApiError::conflict(
                    "provider_may_be_active",
                    "Confirm the interrupted provider and its tools have stopped before continuing.",
                ));
            }
            Some(prior.checkpoint(&masker))
        } else {
            if prior.status != "completed" || prior.output.trim().is_empty() {
                return Err(ApiError::conflict(
                    "handoff_source_unavailable",
                    "Wait until the earlier run has a completed result.",
                ));
            }
            None
        };
        let prior_provider = if prior.provider == "antigravity" {
            "agy"
        } else {
            &prior.provider
        };
        if (checkpoint.is_none() && prior_provider == provider)
            || !list_providers().providers.iter().any(|p| {
                p.id == provider && p.installed && p.authenticated && p.models.contains(&model)
            })
        {
            return Err(ApiError::bad_request(
                "invalid_handoff_provider",
                "Choose a connected model. A completed result needs a different provider for the next step.",
            ));
        }
        gear = "Quick".to_string();
        Some(RunHandoff {
            source_id: handoff.source_run_id,
            request_id: request_id.to_string(),
            source_provider: prior.provider,
            source_excerpt: masker.mask(&prior.output).chars().take(6_000).collect(),
            source_check: prior.check,
            source_checkout: prior.checkout_key,
            source_base: prior.base_commit,
            checkpoint,
        })
    } else {
        None
    };
    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let mut user_meta = json!({ "mentions": req.mentions, "handoffSourceId": handoff.as_ref().map(|prior| &prior.source_id) });
    if let Some(id) = req.goal_id {
        if req.reply_to.is_some()
            || frames.is_some()
            || !req.documents.is_empty()
            || handoff.is_some()
            || routing.is_some()
            || !req.mentions.is_empty()
        {
            return Err(ApiError::bad_request(
                "goal_scope",
                "Send a goal on its own.",
            ));
        }
        user_meta["goalId"] = json!(id);
    }
    if let Some(images) = &frames {
        user_meta["mediaFrames"] = images.metadata();
    }
    if let Some(reply) = &req.reply_to {
        if handoff.is_some() || gear == "VectoHive" {
            return Err(ApiError::bad_request(
                "reply_scope",
                "Send a quoted reply in the original conversation.",
            ));
        }
        user_meta["replyTo"] = reply.check(&state.db, &thread, content, &masker)?;
    }

    let prompt = documents::attach(content, &req.documents, &masker, &mut user_meta)?;
    if !req.documents.is_empty()
        && matches!(provider.as_str(), "agy" | "antigravity")
        && prompt.len() > 16000
    {
        return Err(ApiError::bad_request(
            "documents_provider",
            "This CLI needs a smaller input. Split the document or choose another model.",
        ));
    }
    let user_message = json!({
        "id": user_msg_id,
        "threadId": id,
        "role": "user",
        "kind": "chat",
        "content": masked_user_content,
        "meta": user_meta,
        "createdAt": ts_to_iso(now)
    });

    let launch = if req.require_plan_approval {
        vectocode_core::orchestrator::spawn_path_run
    } else {
        spawn_thread_run
    };
    let params = ThreadRunParams {
        director: req.director,
        db: state.db.clone(),
        settings: state.settings.clone(),
        vault: state.vault.clone(),
        registry: state.run_registry.clone(),
        events_tx: state.events_tx.clone(),
        project_id: pid,
        project_root: root,
        thread_id: id,
        worktree: wt,
        gear,
        provider,
        model,
        effort,
        executor_model,
        executor_effort,
        shield_mode: shield,
        prompt,
        token_budget,
        simulate_tokens: req.simulate_tokens,
        user_message: Some(RunUserMessage {
            id: user_msg_id,
            content: masked_user_content,
            metadata: user_meta,
        }),
        handoff,
        routing,
        auto_drain_depth: 0,
    };
    let run = if let Some(frames) = frames {
        vectocode_core::orchestrator::spawn_frame_run(params, frames)?
    } else {
        launch(params)?
    };

    if req.independent_review
        && run["reused"] != true
        && let Some(run_id) = run["id"].as_str()
    {
        vectocode_core::verification::request_review(&state.db, run_id, req.reviewer.as_ref())
            .map_err(ApiError::internal)?;
    }
    let user_message = if run["reused"] == true {
        Value::Null
    } else {
        user_message
    };
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "run": run, "userMessage": user_message })),
    ))
}

pub(crate) async fn post_thread_run(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PostRunReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    start_streaming_thread_run(state, id, req).await
}

pub(crate) async fn get_thread_runs(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let runs = list_thread_runs(&state.db, &id).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "runs": runs })))
}

pub(crate) async fn get_run_evidence(
    State(state): State<Arc<AppState>>,
    UrlPath((id, run_id)): UrlPath<(String, String)>,
) -> ApiResult {
    let record = state.db.with(|c| {
        Ok(c.query_row(
            "SELECT r.project_id, r.worktree_label, r.git_evidence_json, r.status, r.checkout_key,
                    CASE WHEN r.provider = 'multi' THEN r.worker_events_json END
             FROM runs r JOIN threads t ON r.thread_id = t.id AND r.project_id = t.project_id
             WHERE r.id = ?1 AND r.thread_id = ?2",
            rusqlite::params![run_id, id], |row| Ok((
                row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?, row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            )),
        ).optional()?)
    }).map_err(|e| ApiError::internal(e.to_string()))?;
    let Some((pid, worktree, raw, status, checkout, worker_json)) = record else {
        return Err(ApiError::not_found(
            "run_not_found",
            "This task has no such run.",
        ));
    };
    let check: Option<GitEvidence> = raw.and_then(|raw| serde_json::from_str(&raw).ok());
    let root = state
        .project_root(Some(&pid))
        .or_else(|| (pid == "default").then(|| state.db.data_dir.join("general")));
    let mut workers = Vec::new();
    if let Some(raw) = worker_json {
        let rows: Vec<vectocode_core::orchestrator::WorkerTraceEvent> = serde_json::from_str(&raw)
            .map_err(|_| ApiError::internal("Cannot load team evidence."))?;
        for worker in rows {
            let dir = root
                .as_deref()
                .and_then(|path| resolve_worktree_path(path, Some(&worker.worktree)).ok());
            let freshness = evidence::freshness(dir, worker.git_evidence.as_ref()).await;
            workers.push(json!({
                "worker": worker.worker, "worktree": worker.worktree, "status": worker.status,
                "gitEvidence": worker.git_evidence, "freshness": freshness,
            }));
        }
    }
    let cwd = root
        .zip(worktree.as_deref())
        .and_then(|(root, wt)| resolve_worktree_path(&root, Some(wt)).ok());
    let freshness =
        if checkout.is_some() && cwd.as_deref().and_then(evidence::checkout_key) != checkout {
            evidence::Freshness::Unavailable
        } else {
            evidence::freshness(cwd, check.as_ref()).await
        };
    Ok(Json(json!({
        "runId": run_id, "threadId": id, "projectId": pid, "worktree": worktree,
        "status": status, "gitEvidence": check, "freshness": freshness, "workers": workers,
    })))
}

pub(crate) async fn post_thread_run_cancel(
    State(state): State<Arc<AppState>>,
    UrlPath((id, run_id)): UrlPath<(String, String)>,
) -> ApiResult {
    let run = cancel_thread_run(
        &state.db,
        &state.run_registry,
        &state.events_tx,
        &id,
        &run_id,
    )?;
    Ok(Json(json!({ "ok": true, "run": run })))
}


#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompactReq {
    focus: Option<String>,
    reason: Option<String>,
}

pub(crate) async fn post_thread_compact(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CompactReq>,
) -> ApiResult {
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    let pid = thread["projectId"].as_str();
    let wt = thread["worktree"].as_str();
    let root = state.project_root(pid);
    let masker = state.vault.masker();

    let cmp = run_compaction(
        &state.db,
        &id,
        pid,
        root.as_deref(),
        wt,
        req.focus.as_deref(),
        req.reason.as_deref().unwrap_or("manual"),
        &masker,
    )
    .map_err(|error| ApiError::conflict("checkpoint_unavailable", masker.mask(&error)))?;

    let updated = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;
    let cmp_val = serde_json::to_value(&cmp).unwrap_or_default();
    state.broadcast(json!({
        "type": "compaction.done",
        "threadId": id,
        "compaction": cmp_val
    }));
    Ok(Json(json!({ "compaction": cmp_val, "thread": updated })))
}

pub(crate) async fn get_thread_context(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    let pid = thread["projectId"].as_str();
    let wt = thread["worktree"].as_str().unwrap_or("main");
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    let mut data = context::metrics(&state.db, &id, &resolved)
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let rules = list_rules(&state.db.data_dir, root.as_deref());
    let rules_tokens: i64 = rules.iter().map(|r| (r.content.len() / 4) as i64).sum();
    let memory_pid = pid.filter(|p| !p.trim().is_empty()).unwrap_or("default");
    let memory = get_project_memory(&state.db, memory_pid)
        .ok()
        .unwrap_or_default();
    let memory_tokens = (memory.len() / 4) as i64;
    let env_vars: Vec<Value> = state
        .settings
        .env_with_provenance(root.as_deref())
        .into_iter()
        .map(|(k, _, layer)| json!({ "key": k, "value": "***", "layer": layer }))
        .collect();

    data["breakdown"] = json!({
        "rulesTokens": rules_tokens, "memoryTokens": memory_tokens,
        "filesTokens": null, "toolsTokens": null, "chatTokens": data["tokenCount"]
    });
    data["ruleEstimates"] = json!(
        rules
            .iter()
            .map(|r| json!({"name":r.source,"tokens":r.content.len()/4}))
            .collect::<Vec<_>>()
    );
    data["availableSkills"] = json!(
        vectocode_core::extensions::scan_skills(&state.db.data_dir, root.as_deref())
            .into_iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
    );
    data["loadedRules"] = json!(rules.into_iter().map(|r| r.source).collect::<Vec<_>>());
    data["envVars"] = json!(env_vars);
    data["shieldMode"] = thread["shieldMode"].clone();
    data["activeWorktree"] = json!(wt);
    Ok(Json(data))
}



pub(crate) async fn get_commands(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let mut cmds = list_commands(&state.db.data_dir, root.as_deref());
    plugins::append_commands(&state.db, &normalize_project_id(pid), &mut cmds)
        .map_err(plugin_error)?;
    cmds.retain(|c| c.source != "compat");
    Ok(Json(json!({ "commands": cmds })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExecuteCommandReq {
    pub(crate) input: String,
    #[serde(default)]
    pub(crate) shell_confirmed: bool,
    pub(crate) composer_shield: Option<String>,
    pub(crate) project_id: Option<String>,
    pub(crate) thread_id: Option<String>,
    pub(crate) worktree: Option<String>,
}

pub(crate) async fn post_execute_command(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExecuteCommandReq>,
) -> ApiResult {
    if let Some((name, args)) = req.input.trim().split_once(char::is_whitespace)
        && name.eq_ignore_ascii_case("/agents")
    {
        return agent_commands::execute(state, &req, args.trim()).await;
    }
    let root = state.project_root(req.project_id.as_deref());
    if normalize_project_id(req.project_id.as_deref()) != "default" && root.is_none() {
        return Err(ApiError::conflict(
            "scope_changed",
            "Reopen this project before running a command.",
        ));
    }
    let ctx = CommandContext {
        db: &state.db,
        settings: &state.settings,
        vault: &state.vault,
        limiter: &state.limiter,
        voice: &state.voice,
        project_id: req.project_id.as_deref(),
        project_root: root.as_deref(),
        thread_id: req.thread_id.as_deref(),
        worktree: req.worktree.as_deref(),
    };
    let result = vectocode_core::commands::execute_command_with_shell_consent(
        &ctx,
        &req.input,
        req.shell_confirmed,
        req.composer_shield.as_deref(),
    )
    .await
    .map_err(|e| ApiError::bad_request("command_error", e))?;
    if result.kind == "pause_goal"
        && let (Some(tid), Some(id)) = (req.thread_id.as_deref(), result.data["runId"].as_str())
    {
        vectocode_core::orchestrator::cancel_thread_run(
            &state.db,
            &state.run_registry,
            &state.events_tx,
            tid,
            id,
        )?;
    }
    if result.kind == "schedule_paused"
        && let Some(id) = result.data["id"].as_str()
    {
        state.schedule_sessions.stop(id).await;
    }
    if result.kind == "review_requested" {
        state.broadcast(json!({ "type": "triage.updated", "projectId": req.project_id }));
    }
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

pub(crate) async fn get_mentions(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let wt = q.get("worktree").map(String::as_str);
    let query = q.get("q").map(String::as_str).unwrap_or("");
    let root = state.project_root(pid);
    let mentions = resolve_mentions(&state.db, &state.settings, pid, root.as_deref(), wt, query);
    Json(json!({ "mentions": mentions }))
}
