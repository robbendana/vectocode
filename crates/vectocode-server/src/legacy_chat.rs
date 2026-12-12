//! Blocking compatibility response for POST /messages. Launch through the same
//! registry, checkout guards, usage and revision checks as POST /runs.
use super::*;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

pub(super) async fn submit(
    state: Arc<AppState>,
    id: String,
    req: PostRunReq,
    stream: bool,
) -> ApiResult<Response> {
    // The on-screen plan gate must return its run ID before waiting for a decision.
    let asynchronous = stream || req.require_plan_approval;
    let mut events = state.events_tx.subscribe();
    let (status, Json(accepted)) =
        start_streaming_thread_run(state.clone(), id.clone(), req).await?;
    if asynchronous || accepted["run"]["reused"] == true {
        return Ok((status, Json(accepted)).into_response());
    }
    let run = accepted["run"]["id"]
        .as_str()
        .ok_or_else(|| ApiError::internal("Run identifier missing."))?;
    let deadline = Instant::now() + Duration::from_secs(60);
    let mut result = Value::Null;
    loop {
        match timeout_at(deadline, events.recv()).await {
            Ok(Ok(event)) => {
                if event["runId"] == run
                    && event["threadId"] == id
                    && matches!(
                        event["type"].as_str(),
                        Some("run.completed" | "run.canceled" | "run.error")
                    )
                {
                    result = event;
                    break;
                }
            }
            Ok(Err(broadcast::error::RecvError::Lagged(_))) => continue,
            _ => break,
        }
        if Instant::now() >= deadline {
            break;
        }
    }

    // Match by the persisted final_message_id. An unrelated assistant response
    // or a compaction message in the same chat can never satisfy this request.
    let (outcome, output, message) = state.db.with(|conn| {
        Ok(conn.query_row(
            "SELECT r.status, r.output_text, m.id, m.content, m.kind, m.metadata_json, m.created_at
             FROM runs r LEFT JOIN messages m ON m.id = r.final_message_id
             AND m.thread_id = r.thread_id AND m.role = 'assistant'
             WHERE r.id = ?1 AND r.thread_id = ?2",
            rusqlite::params![run, id],
            |row| {
                let message = if let Some(mid) = row.get::<_, Option<String>>(2)? {
                    let meta: Value = serde_json::from_str(&row.get::<_, String>(5)?).unwrap_or_default();
                    json!({"id":mid, "threadId":id, "role":"assistant", "content":row.get::<_, String>(3)?,
                       "kind":row.get::<_, String>(4)?, "meta":meta,"createdAt":ts_to_iso(row.get(6)?)})
                } else {
                    Value::Null
                };
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?, message))
            },
        )?)
    }).map_err(|err| ApiError::internal(err.to_string()))?;
    match outcome.as_str() {
        "running" => {
            // Preserve the synchronous endpoint's time limit. Do not silently
            // leave a paid call active or retry a provider after a lost response.
            cancel_thread_run(&state.db, &state.run_registry, &state.events_tx, &id, run)?;
            return Err(ApiError::service_unavailable(
                "provider_timeout",
                "The response timed out. Cancellation requested.",
            ));
        }
        "canceled" => return Err(ApiError::conflict("run_canceled", "The run was canceled.")),
        "completed" if !message.is_null() => {}
        _ => {
            return Err(ApiError::service_unavailable(
                "provider_failed",
                state.vault.masker().mask(
                    output
                        .as_deref()
                        .unwrap_or("The provider did not complete this turn."),
                ),
            ));
        }
    }
    let thread = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;
    let error = if result.is_null() {
        json!("The completion event was missed. Refresh context for compaction status.")
    } else {
        result["compactionError"].clone()
    };
    Ok(Json(json!({
        "userMessage":accepted["userMessage"], "assistantMessage":message, "thread":thread,
        "runId":run,"autoCompacted":!result["compaction"].is_null(), "compaction":result["compaction"], "compactionError":error
    })).into_response())
}
