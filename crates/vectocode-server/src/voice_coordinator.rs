//! One coordinator per live socket. Keep audio independent of approvals and
//! acknowledgements. No forwarded model arguments authorize a desktop action.
use super::*;
use tokio::sync::mpsc;
use vectocode_core::voice::WorkspaceCall;

type Reply = tokio::sync::oneshot::Sender<Value>;
#[derive(Clone, Default)]
pub(super) struct Desktop(Arc<Mutex<Option<(String, Reply)>>>);
impl Desktop {
    pub(super) fn deliver(&self, id: &str, value: Value) {
        let mut pending = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if pending.as_ref().is_some_and(|(key, _)| key == id)
            && let Some((_, tx)) = pending.take()
        {
            let _ = tx.send(value);
        }
    }
    async fn request(
        &self,
        tx: &mpsc::Sender<WsMessage>,
        sid: &str,
        call: &WorkspaceCall,
    ) -> Value {
        let id = uuid::Uuid::new_v4().to_string();
        let (send, receive) = tokio::sync::oneshot::channel();
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace((id.clone(), send));
        let msg = json!({"type":"voice.control","sessionId":sid,"requestId":id,"tool":call.name,"args":call.args});
        if tx
            .send(WsMessage::Text(msg.to_string().into()))
            .await
            .is_ok()
            && let Ok(Ok(value)) =
                tokio::time::timeout(std::time::Duration::from_secs(45), receive).await
        {
            return value;
        }
        self.deliver(&id, Value::Null);
        json!({"status":"unconfirmed","detail":"The workbench did not confirm this action. Check before retrying."})
    }
}
fn current(state: &AppState, sid: &str) -> bool {
    state.voice.accepts_audio(sid)
        && state.voice.load_config(&state.db).workspace_coordinator
        && vectocode_core::voice::session_request(&state.db, sid, "")
            .ok()
            .flatten()
            .is_some()
}
fn location(state: &AppState, id: &str) -> Option<PathBuf> {
    let path = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT path FROM projects WHERE id=?1 AND archived=0",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?)
        })
        .ok()??;
    let path = PathBuf::from(path).canonicalize().ok()?;
    path.is_dir().then_some(path)
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && s == s.trim()
        && s.len() <= 140
        && !s
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}
fn valid_folder(s: &str) -> bool {
    valid_name(s)
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
}
async fn new_thread(state: &Arc<AppState>, sid: &str, args: &Value) -> Value {
    with_folder_picker(state, sid, args, || {
        pick_folder(Some("Choose the parent folder for the new project")).path
    })
    .await
}

async fn with_folder_picker(
    state: &Arc<AppState>,
    sid: &str,
    args: &Value,
    pick: impl FnOnce() -> Option<String> + Send + 'static,
) -> Value {
    let title = args["title"].as_str().unwrap_or_default();
    let mask = state.vault.masker();
    let cancel = json!({"status":"not_created","detail":"Canceled or unavailable. Do not retry without asking."});
    if !valid_name(title) || mask.mask(title) != title {
        return json!({"status":"ask_for_title"});
    }
    let Some(prompt) = state.computer_consent.get() else {
        return json!({"status":"desktop_required"});
    };
    let Ok(_guard) = state.computer_prompt.try_lock() else {
        return json!({"status":"another_confirmation_pending"});
    };
    let (folder, existing) = match (args["projectId"].as_str(), args["newFolder"].as_str()) {
        (Some(id), None) => {
            let Some(path) = location(state, id) else {
                return json!({"status":"project_unavailable"});
            };
            (path, Some(id))
        }
        (None, Some(name)) if valid_folder(name) && mask.mask(name) == name => {
            let parent = tokio::task::spawn_blocking(pick)
                .await
                .ok()
                .flatten()
                .and_then(|p| PathBuf::from(p).canonicalize().ok());
            let Some(parent) = parent.filter(|p| p.is_dir()) else {
                return cancel;
            };
            (parent.join(name), None)
        }
        _ => return json!({"status":"ask_for_project_or_new_folder_name"}),
    };
    if !current(state, sid) {
        return cancel;
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    let purpose = if existing.is_some() {
        "Existing project"
    } else {
        "Create a new project folder"
    };
    prompt(
        format!(
            "Live Voice · Create chat “{title}” with project defaults?\n{purpose}\n{}\nNo work starts until you review it.",
            folder.display()
        ),
        send,
    );
    if !matches!(
        tokio::time::timeout(std::time::Duration::from_secs(45), receive).await,
        Ok(Ok(true))
    ) || !current(state, sid)
    {
        return cancel;
    }
    let id = if let Some(id) = existing {
        if location(state, id).as_ref() != Some(&folder) {
            return cancel;
        }
        id.to_string()
    } else {
        let Some(parent) = folder.parent() else {
            return cancel;
        };
        if parent.canonicalize().ok().as_deref() != Some(parent)
            || std::fs::create_dir(&folder).is_err()
        {
            return json!({"status":"folder_not_created","detail":"Choose a new name in a writable parent folder."});
        }
        let partial = json!({"status":"folder_created_only"});
        if folder.canonicalize().ok().as_ref() != Some(&folder) || !current(state, sid) {
            return partial;
        }
        let Some(path) = folder.to_str() else {
            return partial;
        };
        let Ok((StatusCode::CREATED, Json(result))) = create_project(
            State(state.clone()),
            Json(CreateProjectReq {
                name: args["newFolder"].as_str().unwrap_or_default().into(),
                path: path.into(),
            }),
        )
        .await
        else {
            return partial;
        };
        let Some(id) = result["project"]["id"].as_str() else {
            return partial;
        };
        id.to_string()
    };
    if !current(state, sid) || location(state, &id).as_ref() != Some(&folder) {
        return json!({"status":"project_present_without_chat"});
    }
    let request = CreateThreadReq {
        project_id: Some(id.clone()),
        title: Some(title.into()),
        gear: None,
        model: None,
        effort: None,
        executor_model: None,
        executor_effort: None,
        worktree: Some("main".into()),
        shield_mode: None,
    };
    match create_thread(State(state.clone()), Json(request)).await {
        Ok((_, Json(result))) => {
            json!({"status":"created","threadId":result["thread"]["id"],"projectId":id,"started":false})
        }
        Err(_) => json!({"status":"project_present_without_chat"}),
    }
}

async fn models() -> Vec<String> {
    tokio::task::spawn_blocking(|| {
        list_providers()
            .providers
            .into_iter()
            .filter(|p| p.installed && p.authenticated)
            .flat_map(|p| {
                p.models
                    .into_iter()
                    .filter(move |m| infer_provider_for_model(m, None) == p.id)
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

// The change is conditional on the exact thread the user reviewed. A
// concurrent launch or change of project/model invalidates the approval.
async fn configure(state: &AppState, sid: &str, args: &Value) -> Value {
    let denied = json!({"status":"unchanged","detail":"Check the idle thread, connected models and approval."});
    let id = args["threadId"].as_str().unwrap_or_default();
    let Ok((pid,title,gear,model,wt,shield,updated))=state.db.with(|c|Ok(c.query_row(
        "SELECT project_id,title,mode,model,worktree_path,shield_mode,updated_at FROM threads WHERE id=?1 AND archived=0 AND NOT EXISTS(SELECT 1 FROM runs WHERE thread_id=?1 AND status='running')",
        [id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,i64>(6)?)))?)) else{return denied};
    let root = location(state, &pid);
    if pid != "default" && root.is_none() {
        return denied;
    }
    let next = match args["mode"].as_str() {
        Some("VectoFleet") => "VectoHive",
        Some("VectoLead" | "VectoDirector" | "VectoConduct") => "Orchestrator",
        Some("VectoSpark") => "Quick",
        None => gear.as_str(),
        _ => return denied,
    };
    let target = args["model"].as_str().unwrap_or(&model);
    if target == model && next == gear {
        return json!({"status":"already_selected"});
    }
    if target != model && !models().await.iter().any(|m| m == target) {
        return denied;
    }
    let permitted = || {
        let resolved = state
            .settings
            .resolve((pid != "default").then_some(&pid), root.as_deref());
        !resolved.provenance.get("model").is_some_and(|v| {
            matches!(v.as_str(), "cli" | "managed") && resolved.effective["model"] != target
        })
    };
    let Some(prompt) = state.computer_consent.get() else {
        return denied;
    };
    let Ok(_guard) = state.computer_prompt.try_lock() else {
        return denied;
    };
    if !permitted() || !current(state, sid) {
        return denied;
    }
    let label = match next {
        "VectoHive" => "VectoFleet",
        "Quick" => "VectoSpark",
        _ => "VectoLead",
    };
    let (tx, rx) = tokio::sync::oneshot::channel();
    let project = root
        .as_ref()
        .and_then(|p| p.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("General");
    prompt(state.vault.masker().mask(&format!("Live Voice · Change the next task in {project} / {title} ({wt})?\n{label} · {target}\nPermissions stay {shield}. No job starts now.")),tx);
    if !matches!(
        tokio::time::timeout(std::time::Duration::from_secs(45), rx).await,
        Ok(Ok(true))
    ) || !current(state, sid)
        || !permitted()
        || root != location(state, &pid)
    {
        return denied;
    }
    let provider = infer_provider_for_model(target, None);
    let changed=state.db.with(|c| Ok(c.execute(
        "UPDATE threads SET mode=?1, model=?2, updated_at=?3,
        provider=CASE WHEN model=?2 THEN provider ELSE ?4 END,context_window=CASE WHEN model=?2 THEN context_window ELSE ?5 END,
        cli_session_id=CASE WHEN model=?2 THEN cli_session_id ELSE '' END,
        context_model=CASE WHEN model=?2 THEN context_model ELSE NULL END,context_provider=CASE WHEN model=?2 THEN context_provider ELSE NULL END
        WHERE id=?6 AND project_id=?7 AND archived=0 AND mode=?8 AND model=?9 AND updated_at=?10 AND worktree_path=?11 AND shield_mode=?12
        AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id=?6 AND status='running')
        AND NOT EXISTS (SELECT 1 FROM projects WHERE id=?7 AND archived=1)",
        rusqlite::params![next,target,now_ms(),provider,model_context_window(target),id,pid,gear,model,updated,wt,shield])?));
    if !matches!(changed, Ok(1)) {
        return denied;
    }
    state.broadcast(json!({"type":"thread.updated","threadId":id}));
    json!({"status":"changed","mode":label,"model":state.vault.masker().mask(target),"started":false})
}

async fn check_project(state: &Arc<AppState>, sid: &str, args: &Value) -> Value {
    let fail = json!({"status":"check_unavailable"});
    let Some(id) = args["threadId"].as_str() else {
        return fail;
    };
    let kind = match args["kind"].as_str() {
        Some("review") => "review",
        Some("security") => "security",
        _ => return fail,
    };
    let find = || {
        state.db.with(|c|Ok(c.query_row("SELECT t.project_id,p.name,t.worktree_path FROM threads t JOIN projects p ON p.id=t.project_id WHERE t.id=?1 AND t.archived=0 AND p.archived=0",[id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?))
    };
    let Ok(identity) = find() else { return fail };
    let (pid, name, wt) = &identity;
    let area = if kind == "review" { "changes" } else { "tree" };
    let Ok(scope) =
        serde_json::from_value(json!({"worktree":wt,"kind":kind,"area":area,"threadId":id}))
    else {
        return fail;
    };
    if !project_checks::guard::confirm(state,format!("Live Voice · Run a local {kind} check for {name} ({wt})? No second model will be called.")).await
       || !current(state,sid)||find().ok().as_ref()!=Some(&identity){return fail}
    let Ok(Json(value)) =
        project_checks::run(State(state.clone()), UrlPath(pid.clone()), Json(scope)).await
    else {
        return fail;
    };
    let r = &value["reports"][0];
    json!({"status":"checked","checkedFiles":r["checked"],"skipped":r["skipped"],"lines":r["lines"],"matches":r["total"],"coverage":"Local rules only. No assurance about unchecked issues."})
}

pub(super) async fn serve(
    state: Arc<AppState>,
    sid: String,
    bridge: RealtimeUpstreamBridge,
    tx: mpsc::Sender<WsMessage>,
    desktop: Desktop,
    mut rx: mpsc::Receiver<Vec<WorkspaceCall>>,
) {
    let mut seen = std::collections::HashSet::new();
    while let Some(calls) = rx.recv().await {
        let mut results = Vec::new();
        for call in calls {
            if !current(&state, &sid) {
                return;
            }
            if !seen.insert(call.id.clone()) {
                continue;
            }
            if seen.len() > 2048 {
                return;
            }
            let value = if !call.args.is_object() || call.args.to_string().len() > 32768 {
                json!({"status":"invalid_arguments"})
            } else {
                match call.name.as_str() {
                    "workspace_status" => state
                        .voice
                        .coordinator_status(&state.db, &sid, &state.vault, &call.args)
                        .unwrap_or_else(|_| json!({"status":"unverified"})),
                    "workspace_read_thread" => state
                        .voice
                        .coordinator_read_thread(&state.db, &sid, &state.vault, &call.args)
                        .unwrap_or_else(|err| {
                            json!({
                                "status": "unavailable",
                                "reason": state.vault.masker().mask(&err.to_string())
                            })
                        }),
                    "workspace_plan" => match state.voice.coordinator_plan(
                        &state.db,
                        &state.settings,
                        &state.vault,
                        &sid,
                        &call.args,
                    ) {
                        Ok(action) => {
                            let msg = json!({"type":"voice.dispatch","sessionId":sid,"clientAction":action});
                            if tx
                                .send(WsMessage::Text(msg.to_string().into()))
                                .await
                                .is_err()
                            {
                                return;
                            }
                            if action["workspace"]["phase"].as_str() == Some("result") {
                                if let Some(steps) = action["workspace"]["steps"].as_array() {
                                    for step in steps {
                                        if let Some(tid) =
                                            step["threadId"].as_str().filter(|s| !s.is_empty())
                                        {
                                            state.broadcast(json!({
                                                "type": "thread.updated",
                                                "threadId": tid
                                            }));
                                        }
                                    }
                                }
                                json!({
                                    "status": "started",
                                    "started": true,
                                    "summary": action["workspace"]["summary"]
                                })
                            } else {
                                json!({"status":"pending_user_review","started":false})
                            }
                        }
                        Err(err) => {
                            let reason = state.vault.masker().mask(&err.to_string());
                            json!({
                                "status": "not_started",
                                "reason": reason,
                                "detail": "Check current threads, instructions, working copies and permissions."
                            })
                        }
                    },
                    "workspace_check" => check_project(&state, &sid, &call.args).await,
                    "workspace_models" => json!({"models":models().await}),
                    "workspace_configure" => {
                        let result = configure(&state, &sid, &call.args).await;
                        if result["status"] == "changed" {
                            let _=tx.send(WsMessage::Text(json!({"type":"voice.workspace_changed","sessionId":sid,"threadId":call.args["threadId"]}).to_string().into())).await;
                        }
                        result
                    }
                    "workspace_new_thread" => {
                        let result = new_thread(&state, &sid, &call.args).await;
                        let _ = tx
                            .send(WsMessage::Text(
                                json!({"type":"voice.workspace_changed","sessionId":sid})
                                    .to_string()
                                    .into(),
                            ))
                            .await;
                        result
                    }
                    "workspace_view"
                    | "workspace_controls"
                    | "workspace_use"
                    | "workspace_open_thread" => {
                        let response = desktop.request(&tx, &sid, &call).await;
                        if response.to_string().len() > 16000 {
                            json!({"status":"unverified"})
                        } else {
                            response
                        }
                    }
                    _ => json!({"status":"unsupported"}),
                }
            };
            if !current(&state, &sid) {
                return;
            }
            results.push((call, value));
        }
        if !results.is_empty() {
            bridge.tool_results(results).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn approved_folder_chat_and_next_mode_are_bound_to_the_call() {
        // The server test suite uses the isolated adapter with one test thread.
        unsafe {
            std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
        }
        let home = std::env::temp_dir().join(format!("vc-voice-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(home.join("ui")).unwrap();
        let state = Arc::new(AppState::new(home.clone(), home.join("ui")).unwrap());
        let approve = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let decision = approve.clone();
        assert!(
            state
                .computer_consent
                .set(Arc::new(move |_, reply| {
                    let _ = reply.send(decision.load(std::sync::atomic::Ordering::SeqCst));
                }))
                .is_ok()
        );
        let provider = "openai_realtime";
        for patch in [
            PatchVoiceConfig {
                provider: Some(provider.into()),
                enabled: Some(true),
                ..Default::default()
            },
            PatchVoiceConfig {
                workspace_coordinator: Some(true),
                expected_provider: Some(provider.into()),
                ..Default::default()
            },
        ] {
            state
                .voice
                .update_config(&state.db, &state.vault, patch)
                .unwrap();
        }
        let sid = state
            .voice
            .start_session(&state.db, &state.vault, None, None, Some(provider))
            .unwrap()
            .state
            .session_id
            .unwrap();
        for name in [
            ".",
            "..",
            "../other",
            "nested/name",
            "a\\b",
            "C:drive",
            "name.",
        ] {
            assert!(!valid_folder(name));
        }
        let args = json!({"title":"First task","newFolder":"Project D"});
        let parent = home.display().to_string();
        let pick = move || Some(parent.clone());
        assert_eq!(
            with_folder_picker(&state, &sid, &args, pick.clone()).await["status"],
            "not_created"
        );
        assert!(!home.join("Project D").exists());
        approve.store(true, std::sync::atomic::Ordering::SeqCst);
        let result = with_folder_picker(&state, &sid, &args, pick.clone()).await;
        assert_eq!(result["status"], "created", "{result}");
        assert!(home.join("Project D").is_dir());
        assert_eq!(
            with_folder_picker(&state, &sid, &args, pick).await["status"],
            "folder_not_created"
        );
        let other = new_thread(
            &state,
            &sid,
            &json!({"title":"Next task","projectId":result["projectId"]}),
        )
        .await;
        assert_eq!(other["status"], "created");
        assert_ne!(other["threadId"], result["threadId"]);
        let tid = &result["threadId"];
        let legacy_dir =
            configure(&state, &sid, &json!({"threadId":tid,"mode":"VectoDirector"})).await;
        assert_eq!(legacy_dir["status"], "changed", "{legacy_dir}");
        assert_eq!(legacy_dir["mode"], "VectoLead");
        for mode in ["VectoFleet", "VectoLead", "VectoSpark"] {
            let r = configure(&state, &sid, &json!({"threadId":tid,"mode":mode})).await;
            assert_eq!(r["status"], "changed", "{r}");
            assert_eq!(r["started"], false);
            assert_eq!(r["mode"], mode);
        }
        let change = json!({"threadId":tid,"mode":"VectoFleet"});
        assert_eq!(
            configure(&state, "ended", &change).await["status"],
            "unchanged"
        );
        approve.store(false, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            configure(&state, &sid, &change).await["status"],
            "unchanged"
        );
        assert_eq!(
            load_thread_json(&state.db, tid.as_str().unwrap())
                .ok()
                .flatten()
                .unwrap()["gear"],
            "Quick"
        );
        drop(state);
        let _ = std::fs::remove_dir_all(home);
    }
}
