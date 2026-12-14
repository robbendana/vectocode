use crate::*;

// =========================================================================
// 5. Slash Commands & Mentions
// =========================================================================

pub(crate) fn plugin_error(error: PluginError) -> ApiError {
    match error {
        PluginError::Changed => ApiError::conflict("plugin_changed", error.to_string()),
        PluginError::Invalid(message) => ApiError::bad_request("invalid_plugin", message),
        PluginError::Storage(_) => ApiError::internal(error.to_string()),
    }
}

pub(crate) async fn get_plugins(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = normalize_project_id(q.get("project_id").map(String::as_str));
    let plugins = plugins::list(&state.db, &pid).map_err(plugin_error)?;
    Ok(Json(json!({ "plugins": plugins })))
}

pub(crate) async fn post_plugins(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
    let req: plugins::Change = serde_json::from_value(body).map_err(|_| {
        ApiError::bad_request("invalid_plugin", "Use format 1 with prompt commands and skills only. Scripts, hooks, tools and unknown fields are not supported.")
    })?;
    let pid = req.project_id.clone();
    let scope = req.scope.clone();
    let root = state.project_root(Some(&pid));
    let existing = list_commands(&state.db.data_dir, root.as_deref());
    plugins::change(&state.db, req, &state.vault.masker(), &existing).map_err(plugin_error)?;
    state.broadcast(json!({ "type": "plugins.updated", "projectId": pid, "scope": scope }));
    Ok(Json(json!({ "ok": true })))
}

// =========================================================================
// 9. Extensions, Hooks, Schedules & Artifacts
// =========================================================================

pub(crate) async fn get_ext_mcp(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    let mcp = get_mcp_config(&state.db.data_dir, root.as_deref(), &resolved);
    Json(serde_json::to_value(mcp).unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PutMcpReq {
    scope: String,
    project_id: Option<String>,
    mcp_servers: Value,
}

pub(crate) async fn put_ext_mcp(State(state): State<Arc<AppState>>, Json(req): Json<PutMcpReq>) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    vectocode_core::connector_grants::replace(
        &state.db,
        root.as_deref(),
        req.project_id.as_deref(),
        &req.scope,
        req.mcp_servers,
    )
    .map_err(|e| ApiError::bad_request("mcp_error", e))?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_ext_skills(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let skills = scan_skills(&state.db.data_dir, root.as_deref());
    Json(json!({ "skills": skills }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateSkillReq {
    #[serde(default = "default_global_scope")]
    scope: String,
    project_id: Option<String>,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    instructions: String,
}

pub(crate) fn default_global_scope() -> String {
    "global".to_string()
}

pub(crate) async fn post_ext_skill(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateSkillReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let root = state.project_root(req.project_id.as_deref());
    let skill = create_skill(
        &state.db.data_dir,
        root.as_deref(),
        &req.scope,
        &req.name,
        &req.description,
        &req.instructions,
    )
    .map_err(|e| ApiError::bad_request("skill_error", e))?;
    let skills = scan_skills(&state.db.data_dir, root.as_deref());
    Ok((
        StatusCode::CREATED,
        Json(json!({ "skill": skill, "skills": skills })),
    ))
}

pub(crate) async fn delete_ext_skill(
    State(state): State<Arc<AppState>>,
    UrlPath((scope, slug)): UrlPath<(String, String)>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let deleted = delete_skill(&state.db.data_dir, root.as_deref(), &scope, &slug)
        .map_err(|e| ApiError::bad_request("skill_error", e))?;
    let skills = scan_skills(&state.db.data_dir, root.as_deref());
    Ok(Json(json!({ "deleted": deleted, "skills": skills })))
}

pub(crate) async fn get_ext_rules(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let rules = list_rules(&state.db.data_dir, root.as_deref());
    Json(json!({ "rules": rules }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PutRuleReq {
    project_id: Option<String>,
    source: String,
    content: String,
}

pub(crate) async fn put_ext_rules(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PutRuleReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    save_rule(
        &state.db.data_dir,
        root.as_deref(),
        &req.source,
        &req.content,
    )
    .map_err(|e| ApiError::bad_request("rule_error", e))?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_ext_memory(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = normalize_project_id(q.get("project_id").map(String::as_str));
    let mut content =
        get_project_memory(&state.db, &pid).map_err(|e| ApiError::internal(e.to_string()))?;
    if content.is_empty() && pid == "default" {
        content = get_project_memory(&state.db, "global").unwrap_or_default();
    }
    Ok(Json(json!({ "projectId": pid, "content": content })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PutMemoryReq {
    #[serde(default)]
    project_id: Option<String>,
    content: String,
}

pub(crate) async fn put_ext_memory(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PutMemoryReq>,
) -> ApiResult {
    let pid = normalize_project_id(req.project_id.as_deref());
    set_project_memory(&state.db, &pid, &req.content)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn get_hooks(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    let hooks_obj = resolved.effective["hooks"].clone();
    let disable_all = hooks_obj["disableAllHooks"].as_bool().unwrap_or(false);
    let mut events_map = serde_json::Map::new();
    for ev in HOOK_EVENTS {
        events_map.insert(
            ev.to_string(),
            hooks_obj.get(ev).cloned().unwrap_or_else(|| json!([])),
        );
    }
    Json(json!({
        "disableAllHooks": disable_all,
        "hooks": Value::Object(events_map)
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PutHooksReq {
    scope: String,
    project_id: Option<String>,
    disable_all_hooks: Option<bool>,
    hooks: Option<Value>,
}

pub(crate) async fn put_hooks(State(state): State<Arc<AppState>>, Json(req): Json<PutHooksReq>) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    let mut hooks_patch = serde_json::Map::new();
    if let Some(d) = req.disable_all_hooks {
        hooks_patch.insert("disableAllHooks".into(), json!(d));
    }
    if let Some(obj) = req.hooks.and_then(|v| v.as_object().cloned()) {
        for (k, v) in obj {
            hooks_patch.insert(k, v);
        }
    }
    state.settings.update_scope(
        &req.scope,
        req.project_id.as_deref(),
        root.as_deref(),
        &json!({ "hooks": Value::Object(hooks_patch) }),
    )?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TestHookReq {
    project_id: Option<String>,
    worktree: Option<String>,
    event: String,
    command: String,
}

pub(crate) async fn post_hooks_test(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TestHookReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    let cwd = execution_dir(
        &state.db.data_dir,
        req.project_id.as_deref(),
        root.as_deref(),
        req.worktree.as_deref(),
    )
    .map_err(|err| ApiError::conflict("workspace_unavailable", err.to_string()))?;
    let mut env_vars: Vec<(String, String)> = state
        .settings
        .env_with_provenance(root.as_deref())
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect();
    env_vars.extend(state.vault.runtime_env_map(req.project_id.as_deref()));
    let masker = state.vault.masker();

    let res = run_hook_command(&cwd, &req.event, &req.command, &env_vars, 30, &masker);
    Ok(Json(json!({
        "exitCode": res.exit_code,
        "blocked": res.blocked,
        "stdout": res.stdout,
        "stderr": res.stderr
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReviewHookReq {
    project_id: Option<String>,
    worktree: Option<String>,
    event: String,
    tool_name: String,
    #[serde(default)]
    tool_input: Value,
}

pub(crate) async fn post_hooks_review(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ReviewHookReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    let resolved = state
        .settings
        .resolve(req.project_id.as_deref(), root.as_deref());

    // Check explicit permissions.deny first
    let deny_rules: Vec<String> = resolved.effective["permissions"]["deny"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let input_str = req.tool_input.to_string();
    for rule in &deny_rules {
        if rule.contains(".env")
            && input_str.contains(".env")
            && !input_str.contains(".env.example")
        {
            return Ok(Json(json!({
                "decision": "deny",
                "blocked": true,
                "reason": format!("Blocked by Safety Shield deny rule: {rule}")
            })));
        }
    }

    let disable_all = resolved.effective["hooks"]["disableAllHooks"]
        .as_bool()
        .unwrap_or(false);
    if !disable_all {
        let event_key = if req.event == "PostToolUse" {
            "PostToolUse"
        } else {
            "PreToolUse"
        };
        let hooks = parse_hook_definitions(&resolved.effective["hooks"][event_key]);
        let cwd = execution_dir(
            &state.db.data_dir,
            req.project_id.as_deref(),
            root.as_deref(),
            req.worktree.as_deref(),
        )
        .map_err(|err| ApiError::conflict("workspace_unavailable", err.to_string()))?;
        let mut env_vars = vec![
            ("VECTOCODE_TOOL_NAME".to_string(), req.tool_name.clone()),
            ("VECTOCODE_TOOL_INPUT".to_string(), input_str),
        ];
        env_vars.extend(
            state
                .settings
                .env_with_provenance(root.as_deref())
                .into_iter()
                .map(|(k, v, _)| (k, v)),
        );
        let masker = state.vault.masker();
        for hook in hooks.into_iter().filter(|h| h.enabled) {
            if hook.matcher != "*" && !req.tool_name.contains(&hook.matcher) {
                continue;
            }
            let r = run_hook_command(
                &cwd,
                event_key,
                &hook.command,
                &env_vars,
                hook.timeout_secs,
                &masker,
            );
            if r.blocked {
                return Ok(Json(json!({
                    "decision": "deny",
                    "blocked": true,
                    "reason": if r.stderr.trim().is_empty() { r.stdout } else { r.stderr }
                })));
            }
        }
    }

    Ok(Json(json!({
        "decision": "allow",
        "blocked": false,
        "reason": ""
    })))
}

pub(crate) async fn get_schedules(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let schedules =
        list_schedules(&state.db, pid).map_err(|e| ApiError::internal(e.to_string()))?;
    let activity = state.schedule_sessions.activity(&state, &schedules).await?;
    Ok(Json(
        json!({ "schedules": schedules, "activity": activity }),
    ))
}

pub(crate) async fn post_schedule(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateScheduleInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let schedule = create_schedule(&state.db, req)?;
    Ok((StatusCode::CREATED, Json(json!({ "schedule": schedule }))))
}

pub(crate) async fn patch_schedule(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchScheduleInput>,
) -> ApiResult {
    state.schedule_sessions.stop(&id).await;
    let schedule = update_schedule(&state.db, &id, req)?;
    Ok(Json(json!({ "schedule": schedule })))
}

pub(crate) async fn delete_schedule_handler(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    state.schedule_sessions.stop(&id).await;
    let _deleted = delete_schedule(&state.db, &id).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "id": id })))
}


// =========================================================================
// 11c. Desktop Computer Use, Connectors Hub & Built-in MCP
// =========================================================================

pub(crate) fn api_base_url_from_headers(headers: &HeaderMap) -> String {
    if let Some(host) = headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("http://{host}");
    }
    if let Ok(url) = std::env::var("VECTOCODE_API_URL") {
        let trimmed = url.trim().trim_end_matches('/');
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    let port = std::env::var("VECTOCODE_PORT")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "4177".to_string());
    format!("http://127.0.0.1:{port}")
}

pub(crate) async fn get_computer_status() -> Json<Value> {
    let st = computer::status();
    Json(serde_json::to_value(st).unwrap_or_else(|_| json!({})))
}

pub(crate) async fn get_computer_screenshot() -> ApiResult {
    let shot = computer::screenshot_png_base64()
        .await
        .map_err(|m| ApiError::service_unavailable("computer_screenshot_failed", m))?;
    Ok(Json(
        serde_json::to_value(shot).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn get_computer_windows() -> ApiResult {
    let windows = computer::list_windows()
        .await
        .map_err(|m| ApiError::service_unavailable("computer_windows_failed", m))?;
    Ok(Json(json!({ "windows": windows })))
}

pub(crate) async fn post_computer_action(
    State(state): State<Arc<AppState>>,
    Json(req): Json<computer::ComputerActionReq>,
) -> ApiResult {
    let resolved = state.settings.resolve(None, None);
    let default_shield = resolved.effective["shieldMode"]
        .as_str()
        .unwrap_or("Balanced");
    let res = computer::perform_action(req, default_shield)
        .await
        .map_err(|m| ApiError::bad_request("computer_action_failed", m))?;
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn get_connectors(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    let list = connectors::list_connectors(
        &state.db,
        &state.vault,
        &state.db.data_dir,
        root.as_deref(),
        &resolved,
    );
    Json(json!({ "connectors": list }))
}

pub(crate) async fn post_connector_connect(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    headers: HeaderMap,
    body: Option<Json<connectors::ConnectConnectorReq>>,
) -> ApiResult {
    let req = body
        .map(|Json(r)| r)
        .unwrap_or(connectors::ConnectConnectorReq {
            fields: HashMap::new(),
        });
    let base_url = api_base_url_from_headers(&headers);
    let res = connectors::connect_connector(
        &state.db,
        &state.vault,
        &state.db.data_dir,
        &base_url,
        &id,
        req,
    )
    .await
    .map_err(|m| ApiError::bad_request("connector_connect_failed", m))?;
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn post_connector_test(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let res = connectors::test_connector(&state.db, &state.vault, &state.db.data_dir, &id)
        .await
        .map_err(|m| ApiError::bad_request("connector_test_failed", m))?;
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn post_connector_disconnect(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let disconnected = connectors::disconnect_connector(&state.vault, &state.db.data_dir, &id)
        .map_err(|m| ApiError::bad_request("connector_disconnect_failed", m))?;
    if id == "mcp_builtin" {
        vectocode_core::connector_grants::forget(&state.db, "global", None, "vectocode-tools")
            .map_err(ApiError::internal)?;
    }
    Ok(Json(json!({ "ok": true, "disconnected": disconnected })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConnectorActionReq {
    action: String,
    params: Option<Value>,
}

pub(crate) async fn post_connector_action(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<ConnectorActionReq>,
) -> ApiResult {
    let result = connectors::run_connector_action(
        &state.db,
        &state.vault,
        &id,
        &req.action,
        req.params.unwrap_or_else(|| json!({})),
    )
    .await
    .map_err(|m| ApiError::bad_request("connector_action_failed", m))?;
    Ok(Json(json!({ "ok": true, "result": result })))
}

pub(crate) async fn post_mcp_builtin(
    State(state): State<Arc<AppState>>,
    Json(mut req): Json<Value>,
) -> Json<Value> {
    // A model cannot grant itself approval or raise its own Shield level.
    let name = req["params"]["name"]
        .as_str()
        .unwrap_or_default()
        .trim()
        .to_owned();
    let computer = name.starts_with("computer_");
    if req["method"] == "tools/call" && (computer || name.starts_with("browser_")) {
        let denied = |why: &str| {
            Json(json!({"jsonrpc":"2.0","id":req["id"],"result":{
            "isError":true,"needsConfirmation":true,"content":[{"type":"text","text":why}]}}))
        };
        let registered = || connectors::builtin_registered(&state.db.data_dir);
        if !registered() {
            return denied("Enable built-in tools in Connectors and assign the model first.");
        }
        let policy = state.settings.resolve(None, None);
        if policy.effective["shieldMode"] == "Plan" {
            return denied("Plan mode blocks interactive tools.");
        }
        if !project_checks::guard::permits(&state, &name, &req["params"]["arguments"]).await
            || !registered()
            || state.settings.resolve(None, None).effective["shieldMode"] == "Plan"
        {
            return denied("VectoCheck or your current permissions prevented this action.");
        }
        if computer {
            let Some(prompt) = state.computer_consent.get() else {
                return denied("Computer access requires a desktop confirmation.");
            };
            let Ok(_exclusive) = state.computer_prompt.try_lock() else {
                return denied("Another action is awaiting confirmation.");
            };
            let args = &req["params"]["arguments"];
            let detail = match name.as_str() {
                "computer_screenshot" => {
                    "Share a screenshot of the whole monitor with the requesting model.".to_string()
                }
                "computer_windows" => {
                    "Share open application and window names with the requesting model.".to_string()
                }
                "computer_click" => format!(
                    "Click at ({}, {}) in the foreground application. Double click: {}.",
                    args["x"],
                    args["y"],
                    args.get("doubleClick")
                        .or_else(|| args.get("double_click"))
                        .and_then(Value::as_bool)
                        .unwrap_or_default()
                ),
                "computer_press" => format!("Press {} in the foreground application.", args["key"]),
                "computer_type" => format!(
                    "Type this text into the foreground application: {}",
                    args["text"]
                ),
                _ => return denied("Unknown computer action."),
            };
            if detail.chars().count() > 500 {
                return denied("Split the action into shorter requests for review.");
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            prompt(state.vault.masker().mask(&detail), tx);
            if !matches!(
                tokio::time::timeout(std::time::Duration::from_secs(45), rx).await,
                Ok(Ok(true))
            ) || !registered()
            {
                return denied("Computer action denied or expired.");
            }
        }
        if !req["params"]["arguments"].is_object() {
            req["params"]["arguments"] = json!({});
        }
        let args = &mut req["params"]["arguments"];
        args["approved"] = json!(computer);
        args["shieldMode"] = json!("Balanced");
        args["shield_mode"] = json!("Balanced");
    }
    let ctx = mcp_builtin::McpBuiltinCtx {
        db: &state.db,
        vault: &state.vault,
        settings: &state.settings,
        data_dir: &state.db.data_dir,
        browser: &state.live_browser,
    };
    let resp = mcp_builtin::handle_rpc(req, ctx).await;
    Json(resp)
}
