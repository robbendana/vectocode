use crate::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SteerReq {
    #[serde(default)]
    content: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default, alias = "steer_id")]
    steer_id: Option<String>,
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default, alias = "executor_model")]
    executor_model: Option<String>,
    #[serde(default, alias = "executor_effort")]
    executor_effort: Option<String>,
    #[serde(default)]
    gear: Option<String>,
    #[serde(default, alias = "shield_mode")]
    shield_mode: Option<String>,
    #[serde(default)]
    worktree: Option<String>,
}

pub(crate) async fn delete_thread_steer(
    State(state): State<Arc<AppState>>,
    UrlPath((id, steer_id)): UrlPath<(String, String)>,
) -> ApiResult {
    if load_thread_json(&state.db, &id)?.is_none() {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    }
    let deleted = delete_queued_steer(&state.db, &id, &steer_id)
        .map_err(|e| ApiError::bad_request("invalid_steer", e))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok(Json(json!({ "ok": true, "deleted": deleted })))
}

pub(crate) async fn post_thread_steer(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<SteerReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    use rusqlite::OptionalExtension;
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    let explicit_mode = req
        .mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());
    let effective_mode = match explicit_mode.as_deref() {
        None | Some("queue") => "queue",
        Some("steer") => "steer",
        Some("send") => "send",
        Some(other) => {
            return Err(ApiError::bad_request(
                "invalid_steer_mode",
                format!("Unsupported steer mode '{other}'. Use queue, steer, or send."),
            ));
        }
    };
    let masker = state.vault.masker();
    if effective_mode == "queue" {
        let masked = masker.mask(&req.content);
        let auto_drain = explicit_mode.as_deref() == Some("queue");
        let queued = queue_steer_message_with_mode(&state.db, &id, &masked, auto_drain)
            .map_err(|e| ApiError::bad_request("invalid_steer", e))?;
        state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
        return Ok((
            StatusCode::ACCEPTED,
            Json(json!({ "ok": true, "mode": "queue", "queued": queued })),
        ));
    }

    // Mode "steer" or "send": atomically claim queued steer (released automatically on Drop if
    // cancel or spawn fails so the user's queued note is NEVER dropped on a 409 conflict).
    let steer_id = req
        .steer_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut claim_guard: Option<SteerClaimGuard> = None;
    let text = if let Some(sid) = steer_id {
        match claim_queued_steer(&state.db, &id, sid).map_err(ApiError::internal)? {
            Some(claim) => {
                let raw = claim.first_content().unwrap_or_default().trim().to_string();
                claim_guard = Some(SteerClaimGuard::new(state.db.clone(), claim));
                masker.mask(&raw)
            }
            None => {
                let existed: bool = state
                    .db
                    .with(|c| {
                        Ok(c.query_row(
                            "SELECT EXISTS(SELECT 1 FROM steering_queue WHERE id = ?1 AND thread_id = ?2)",
                            rusqlite::params![sid, id],
                            |r| r.get(0),
                        )?)
                    })
                    .unwrap_or(false);
                if existed {
                    return Err(ApiError::conflict(
                        "steer_already_delivered",
                        "Queued follow-up was already sent.",
                    ));
                }
                return Err(ApiError::not_found(
                    "steer_not_found",
                    "Queued follow-up was not found.",
                ));
            }
        }
    } else {
        let masked = masker.mask(req.content.trim());
        if masked.trim().is_empty() {
            return Err(ApiError::bad_request(
                "invalid_steer",
                "Steering message cannot be empty.",
            ));
        }
        masked
    };

    // Inspect any active running runs for this thread.
    let active_runs: Vec<(String, String, String, String, String)> = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, gear, provider, model, COALESCE(NULLIF(worktree_label, ''), 'main')
                 FROM runs
                 WHERE thread_id = ?1 AND status = 'running'
                 ORDER BY started_at DESC",
            )?;
            let rows = stmt
                .query_map([&id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let active_primary = active_runs.first().cloned();
    let had_active_run = !active_runs.is_empty();
    if had_active_run {
        for (active_run_id, _, _, _, _) in &active_runs {
            match cancel_thread_run(
                &state.db,
                &state.run_registry,
                &state.events_tx,
                &id,
                active_run_id,
            ) {
                Ok(_) => {}
                Err(OrchError::Conflict(ref msg)) if msg.contains("already ended") => {}
                Err(e) => return Err(e.into()),
            }
        }
        vectocode_core::adapters::evict_warm_worker(&id);
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(1500);
        loop {
            let still_running: bool = state
                .db
                .with(|c| {
                    Ok(c.query_row(
                        "SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id = ?1 AND status = 'running')",
                        [&id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(false))
                })
                .map_err(|e| ApiError::internal(e.to_string()))?;
            if !still_running {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(ApiError::conflict(
                    "run_still_stopping",
                    "The previous run is still stopping. Try again in a moment.",
                ));
            }
            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        }
    }

    let pid = thread["projectId"]
        .as_str()
        .unwrap_or("default")
        .to_string();
    let wt = req
        .worktree
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| active_primary.as_ref().map(|a| a.4.as_str()))
        .unwrap_or_else(|| thread["worktree"].as_str().unwrap_or("main"))
        .to_string();
    let raw_gear = req
        .gear
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| active_primary.as_ref().map(|a| a.1.as_str()))
        .unwrap_or_else(|| thread["gear"].as_str().unwrap_or("Quick"));
    let gear = match raw_gear {
        "Quick" | "VectoFlow" | "Orchestrator" => raw_gear.to_string(),
        _ => "Quick".to_string(),
    };
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| active_primary.as_ref().map(|a| a.3.as_str()))
        .unwrap_or_else(|| thread["model"].as_str().unwrap_or("claude-sonnet-4-6"))
        .to_string();
    let provider = infer_provider_for_model(&model, req.provider.as_deref());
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
        && req.model.is_some()
        && vectocode_core::adapters::is_agy_orchestrator_model(&model)
    {
        executor_model.clear();
        executor_effort.clear();
    }
    if let Err(msg) = vectocode_core::orchestrator::validate_planner_executor_pairing(
        &gear,
        &model,
        &executor_model,
    ) {
        return Err(ApiError::bad_request("invalid_model_pairing", msg));
    }
    let shield_mode = req
        .shield_mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["shieldMode"].as_str().unwrap_or("Balanced"))
        .to_string();
    let token_budget = vectocode_core::adapters::model_budget_for(&provider, &model).tokens;
    let root = state.project_root(Some(&pid));
    let exec_prompt = if had_active_run {
        format!(
            "[Mid-run redirect] The previous run was stopped so you can pivot immediately. Earlier partial file edits may already exist in the workspace—inspect the current workspace state before editing, then follow this updated instruction:\n\n{text}"
        )
    } else {
        text.clone()
    };

    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let user_meta = json!({
        "mentions": [],
        "steered": had_active_run,
    });
    let user_message = json!({
        "id": user_msg_id,
        "threadId": id,
        "role": "user",
        "kind": "chat",
        "content": text,
        "meta": user_meta,
        "createdAt": ts_to_iso(now)
    });

    let params = ThreadRunParams {
        director: None,
        db: state.db.clone(),
        settings: state.settings.clone(),
        vault: state.vault.clone(),
        registry: state.run_registry.clone(),
        events_tx: state.events_tx.clone(),
        project_id: pid,
        project_root: root,
        thread_id: id.clone(),
        worktree: wt,
        gear,
        provider,
        model,
        effort,
        executor_model,
        executor_effort,
        shield_mode,
        prompt: exec_prompt,
        token_budget,
        simulate_tokens: 0,
        user_message: Some(RunUserMessage {
            id: user_msg_id,
            content: text,
            metadata: user_meta,
        }),
        handoff: None,
        routing: None,
        auto_drain_depth: 0,
    };
    let run = spawn_thread_run(params)?;
    if let Some(guard) = claim_guard.take() {
        let run_id = run["id"].as_str().unwrap_or("promoted");
        if let Err(err) = guard.commit(run_id) {
            tracing::warn!(
                error = %err,
                run_id = %run_id,
                "failed to finalize steer claim after spawning redirected run"
            );
        }
    }
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "ok": true,
            "mode": effective_mode,
            "run": run,
            "message": user_message,
        })),
    ))
}
