use crate::*;

// =========================================================================
// 4. VectoHive & Work Triage
// =========================================================================

pub(crate) async fn get_hive_posts(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = normalize_project_id(q.get("project_id").map(String::as_str));
    let since: i64 = q.get("since").and_then(|s| s.parse().ok()).unwrap_or(0);
    let posts =
        list_hive_posts(&state.db, &pid, since).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "posts": posts })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateHivePostReq {
    #[serde(default)]
    project_id: Option<String>,
    author: String,
    body: String,
    #[serde(default)]
    thread_id: Option<String>,
}

pub(crate) async fn post_hive_post(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateHivePostReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let tid = req.thread_id.as_deref().map(str::trim).unwrap_or("");
    let masked = state.vault.masker().mask(&req.body);
    let post = create_hive_post(&state.db, &pid, tid, &req.author, &masked)?;
    let val = serde_json::to_value(&post).unwrap_or_default();
    state.broadcast(json!({ "type": "hive.post", "post": val }));
    Ok((StatusCode::CREATED, Json(json!({ "post": val }))))
}

pub(crate) async fn get_hive_leases(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = normalize_project_id(q.get("project_id").map(String::as_str));
    let leases = list_leases(&state.db, &pid).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "leases": leases })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AcquireLeaseReq {
    #[serde(default)]
    project_id: Option<String>,
    owner: String,
    path_prefix: String,
    #[serde(default)]
    worktree: Option<String>,
}

pub(crate) async fn post_hive_lease(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AcquireLeaseReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let wt = req.worktree.as_deref().map(str::trim).unwrap_or("");
    let lease = acquire_lease(&state.db, &pid, &req.owner, &req.path_prefix, wt)?;
    Ok((StatusCode::CREATED, Json(json!({ "lease": lease }))))
}

pub(crate) async fn delete_hive_lease(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    if !release_lease(&state.db, &id)? {
        return Err(ApiError::not_found(
            "lease_not_found",
            "This folder is no longer reserved.",
        ));
    }
    Ok(Json(json!({ "ok": true, "id": id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PostHiveRunReq {
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
    goal: String,
    workers: Vec<HiveWorkerSpec>,
}

pub(crate) async fn post_hive_run(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PostHiveRunReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let tid = req
        .thread_id
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let root = state.project_root(Some(&pid));
    let run = start_hive_run(HiveRunParams {
        db: state.db.clone(),
        settings: state.settings.clone(),
        vault: state.vault.clone(),
        limiter: state.limiter.clone(),
        registry: state.run_registry.clone(),
        events_tx: state.events_tx.clone(),
        project_id: pid,
        project_root: root,
        thread_id: tid,
        goal: req.goal,
        workers: req.workers,
    })?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "run": run }))))
}

pub(crate) async fn get_work_triage(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let items = reviewable_triage_items(&state.db, pid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TriageActionReq {
    review_token: Option<String>,
    action: String,
    #[serde(default)]
    note: String,
}

pub(crate) fn answer_pending_request(
    state: &AppState,
    id: &str,
    action: &str,
    note: &str,
    desktop: bool,
    review_token: Option<&str>,
) -> Result<vectocode_core::orchestrator::TriageItem, ApiError> {
    use rusqlite::OptionalExtension;
    let changed = || {
        ApiError::conflict(
            "request_changed",
            "This request is no longer pending in its original chat and working copy. Refresh to continue.",
        )
    };
    let (project, thread, copy) = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT project_id, thread_id, worktree_path FROM triage_items
             WHERE id = ?1 AND decision IN ('', 'pending')",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(changed)?;
    // The guarded update checks the same owner, working copy and pending state
    // under the database write lock. A late retry must never undo a decision.
    let note = state.vault.masker().mask(note);
    let result = if desktop {
        apply_pending_desktop_triage_action(
            &state.db,
            id,
            action,
            &note,
            (&project, &thread, &copy),
            review_token,
        )
    } else {
        apply_pending_triage_action(
            &state.db,
            id,
            action,
            &note,
            &project,
            &thread,
            review_token,
        )
    };
    result.map_err(|e| match e {
        OrchError::Invalid(ref text) if text.ends_with("not found.") => changed(),
        OrchError::Conflict(reason) => ApiError::conflict("review_changed", reason),
        _ => e.into(),
    })
}

pub(crate) async fn post_triage_action(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<TriageActionReq>,
) -> ApiResult {
    let item = answer_pending_request(
        &state,
        &id,
        &req.action,
        &req.note,
        true,
        req.review_token.as_deref(),
    )?;
    state.broadcast(json!({ "type": "triage.updated", "projectId": item.project_id }));
    Ok(Json(json!({ "item": item })))
}
