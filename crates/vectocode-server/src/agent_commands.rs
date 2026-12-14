//! Reach the opt-in engine paths through the existing composer.
use super::{
    ApiError, ApiResult, AppState, ExecuteCommandReq, Json, PostRunReq, RunHandoffReq, State,
    UrlPath, get_run_evidence, infer_provider_for_model, load_thread_json, normalize_project_id,
    start_streaming_thread_run,
};
use serde_json::json;
use std::sync::Arc;
use vectocode_core::evidence::Freshness;
use vectocode_core::routing::{RouteRequest, Target};

fn model_target(id: &str) -> Target {
    Target {
        provider: infer_provider_for_model(id, None),
        model: id.to_owned(),
    }
}

fn usage() -> ApiError {
    ApiError::bad_request(
        "agent_command",
        "Use /agents auto MODEL [MODEL] -- task, /agents plan MODEL build MODEL [MODEL] -- task, /agents evidence RUN, or /agents resume RUN MODEL --stopped -- next step.",
    )
}

pub(super) async fn execute(
    state: Arc<AppState>,
    req: &ExecuteCommandReq,
    input: &str,
) -> ApiResult {
    let id = req
        .thread_id
        .as_deref()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| {
            ApiError::bad_request(
                "choose_thread",
                "Open the conversation you want to work in.",
            )
        })?;
    let Some(thread) = load_thread_json(&state.db, id)? else {
        return Err(ApiError::not_found(
            "thread_not_found",
            "Conversation not found.",
        ));
    };
    if normalize_project_id(req.project_id.as_deref())
        != normalize_project_id(thread["projectId"].as_str())
        || req
            .worktree
            .as_deref()
            .is_some_and(|wt| wt != thread["worktree"])
    {
        return Err(ApiError::conflict(
            "scope_changed",
            "Reopen the task in its selected project and worktree.",
        ));
    }

    let (args, task) = input.split_once(" -- ").unwrap_or((input, ""));
    let words: Vec<_> = args.split_whitespace().collect();
    if let ["evidence", run] = words.as_slice() {
        let Json(data) =
            get_run_evidence(State(state), UrlPath((id.to_owned(), run.to_string()))).await?;
        let freshness: Freshness = serde_json::from_value(data["freshness"].clone())
            .map_err(|_| ApiError::internal("Could not read evidence status."))?;
        let summary = data["gitEvidence"]["summary"].as_str().unwrap_or_default();
        let mut message = match freshness {
            Freshness::Stale | Freshness::Unavailable if !summary.is_empty() => {
                format!(
                    "{} Earlier result only — {summary}",
                    freshness.description()
                )
            }
            _ => format!("{} {summary}", freshness.description()),
        };
        if let Some(workers) = data["workers"].as_array().filter(|w| !w.is_empty()) {
            message =
                "These checks cover separate worktrees. The combined result is unchecked.".into();
            for worker in workers {
                let label = worker["worker"].as_str().unwrap_or("Worker");
                let state = worker["freshness"].as_str().unwrap_or("unavailable");
                let saved = worker["gitEvidence"]["status"]
                    .as_str()
                    .unwrap_or("no check");
                message.push_str(&format!("\n{label} · {state} · saved result {saved}"));
            }
        }
        return Ok(Json(json!({
            "ok":true, "command":"/agents", "kind":"run_evidence",
            "message":message.trim(), "data":data
        })));
    }
    if task.trim().is_empty() {
        return Err(usage());
    }
    let mut request = PostRunReq {
        goal_id: None,
        director: None,
        documents: vec![],
        reply_to: None,
        media_frames: None,
        media_approval: None,
        independent_review: false,
        reviewer: None,
        require_plan_approval: false,
        content: task.to_owned(),
        mentions: vec![],
        gear: Some("Quick".into()),
        provider: None,
        model: None,
        effort: None,
        executor_model: None,
        executor_effort: None,
        routing: None,
        simulate_tokens: 0,
        handoff: None,
    };
    match words.as_slice() {
        ["auto", models @ ..] if !models.is_empty() => {
            request.routing = Some(RouteRequest {
                planner: None,
                pinned: false,
                candidates: models.iter().map(|m| model_target(m)).collect(),
            });
        }
        ["plan", planner, "build", models @ ..] if !models.is_empty() => {
            request.gear = Some("VectoFlow".into());
            request.routing = Some(RouteRequest {
                planner: Some(model_target(planner)),
                pinned: false,
                candidates: models.iter().map(|m| model_target(m)).collect(),
            });
        }
        ["resume", source, id, "--stopped"] => {
            let target = model_target(id);
            request.provider = Some(target.provider);
            request.model = Some(target.model);
            request.handoff = Some(RunHandoffReq {
                request_id: uuid::Uuid::new_v4().to_string(),
                source_run_id: source.to_string(),
                resume_interrupted: true,
                previous_process_stopped: true,
            });
        }
        _ => return Err(usage()),
    }
    let (_, Json(data)) = start_streaming_thread_run(state, id.to_owned(), request).await?;
    let run = &data["run"];
    let decision = run["routing"]["reason"]
        .as_str()
        .unwrap_or("Continuing from the saved stage.");
    let message = format!(
        "{} · {}. {decision}",
        run["id"].as_str().unwrap_or_default(),
        run["model"].as_str().unwrap_or_default()
    );
    Ok(Json(json!({
        "ok":true, "command":"/agents", "kind":"agent_run", "message":message, "data":data
    })))
}
