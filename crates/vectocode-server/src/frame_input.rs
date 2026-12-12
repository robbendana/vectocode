//! Bind selected JPEGs to the same visible chat, provider and checkout.
//! This route cannot queue a separate planner, assistant or fallback.
use super::{
    ApiError, ApiResult, AppState, Arc, Json, PostRunReq, Query, State, UrlPath, Value, json,
    load_thread_json,
};
use serde::Deserialize;
use vectocode_core::adapters::images::{self, ApprovedFrames, Capability};

#[derive(Deserialize)]
pub(super) struct Selection {
    provider: String,
    model: String,
    gear: String,
}

async fn capability(
    state: &AppState,
    thread: &Value,
    selected: &Selection,
) -> Result<Capability, ApiError> {
    let pid = thread["projectId"].as_str().unwrap_or("default");
    let root = state.project_root(Some(pid));
    if thread["archived"] == true || pid != "default" && root.is_none() {
        return Err(ApiError::conflict(
            "inactive_task",
            "Open the existing chat in its original project.",
        ));
    }
    let settings = state.settings.resolve(Some(pid), root.as_deref());
    for (name, current) in [("model", "model"), ("shieldMode", "shieldMode")] {
        if settings
            .provenance
            .get(name)
            .is_some_and(|v| matches!(v.as_str(), "cli" | "managed"))
            && settings.effective[name] != thread[current]
        {
            return Err(ApiError::conflict(
                "media_policy",
                "This chat conflicts with a managed setting. Check the approved model and permissions.",
            ));
        }
    }
    if thread["model"] != selected.model
        || thread["provider"] != selected.provider
        || thread["gear"] != selected.gear
    {
        return Err(ApiError::conflict(
            "media_scope",
            "The model or mode changed. Re-open this conversation before sharing frames.",
        ));
    }
    let endpoint = if selected.provider == "local" {
        let mut env = state
            .settings
            .env_with_provenance(root.as_deref())
            .into_iter()
            .map(|(k, v, _)| (k, v))
            .collect::<Vec<_>>();
        env.extend(state.vault.runtime_env_map(Some(pid)));
        vectocode_core::orchestrator::resolve_local_endpoint_url(
            &settings,
            &env,
            &selected.provider,
            &selected.model,
        )
        .await
    } else {
        None
    };
    Ok(images::capability(
        &selected.provider,
        &selected.model,
        &selected.gear,
        endpoint.as_deref(),
    )
    .await)
}

pub(super) async fn inspect(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(selected): Query<Selection>,
) -> ApiResult {
    let thread = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;
    Ok(Json(json!(capability(&state, &thread, &selected).await?)))
}

pub(super) async fn prepare(
    state: &AppState,
    thread: &Value,
    req: &mut PostRunReq,
) -> Result<Option<ApprovedFrames>, ApiError> {
    if req.media_frames.is_none() && req.media_approval.is_none() {
        return Ok(None);
    }
    let error = || {
        ApiError::bad_request(
            "media_approval",
            "Confirm specific frames in Spark for this task, working copy, provider and model.",
        )
    };
    let approval = req.media_approval.take().ok_or_else(error)?;
    let frames = req.media_frames.take().ok_or_else(error)?;
    if !approval.confirmed
        || req.require_plan_approval
        || req.handoff.is_some()
        || req.routing.is_some()
        || req.gear.as_deref() != Some("Quick")
        || req.model.as_ref() != Some(&approval.model)
        || req.provider.as_ref() != Some(&approval.provider)
        || thread["id"] != approval.thread_id
        || thread["worktree"] != approval.worktree
        || thread["projectId"].as_str().unwrap_or("default") != approval.project_id
    {
        return Err(error());
    }
    let cap = capability(
        state,
        thread,
        &Selection {
            provider: approval.provider.clone(),
            model: approval.model.clone(),
            gear: "Quick".into(),
        },
    )
    .await?;
    if !cap.supported {
        return Err(ApiError::bad_request("media_unsupported", cap.reason));
    }
    ApprovedFrames::new(frames, approval, &cap)
        .map(Some)
        .map_err(|e| ApiError::bad_request("media_invalid", e))
}
