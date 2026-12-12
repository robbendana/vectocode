use super::{
    ApiError, ApiResult, AppState, Arc, Deserialize, HiveRunParams, Json, Router, State,
    StatusCode, UrlPath, Value, get, json, post,
};
use vectocode_core::fleet::{self, Request, Start};

pub(super) fn router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/threads/{thread}/runs/{id}/plan",
            get(plan).post(approve),
        )
        .route("/api/fleet/preview", post(preview))
        .route("/api/fleet/start", post(start))
        .route("/api/fleet/runs/{id}", get(detail))
        .route("/api/fleet/runs/{id}/workers/{worker}/stop", post(stop))
}

async fn plan(
    State(s): State<Arc<AppState>>,
    UrlPath((thread, id)): UrlPath<(String, String)>,
) -> ApiResult {
    Ok(Json(s.run_registry.plan_status(&s.db, &thread, &id)?))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct PlanApproval {
    approval_id: String,
    confirmed: bool,
}

async fn approve(
    State(s): State<Arc<AppState>>,
    UrlPath((thread, id)): UrlPath<(String, String)>,
    Json(req): Json<PlanApproval>,
) -> ApiResult {
    if !req.confirmed {
        return Err(ApiError::conflict(
            "plan_confirmation",
            "Confirm the plan before continuing.",
        ));
    }
    s.run_registry
        .approve_plan(&thread, &id, &req.approval_id)?;
    Ok(Json(json!({"status":"approved","runId":id})))
}

fn params(state: &AppState, project: &str, thread: &str, goal: &str) -> HiveRunParams {
    HiveRunParams {
        db: state.db.clone(),
        settings: state.settings.clone(),
        vault: state.vault.clone(),
        limiter: state.limiter.clone(),
        registry: state.run_registry.clone(),
        events_tx: state.events_tx.clone(),
        project_id: project.into(),
        project_root: state.project_root(Some(project)),
        thread_id: thread.into(),
        goal: goal.into(),
        workers: vec![],
    }
}

async fn preview(State(s): State<Arc<AppState>>, Json(req): Json<Request>) -> ApiResult {
    let p = params(&s, &req.project_id, &req.thread_id, &req.goal);
    Ok(Json(s.fleet.preview(&p, req).await?))
}
async fn start(
    State(s): State<Arc<AppState>>,
    Json(req): Json<Start>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let p = params(&s, &req.project_id, &req.thread_id, "");
    let run = s.fleet.start(p, req).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({"run":run}))))
}
async fn detail(State(s): State<Arc<AppState>>, UrlPath(id): UrlPath<String>) -> ApiResult {
    fleet::detail(&s.db, &id)?
        .map(Json)
        .ok_or_else(|| ApiError::not_found("fleet_missing", "This Fleet run is unavailable."))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Stop {
    project_id: String,
    thread_id: String,
    confirmed: bool,
}
async fn stop(
    State(s): State<Arc<AppState>>,
    UrlPath((id, worker)): UrlPath<(String, String)>,
    Json(req): Json<Stop>,
) -> ApiResult {
    if !req.confirmed {
        return Err(ApiError::conflict(
            "fleet_confirmation",
            "Confirm the worker to stop.",
        ));
    }
    s.fleet
        .stop(&id, &worker, &req.project_id, &req.thread_id)?;
    Ok(Json(json!({"ok":true,"runId":id,"workerId":worker})))
}
