//! Model access reads settings and a local catalog. No provider or MCP calls.
use super::*;
use vectocode_core::connector_grants::{self as grants, Change, NewServer};

fn invalid(reason: impl Into<String>) -> ApiError {
    ApiError::bad_request("connector_access", reason.into())
}

fn root_for(state: &AppState, pid: Option<&str>) -> Result<Option<PathBuf>, ApiError> {
    match pid.filter(|id| !id.is_empty() && *id != "default") {
        Some(id) => state
            .project_root(Some(id))
            .filter(|root| root.is_dir())
            .map(Some)
            .ok_or_else(|| {
                invalid("Project unavailable. Reopen it before changing connector access.")
            }),
        None => Ok(None),
    }
}

pub(super) async fn get_access(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let thread = if let Some(id) = q.get("thread_id") {
        Some(load_thread_json(&state.db, id)?.ok_or_else(|| invalid("Conversation unavailable."))?)
    } else {
        None
    };
    let requested = q
        .get("project_id")
        .map(String::as_str)
        .filter(|id| !id.is_empty() && *id != "default");
    let pid = if let Some(t) = &thread {
        let actual = t["projectId"]
            .as_str()
            .filter(|id| !id.is_empty() && *id != "default");
        if q.contains_key("project_id") && requested != actual {
            return Err(invalid("The conversation belongs to another project."));
        }
        actual
    } else {
        requested
    };
    let root = root_for(&state, pid)?;
    let settings = state.settings.resolve(pid, root.as_deref());
    let model = thread
        .as_ref()
        .and_then(|t| t["model"].as_str())
        .or_else(|| q.get("model").map(String::as_str))
        .filter(|m| !m.trim().is_empty())
        .or_else(|| settings.effective["model"].as_str())
        .unwrap_or_default();
    let selected = thread
        .as_ref()
        .and_then(|t| t["provider"].as_str())
        .or_else(|| q.get("provider").map(String::as_str));
    let provider = match infer_provider_for_model(model, selected).as_str() {
        "antigravity" => "agy".to_owned(),
        "ollama" => "local".to_owned(),
        other => other.to_owned(),
    };
    let mut report =
        grants::report(&state.db, root.as_deref(), &settings, &provider, model).map_err(invalid)?;
    if thread.as_ref().is_some_and(|t| {
        t["shieldMode"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("plan"))
    }) {
        report.restrict_to_plan();
    }
    Ok(Json(json!(report)))
}

pub(super) async fn put_access(
    State(state): State<Arc<AppState>>,
    Json(req): Json<Change>,
) -> ApiResult {
    let root = root_for(&state, req.project_id.as_deref())?;
    let settings = state
        .settings
        .resolve(req.project_id.as_deref(), root.as_deref());
    grants::change(&state.db, root.as_deref(), &settings, req).map_err(invalid)?;
    Ok(Json(json!({"ok":true})))
}

pub(super) async fn add_server(
    State(state): State<Arc<AppState>>,
    Json(req): Json<NewServer>,
) -> ApiResult {
    let root = root_for(&state, req.project_id.as_deref())?;
    let id = grants::create(&state.db, root.as_deref(), req).map_err(invalid)?;
    Ok(Json(json!({"ok":true,"id":id})))
}

pub(super) async fn remove_server(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let root = root_for(&state, pid)?;
    let id = q.get("id").ok_or_else(|| invalid("Choose a connector."))?;
    let fingerprint = q
        .get("fingerprint")
        .ok_or_else(|| invalid("Refresh the connector list."))?;
    grants::remove(&state.db, root.as_deref(), pid, id, fingerprint).map_err(invalid)?;
    Ok(Json(json!({"ok":true})))
}
