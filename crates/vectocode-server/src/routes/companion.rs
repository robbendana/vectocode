use crate::*;

// =========================================================================
// 13. Phase 4 Native Desktop Shell & Phone Companion
// =========================================================================

pub(crate) async fn get_desktop_capabilities(State(state): State<Arc<AppState>>) -> Json<Value> {
    let caps = desktop_capabilities(&state.keep_awake);
    Json(serde_json::to_value(caps).unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DesktopFocusReq {
    token: Option<String>,
}

pub(crate) async fn post_desktop_focus(
    State(state): State<Arc<AppState>>,
    body: Option<Json<DesktopFocusReq>>,
) -> Result<Json<Value>, ApiError> {
    let expected = state
        .desktop_focus_token
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let provided = body.and_then(|Json(v)| v.token).unwrap_or_default();
    match expected {
        Some(exp) if !exp.is_empty() && exp == provided => {
            let _ = state.desktop_focus_tx.send(());
            Ok(Json(json!({ "ok": true })))
        }
        _ => Err(ApiError {
            status: StatusCode::FORBIDDEN,
            code: "forbidden",
            message: "Valid desktop instance token is required.".into(),
        }),
    }
}


#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PickFolderReq {
    title: Option<String>,
}

pub(crate) async fn post_system_pick_folder(body: Option<Json<PickFolderReq>>) -> Json<Value> {
    let title = body.and_then(|Json(v)| v.title);
    let res = tokio::task::spawn_blocking(move || pick_folder(title.as_deref()))
        .await
        .unwrap_or(vectocode_core::companion::PickFolderResult {
            canceled: true,
            path: None,
        });
    Json(serde_json::to_value(res).unwrap_or_default())
}

pub(crate) async fn post_system_pick_files(body: Option<Json<PickFolderReq>>) -> Json<Value> {
    let title = body.and_then(|Json(v)| v.title);
    let paths = tokio::task::spawn_blocking(move || pick_files(title.as_deref()))
        .await
        .unwrap_or_default();
    Json(json!({ "canceled": paths.is_empty(), "paths": paths }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenExternalReq {
    url: String,
}

pub(crate) async fn post_system_open_external(Json(req): Json<OpenExternalReq>) -> ApiResult {
    let trimmed = req.url.trim();
    let target = vectocode_core::browser::normalize_browser_url(trimmed)
        .map_err(|e| ApiError::bad_request("invalid_url", e.to_string()))?;
    if !target.starts_with("http://") && !target.starts_with("https://") {
        return Err(ApiError::bad_request(
            "invalid_url",
            "Only http:// and https:// links can open in the browser.",
        ));
    }
    if is_test_adapter_mode() {
        return Ok(Json(json!({ "ok": true, "dryRun": true })));
    }
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> isize;
        }
        let op: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
        let url_w: Vec<u16> = target.encode_utf16().chain(std::iter::once(0)).collect();
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                url_w.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if rc <= 32 {
            return Err(ApiError::internal(format!(
                "Could not open your default browser (code {rc})."
            )));
        }
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| ApiError::internal(format!("Could not open browser: {e}")))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| ApiError::internal(format!("Could not open browser: {e}")))?;
    }
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RevealFolderReq {
    project_id: String,
    path: Option<String>,
    worktree: Option<String>,
}

pub(crate) fn os_reveal_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(local) = s.strip_prefix(r"\\?\") {
        local.to_string()
    } else {
        s.into_owned()
    }
}

pub(crate) fn resolve_authorized_reveal_target(
    state: &AppState,
    req: &RevealFolderReq,
) -> Result<PathBuf, ApiError> {
    let root = require_project_root(state, &req.project_id)?;
    let mut allowed_roots: Vec<PathBuf> = Vec::new();
    if let Ok(canon_root) = root.canonicalize() {
        allowed_roots.push(canon_root);
    }
    if let Ok(worktrees) = list_worktrees(&root) {
        for wt in worktrees {
            if let Ok(canon_wt) = PathBuf::from(&wt.path).canonicalize()
                && !allowed_roots.contains(&canon_wt)
            {
                allowed_roots.push(canon_wt);
            }
        }
    }
    if allowed_roots.is_empty() {
        return Err(ApiError::not_found(
            "path_not_found",
            "Project folder does not exist on disk.",
        ));
    }

    let base_dir = match req
        .worktree
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(wt) => resolve_worktree_path(&root, Some(wt))?,
        None => root,
    };

    let candidate = match req.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => base_dir,
        Some(raw) => {
            if raw.contains('\0') {
                return Err(ApiError::forbidden(
                    "forbidden_path",
                    "Invalid folder path.",
                ));
            }
            let p = PathBuf::from(raw);
            if p.is_absolute() {
                p
            } else {
                let norm_rel = raw.trim_start_matches('/').replace('\\', "/");
                if !vectocode_core::git::is_safe_relative_path(&norm_rel) {
                    return Err(ApiError::forbidden(
                        "forbidden_path",
                        "Path traversal is not allowed.",
                    ));
                }
                base_dir.join(norm_rel)
            }
        }
    };

    if !candidate.exists() {
        return Err(ApiError::not_found(
            "path_not_found",
            "Selected folder or file does not exist on disk.",
        ));
    }

    let canonical_target = candidate
        .canonicalize()
        .map_err(|_| ApiError::forbidden("forbidden_path", "Cannot access this path."))?;

    if !allowed_roots
        .iter()
        .any(|allowed| canonical_target.starts_with(allowed))
    {
        return Err(ApiError::forbidden(
            "forbidden_path",
            "Path must belong to a registered project or worktree folder.",
        ));
    }

    Ok(canonical_target)
}

pub(crate) async fn post_system_reveal_folder(
    State(state): State<Arc<AppState>>,
    Json(req): Json<RevealFolderReq>,
) -> ApiResult {
    let canonical_target = resolve_authorized_reveal_target(&state, &req)?;
    let native_path = os_reveal_path(&canonical_target);
    let response_path = native_path.replace('\\', "/");

    if is_test_adapter_mode() {
        return Ok(Json(json!({
            "ok": true,
            "dryRun": true,
            "path": response_path
        })));
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if native_path.contains('"') {
            return Err(ApiError::forbidden(
                "forbidden_path",
                "Invalid folder path.",
            ));
        }
        let mut cmd = std::process::Command::new("explorer.exe");
        if canonical_target.is_file() {
            cmd.raw_arg(format!("/select,\"{native_path}\""));
        } else {
            cmd.arg(&native_path);
        }
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| ApiError::internal(format!("Could not open File Explorer: {e}")))?;
    }
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("open");
        if canonical_target.is_file() {
            cmd.arg("-R");
        }
        cmd.arg(&canonical_target)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| ApiError::internal(format!("Could not open Finder: {e}")))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = if canonical_target.is_file() {
            canonical_target
                .parent()
                .unwrap_or(&canonical_target)
                .to_path_buf()
        } else {
            canonical_target.clone()
        };
        std::process::Command::new("xdg-open")
            .arg(&dir)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| ApiError::internal(format!("Could not open file manager: {e}")))?;
    }

    Ok(Json(json!({ "ok": true, "path": response_path })))
}

#[derive(Debug, Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SshHostEntry {
    pub(crate) alias: String,
    pub(crate) host_name: Option<String>,
    pub(crate) user: Option<String>,
    pub(crate) port: Option<u16>,
}

pub(crate) fn split_ssh_directive(line: &str) -> Option<(&str, &str)> {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let sep = trimmed.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = &trimmed[..sep];
    let mut rest = trimmed[sep..].trim_start();
    if let Some(after_eq) = rest.strip_prefix('=') {
        rest = after_eq.trim_start();
    }
    if key.is_empty() || rest.is_empty() {
        return None;
    }
    Some((key, rest))
}

pub(crate) fn strip_ssh_quotes(val: &str) -> &str {
    let t = val.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        &t[1..t.len() - 1]
    } else {
        t
    }
}

pub(crate) fn parse_ssh_config_hosts(raw: &str) -> Vec<SshHostEntry> {
    const MAX_HOSTS: usize = 256;
    let mut hosts: Vec<SshHostEntry> = Vec::new();
    let mut active_indices: Vec<usize> = Vec::new();

    for line in raw.lines() {
        let Some((key, val)) = split_ssh_directive(line) else {
            continue;
        };
        if key.eq_ignore_ascii_case("host") {
            active_indices.clear();
            for token in val.split_whitespace() {
                let alias = strip_ssh_quotes(token).trim();
                if alias.is_empty()
                    || alias.starts_with('!')
                    || alias.contains('*')
                    || alias.contains('?')
                {
                    continue;
                }
                if let Some(pos) = hosts.iter().position(|h| h.alias == alias) {
                    if !active_indices.contains(&pos) {
                        active_indices.push(pos);
                    }
                } else if hosts.len() < MAX_HOSTS {
                    let pos = hosts.len();
                    hosts.push(SshHostEntry {
                        alias: alias.to_string(),
                        host_name: None,
                        user: None,
                        port: None,
                    });
                    active_indices.push(pos);
                }
            }
        } else if key.eq_ignore_ascii_case("match") {
            active_indices.clear();
        } else if active_indices.is_empty() {
            continue;
        } else if key.eq_ignore_ascii_case("hostname") {
            let clean = strip_ssh_quotes(val).trim();
            if !clean.is_empty() {
                for &idx in &active_indices {
                    if hosts[idx].host_name.is_none() {
                        hosts[idx].host_name = Some(clean.to_string());
                    }
                }
            }
        } else if key.eq_ignore_ascii_case("user") {
            let clean = strip_ssh_quotes(val).trim();
            if !clean.is_empty() {
                for &idx in &active_indices {
                    if hosts[idx].user.is_none() {
                        hosts[idx].user = Some(clean.to_string());
                    }
                }
            }
        } else if key.eq_ignore_ascii_case("port")
            && let Ok(port) = strip_ssh_quotes(val).trim().parse::<u16>()
            && port > 0
        {
            for &idx in &active_indices {
                if hosts[idx].port.is_none() {
                    hosts[idx].port = Some(port);
                }
            }
        }
    }

    hosts
}

pub(crate) async fn get_ssh_hosts() -> Json<Value> {
    const MAX_SSH_CONFIG_BYTES: u64 = 512 * 1024;
    let config_path = vectocode_core::db::home_dir().join(".ssh").join("config");
    let hosts = match std::fs::metadata(&config_path) {
        Ok(meta) if meta.is_file() && meta.len() <= MAX_SSH_CONFIG_BYTES => {
            std::fs::read_to_string(&config_path)
                .map(|raw| parse_ssh_config_hosts(&raw))
                .unwrap_or_default()
        }
        _ => Vec::new(),
    };
    Json(json!({ "hosts": hosts }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct KeepAwakeReq {
    enabled: bool,
}

pub(crate) async fn post_desktop_keep_awake(
    State(state): State<Arc<AppState>>,
    Json(req): Json<KeepAwakeReq>,
) -> Json<Value> {
    let res = state.keep_awake.set_enabled(req.enabled);
    Json(serde_json::to_value(res).unwrap_or_default())
}

pub(crate) async fn get_companion_status(State(state): State<Arc<AppState>>) -> ApiResult {
    let st = companion_status(&state.db)?;
    Ok(Json(serde_json::to_value(st).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PairCompanionReq {
    label: Option<String>,
}

pub(crate) async fn post_companion_pair(
    State(state): State<Arc<AppState>>,
    body: Option<Json<PairCompanionReq>>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let label = body.and_then(|Json(v)| v.label);
    let res = pair_companion(&state.db, label.as_deref())?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(res).unwrap_or_default()),
    ))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RevokeCompanionReq {
    pairing_code: Option<String>,
}

pub(crate) async fn post_companion_revoke(
    State(state): State<Arc<AppState>>,
    body: Option<Json<RevokeCompanionReq>>,
) -> ApiResult {
    let code = body.and_then(|Json(v)| v.pairing_code);
    let revoked_count = revoke_companion(&state.db, code.as_deref())?;
    Ok(Json(json!({ "ok": true, "revokedCount": revoked_count })))
}

pub(crate) fn require_companion_auth(
    state: &AppState,
    headers: &HeaderMap,
    allow_read_only_code: bool,
) -> Result<(), ApiError> {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let code = if allow_read_only_code {
        headers
            .get("x-companion-code")
            .and_then(|v| v.to_str().ok())
    } else {
        None
    };
    if verify_companion_auth(&state.db, auth, code) {
        Ok(())
    } else {
        Err(CompanionError::Unauthorized.into())
    }
}

pub(crate) async fn get_companion_overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult {
    require_companion_auth(&state, &headers, true)?;
    let overview = build_companion_overview(&state.db, &state.vault).await?;
    Ok(Json(serde_json::to_value(overview).unwrap_or_default()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompanionTriageActionReq {
    review_token: Option<String>,
    #[serde(default)]
    expected_version: i64,
    action: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
}

pub(crate) async fn post_companion_triage_action(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CompanionTriageActionReq>,
) -> ApiResult {
    require_companion_auth(&state, &headers, false)?;
    let masker = state.vault.masker();
    let is_artifact = req.kind.as_deref() == Some("artifact") || id.starts_with("art_");
    if is_artifact {
        let mapped = match req.action.as_str() {
            "approve" | "approved" => "approved",
            "request_changes" | "changes_requested" => "changes_requested",
            "reject" | "rejected" => "rejected",
            other => other,
        };
        let (artifact, decision) = record_artifact_decision(
            &state.db,
            &id,
            mapped,
            &req.note,
            DecisionTarget {
                thread_id: req.thread_id.as_deref(),
                expected_version: req.expected_version,
                expected_status: Some("pending"),
            },
            &masker,
        )?;
        state.broadcast(json!({
            "type": "artifact.updated",
            "artifactId": id,
            "version": decision.version,
            "status": decision.decision
        }));
        if !decision.thread_id.is_empty() {
            state.broadcast(json!({ "type": "thread.updated", "threadId": decision.thread_id }));
        }
        return Ok(Json(
            json!({ "ok": true, "item": artifact, "decision": decision }),
        ));
    }
    let item = answer_pending_request(
        &state,
        &id,
        &req.action,
        &req.note,
        false,
        req.review_token.as_deref(),
    )?;
    state.broadcast(json!({ "type": "triage.updated", "projectId": item.project_id }));
    Ok(Json(json!({ "ok": true, "item": item })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CompanionSteerReq {
    thread_id: String,
    content: String,
}

pub(crate) async fn post_companion_steer(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CompanionSteerReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require_companion_auth(&state, &headers, false)?;
    if load_thread_json(&state.db, &req.thread_id)?.is_none() {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    }
    let masked = state.vault.masker().mask(&req.content);
    let queued = queue_steer_message(&state.db, &req.thread_id, &masked)
        .map_err(|e| ApiError::bad_request("invalid_steer", e))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": req.thread_id }));
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "ok": true, "queued": queued })),
    ))
}

// =========================================================================
// 10. WebSockets (`/ws/terminal` and `/ws/events`)
// =========================================================================

pub(crate) async fn ws_terminal(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let pid = q.get("project_id").cloned();
    let wt = q.get("worktree").cloned();
    ws.on_upgrade(move |socket| handle_terminal_ws(socket, state, pid, wt))
}

pub(crate) async fn handle_terminal_ws(
    mut socket: WebSocket,
    state: Arc<AppState>,
    project_id: Option<String>,
    worktree: Option<String>,
) {
    let root = state.project_root(project_id.as_deref());
    let cwd = match execution_dir(
        &state.db.data_dir,
        project_id.as_deref(),
        root.as_deref(),
        worktree.as_deref(),
    ) {
        Ok(dir) => dir,
        Err(error) => {
            if let Err(send_err) = socket
                .send(WsMessage::Text(
                    json!({ "type": "error", "message": error.to_string() })
                        .to_string()
                        .into(),
                ))
                .await
            {
                tracing::warn!(error = %send_err, "failed to send terminal cwd error frame");
            }
            return;
        }
    };

    let mut env_vars: Vec<(String, String)> = state
        .settings
        .env_with_provenance(root.as_deref())
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect();
    env_vars.extend(state.vault.runtime_env_map(project_id.as_deref()));
    let masker = state.vault.masker();

    let mut pty = match PtySession::spawn(&cwd, &env_vars, masker, 120, 30) {
        Ok(p) => p,
        Err(err) => {
            if let Err(send_err) = socket
                .send(WsMessage::Text(
                    json!({ "type": "error", "message": err })
                        .to_string()
                        .into(),
                ))
                .await
            {
                tracing::warn!(error = %send_err, "failed to send terminal spawn error frame");
            }
            return;
        }
    };

    if let Err(send_err) = socket
        .send(WsMessage::Text(
            json!({ "type": "ready", "shell": pty.shell_name })
                .to_string()
                .into(),
        ))
        .await
    {
        tracing::warn!(error = %send_err, "failed to send terminal ready frame");
        return;
    }

    loop {
        tokio::select! {
            out = pty.read_output() => {
                match out {
                    Some(data) => {
                        let msg = json!({ "type": "output", "data": data }).to_string();
                        if socket.send(WsMessage::Text(msg.into())).await.is_err() {
                            break;
                        }
                    }
                    None => {
                        let code = pty.wait_exit_code().await;
                        if let Err(send_err) = socket
                            .send(WsMessage::Text(
                                json!({ "type": "exit", "code": code }).to_string().into(),
                            ))
                            .await
                        {
                            tracing::warn!(error = %send_err, "failed to send terminal exit frame");
                        }
                        break;
                    }
                }
            }
            incoming = socket.next() => {
                match incoming {
                    Some(Ok(WsMessage::Text(txt))) => {
                        if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                            match v["type"].as_str() {
                                Some("input") => {
                                    if let Some(d) = v["data"].as_str() {
                                        pty.write_input(d);
                                    }
                                }
                                Some("resize") => {
                                    let cols = v["cols"].as_u64().unwrap_or(120) as u16;
                                    let rows = v["rows"].as_u64().unwrap_or(30) as u16;
                                    pty.resize(cols, rows);
                                }
                                Some("close") => {
                                    pty.close();
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                    Some(Ok(WsMessage::Binary(bin))) => {
                        let s = String::from_utf8_lossy(&bin);
                        pty.write_input(&s);
                    }
                    Some(Ok(WsMessage::Close(_))) | None | Some(Err(_)) => {
                        pty.close();
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}

pub(crate) async fn ws_events(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| handle_events_ws(socket, state))
}

pub(crate) async fn handle_events_ws(socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.events_tx.subscribe();
    let (mut sender, mut receiver) = socket.split();

    let send_task = tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if sender
                .send(WsMessage::Text(ev.to_string().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        if matches!(msg, WsMessage::Close(_)) {
            break;
        }
    }
    send_task.abort();
}
