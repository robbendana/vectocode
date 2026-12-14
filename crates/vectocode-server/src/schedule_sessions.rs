//! A schedule is a saved definition. Only its confirming window holds the
//! short-lived permission to ask for the next run. No background job is spawned.
use super::{
    ApiError, ApiResult, AppState, CreateThreadReq, Json, PostRunReq, State, UrlPath,
    create_thread, execution_dir, infer_provider_for_model, list_schedules, normalize_project_id,
    now_ms, start_streaming_thread_run,
};
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
use vectocode_core::{
    evidence::checkout_key,
    schedules::{ScheduleItem, next_occurrence},
};

#[derive(Default, Clone)]
pub(super) struct Sessions(Arc<Mutex<HashMap<String, Timer>>>);

struct Timer {
    owner: String,
    expected: ScheduleItem,
    model: String,
    checkout: String,
    remaining: i64,
    next: DateTime<Utc>,
    last_seen: Instant,
    previous_run: Option<String>,
}

impl Timer {
    fn visible(&self) -> Value {
        json!({"model": self.model, "remaining": self.remaining, "nextRunAt": self.next.to_rfc3339()})
    }

    fn live(&self) -> bool {
        self.last_seen.elapsed() < Duration::from_secs(90)
    }
}

impl AppState {
    /// A busy timer can be admitting a run. Do not mistake that for idle.
    pub fn desktop_timer_count(&self) -> Option<usize> {
        let timers = self.schedule_sessions.0.try_lock().ok()?;
        Some(timers.values().filter(|timer| timer.live()).count())
    }

    pub async fn stop_desktop_timers(&self) {
        self.schedule_sessions.0.lock().await.clear();
    }
}

impl Sessions {
    pub(super) async fn stop(&self, id: &str) {
        self.0.lock().await.remove(id);
    }

    pub(super) async fn activity(
        &self,
        state: &AppState,
        items: &[ScheduleItem],
    ) -> ApiResult<Value> {
        let mut timers = self.0.lock().await;
        timers.retain(|_, timer| timer.live());
        let mut result = json!({});
        for item in items {
            let history = state
                .db
                .with(|c| {
                    let mut stmt = c.prepare(
                        "SELECT r.id, r.thread_id, r.status, r.started_at, r.model
                     FROM schedule_runs s JOIN runs r ON r.id = s.run_id
                     WHERE s.schedule_id = ?1 ORDER BY s.started_at DESC LIMIT 10",
                    )?;
                    let rows = stmt.query_map([&item.id], |row| Ok(json!({
                    "id": row.get::<_,String>(0)?, "threadId": row.get::<_,String>(1)?,
                    "status": row.get::<_,String>(2)?, "startedAt": row.get::<_,i64>(3)?,
                    "model": row.get::<_,String>(4)?,
                })))?.collect::<Result<Vec<_>, _>>()?;
                    Ok(rows)
                })
                .map_err(|e| ApiError::internal(e.to_string()))?;
            result[&item.id] = json!({
                "timer": timers.get(&item.id).map(Timer::visible),
                "history": history,
            });
        }
        Ok(result)
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase")]
pub(super) enum Action {
    Run {
        expected: ScheduleItem,
        model: String,
        shield: String,
        confirmed: bool,
    },
    Start {
        expected: ScheduleItem,
        model: String,
        confirmed: bool,
    },
    Poll {
        owner: String,
    },
    Stop {
        owner: String,
    },
}

fn conflict(message: &str) -> ApiError {
    ApiError::conflict("schedule_changed", message)
}

fn check_target(state: &AppState, item: &ScheduleItem, model: &str) -> ApiResult<String> {
    let pid = normalize_project_id(Some(&item.project_id));
    if pid != "default"
        && !state
            .db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT EXISTS(SELECT 1 FROM projects WHERE id = ?1 AND archived = 0)",
                    [&pid],
                    |r| r.get::<_, bool>(0),
                )?)
            })
            .map_err(|e| ApiError::internal(e.to_string()))?
    {
        return Err(conflict("Open the schedule’s project before starting it."));
    }
    let root = state.project_root(Some(&pid));
    let resolved = state.settings.resolve(Some(&pid), root.as_deref());
    if model.trim().is_empty()
        || (resolved
            .provenance
            .get("model")
            .is_some_and(|s| matches!(s.as_str(), "managed" | "cli"))
            && resolved.effective["model"] != model)
    {
        return Err(conflict("Choose an allowed model for this project."));
    }
    let dir = execution_dir(
        &state.db.data_dir,
        Some(&pid),
        root.as_deref(),
        Some(&item.worktree),
    )?;
    checkout_key(&dir).ok_or_else(|| conflict("The scheduled worktree is unavailable."))
}

fn confirm(item: &ScheduleItem, expected: &ScheduleItem, confirmed: bool) -> ApiResult<()> {
    if !confirmed || item != expected {
        return Err(conflict(
            "Review the current task, folder and model before confirming.",
        ));
    }
    Ok(())
}

fn latest_status(state: &AppState, item: &ScheduleItem) -> ApiResult<Option<(String, String)>> {
    use rusqlite::OptionalExtension;
    state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT r.id, r.status FROM schedule_runs s JOIN runs r ON r.id = s.run_id
         WHERE s.schedule_id = ?1 ORDER BY s.started_at DESC LIMIT 1",
                [&item.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
        })
        .map_err(|e| ApiError::internal(e.to_string()))
}

async fn run(
    state: Arc<AppState>,
    item: &ScheduleItem,
    model: String,
    shield: String,
) -> ApiResult<Value> {
    if !matches!(
        shield.as_str(),
        "Plan" | "Guarded" | "Balanced" | "Full Auto"
    ) {
        return Err(conflict("Choose the permissions for this task."));
    }
    if latest_status(&state, item)?.is_some_and(|(_, status)| status == "running") {
        return Err(conflict(
            "This task is already running. Open its history to see progress.",
        ));
    }
    let (_, Json(created)) = create_thread(
        State(state.clone()),
        Json(CreateThreadReq {
            project_id: Some(item.project_id.clone()),
            worktree: Some(item.worktree.clone()),
            title: Some(item.name.clone()),
            gear: Some("Quick".into()),
            model: Some(model.clone()),
            effort: None,
            executor_model: None,
            executor_effort: None,
            shield_mode: Some(shield),
        }),
    )
    .await?;
    let thread_id = created["thread"]["id"]
        .as_str()
        .ok_or_else(|| ApiError::internal("Could not open the scheduled chat."))?;
    let (_, Json(response)) = start_streaming_thread_run(
        state.clone(),
        thread_id.to_owned(),
        PostRunReq {
            goal_id: None,
            director: None,
            documents: vec![],
            reply_to: None,
            media_frames: None,
            media_approval: None,
            independent_review: false,
            reviewer: None,
            require_plan_approval: false,
            content: item.prompt.clone(),
            mentions: vec![],
            gear: Some("Quick".into()),
            provider: Some(infer_provider_for_model(&model, None)),
            model: Some(model),
            effort: None,
            executor_model: None,
            executor_effort: None,
            simulate_tokens: 0,
            handoff: None,
            routing: None,
        },
    )
    .await?;
    let run_id = response["run"]["id"]
        .as_str()
        .ok_or_else(|| ApiError::internal("Could not confirm the scheduled run."))?;
    let now = now_ms();
    state.db.with(|c| {
        let tx = c.unchecked_transaction()?;
        tx.execute("INSERT INTO schedule_runs (run_id, schedule_id, started_at) VALUES (?1, ?2, ?3)", params![run_id, item.id, now])?;
        tx.execute("UPDATE schedules SET run_count = run_count + 1, last_run_at = ?1 WHERE id = ?2", params![now, item.id])?;
        tx.commit()?;
        Ok(())
    }).map_err(|_| ApiError::internal("Run started but the history could not be saved. Check the new chat before retrying."))?;
    Ok(json!({"id": run_id, "threadId": thread_id}))
}

pub(super) async fn handle(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(action): Json<Action>,
) -> ApiResult {
    // Serialize claims with the decision to launch. Two simultaneous ticks
    // can never start the same occurrence, including from separate windows.
    let mut timers = state.schedule_sessions.0.lock().await;
    timers.retain(|_, timer| timer.live());
    let item = list_schedules(&state.db, None)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| {
            ApiError::not_found("missing_schedule", "This schedule no longer exists.")
        })?;
    let now = Utc::now();
    match action {
        Action::Start {
            expected,
            model,
            confirmed,
        } => {
            confirm(&item, &expected, confirmed)?;
            if timers.contains_key(&id) {
                return Err(conflict("This timer is already open. Pause it first."));
            }
            if infer_provider_for_model(&model, None) != "local"
                || model
                    .split_once(':')
                    .is_none_or(|(_, name)| name.trim().is_empty())
            {
                return Err(conflict(
                    "Choose a local model in chat before starting a timer. Timers cannot use a cloud account.",
                ));
            }
            if !(1..=100).contains(&item.max_iterations) {
                return Err(conflict("A timer needs a run limit between 1 and 100."));
            }
            let timer = Timer {
                owner: uuid::Uuid::new_v4().to_string(),
                checkout: check_target(&state, &item, &model)?,
                remaining: item.max_iterations,
                next: next_occurrence(&item, now)?,
                last_seen: Instant::now(),
                previous_run: None,
                expected,
                model,
            };
            let result = json!({"timer": timer.visible(), "owner": timer.owner});
            timers.insert(id, timer);
            Ok(Json(result))
        }
        Action::Run {
            expected,
            model,
            shield,
            confirmed,
        } => {
            confirm(&item, &expected, confirmed)?;
            if timers.contains_key(&id) {
                return Err(conflict("Pause the timer before running a separate task."));
            }
            check_target(&state, &item, &model)?;
            let run = run(state.clone(), &item, model, shield).await?;
            Ok(Json(json!({"run":run})))
        }
        Action::Poll { ref owner } | Action::Stop { ref owner } => {
            if !timers.get(&id).is_some_and(|timer| &timer.owner == owner) {
                return Err(conflict(
                    "The timer stopped. Review the task before starting it again.",
                ));
            }
            // Any failure from this point invalidates the session. Never replay an uncertain result.
            let mut timer = timers.remove(&id).expect("checked above");
            if matches!(action, Action::Stop { .. }) {
                return Ok(Json(json!({"timer": null})));
            }
            confirm(&item, &timer.expected, true)?;
            timer.last_seen = Instant::now();
            let mut launched = None;
            if let Some(previous) = &timer.previous_run {
                match latest_status(&state, &item)? {
                    Some((run_id, status)) if run_id == *previous && status == "running" => {
                        let result = json!({"timer":timer.visible(), "working":true});
                        timers.insert(id, timer);
                        return Ok(Json(result));
                    }
                    Some((run_id, status)) if run_id == *previous && status == "completed" => {
                        timer.previous_run = None
                    }
                    _ => {
                        return Err(conflict(
                            "The last run did not finish successfully. The timer stopped. Check History.",
                        ));
                    }
                }
            }
            if timer.remaining == 0 {
                return Ok(Json(json!({"timer":null})));
            }
            if now >= timer.next {
                if check_target(&state, &item, &timer.model)? != timer.checkout {
                    return Err(conflict("The worktree changed. The timer stopped."));
                }
                timer.next = next_occurrence(&item, now)?;
                let started = run(state.clone(), &item, timer.model.clone(), "Plan".into()).await?;
                timer.previous_run = started["id"].as_str().map(str::to_owned);
                timer.remaining -= 1;
                timer.expected.run_count += 1;
                launched = Some(started);
            }
            let result = json!({"timer":timer.visible(), "run":launched});
            timers.insert(id, timer);
            Ok(Json(result))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vectocode_core::schedules::create_schedule;

    #[tokio::test]
    async fn timer_expires_after_sleep_and_never_overlaps_or_retries_failed_work() {
        let dir = std::env::temp_dir().join(format!("vc-timer-{}", uuid::Uuid::new_v4()));
        let state = Arc::new(AppState::new(dir.clone(), dir.join("missing-ui")).unwrap());
        let item = create_schedule(
            &state.db,
            serde_json::from_value(json!({
                "projectId":"default", "name":"Local check", "kind":"loop", "intervalSecs":5,
                "prompt":"Check changes", "maxIterations":3
            }))
            .unwrap(),
        )
        .unwrap();
        let send = |action| handle(State(state.clone()), UrlPath(item.id.clone()), Json(action));
        let start = || {
            send(Action::Start {
                expected: item.clone(),
                model: "local:fixture".into(),
                confirmed: true,
            })
        };
        let poll = |owner: &Value| {
            send(Action::Poll {
                owner: owner["owner"].as_str().unwrap().to_owned(),
            })
        };
        let Json(first) = start().await.unwrap_or_else(|e| panic!("{}", e.message));
        assert_eq!(state.desktop_timer_count(), Some(1));
        {
            let _in_flight = state.schedule_sessions.0.lock().await;
            assert_eq!(state.desktop_timer_count(), None);
        }
        state.stop_desktop_timers().await;
        assert_eq!(state.desktop_timer_count(), Some(0));
        assert!(poll(&first).await.is_err());
        assert_eq!(list_schedules(&state.db, None).unwrap(), vec![item.clone()]);
        // Simulate the elapsed time on this real timer without a ninety-second wait.
        let Json(owner) = start().await.unwrap_or_else(|e| panic!("{}", e.message));
        {
            let mut timers = state.schedule_sessions.0.lock().await;
            let timer = timers.get_mut(&item.id).unwrap();
            timer.last_seen -= Duration::from_secs(91);
            timer.next = Utc::now() - chrono::Duration::seconds(1);
        }
        assert_eq!(
            poll(&owner).await.unwrap_err().status,
            axum::http::StatusCode::CONFLICT
        );
        assert!(state.schedule_sessions.0.lock().await.is_empty());
        state.db.with(|c| {
            assert_eq!(c.query_row("SELECT COUNT(*) FROM runs",[],|r|r.get::<_,i64>(0))?,0);
            c.execute("INSERT INTO runs(id,thread_id,started_at,status) VALUES ('prior','chat',1,'running')",[])?;
            c.execute("INSERT INTO schedule_runs(run_id,schedule_id,started_at) VALUES('prior',?1,1)",[&item.id])?;
            Ok(())
        }).unwrap();
        for terminal in ["error", "canceled"] {
            let Json(owner) = start().await.unwrap_or_else(|e| panic!("{}", e.message));
            {
                let mut timers = state.schedule_sessions.0.lock().await;
                let timer = timers.get_mut(&item.id).unwrap();
                timer.next = Utc::now() - chrono::Duration::seconds(1);
                timer.previous_run = Some("prior".into());
            }
            let Json(waiting) = poll(&owner)
                .await
                .unwrap_or_else(|e| panic!("{}", e.message));
            assert_eq!(waiting["working"], true);
            assert_eq!(waiting["timer"]["remaining"], 3);
            assert!(waiting["run"].is_null());
            state
                .db
                .with(|c| {
                    c.execute("UPDATE runs SET status=?1 WHERE id='prior'", [terminal])?;
                    Ok(())
                })
                .unwrap();
            let failure = poll(&owner).await.unwrap_err();
            assert_eq!(failure.status, axum::http::StatusCode::CONFLICT);
            assert!(failure.message.contains("did not finish successfully"));
            assert!(state.schedule_sessions.0.lock().await.is_empty());
            assert!(poll(&owner).await.is_err());
            state
                .db
                .with(|c| {
                    assert_eq!(
                        c.query_row("SELECT COUNT(*) FROM runs", [], |r| r.get::<_, i64>(0))?,
                        1
                    );
                    c.execute("UPDATE runs SET status='running' WHERE id='prior'", [])?;
                    Ok(())
                })
                .unwrap();
        }
        drop(state);
        let _ = std::fs::remove_dir_all(dir);
    }
}
