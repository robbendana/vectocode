use crate::*;

// =========================================================================
// 1. Health, System Info & Doctor
// =========================================================================

pub(crate) async fn health_handler(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "version": vectocode_core::version(),
        "dataDir": if state.db.data_dir.exists() { "active" } else { "pending" },
        "testAdapter": is_test_adapter_mode()
    }))
}

pub(crate) async fn system_info_handler(State(state): State<Arc<AppState>>) -> Json<Value> {
    let ram = detect_system_ram();
    let busy = state.limiter.active_count();
    let resolved = state.settings.resolve(None, None);
    let cap = resolved.effective["ramHeavyBuildCap"]
        .as_u64()
        .unwrap_or(ram.recommended_heavy_build_cap as u64);
    Json(json!({
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "totalRamGb": ram.total_ram_gb,
        "availableRamGb": ram.available_ram_gb,
        "ramHeavyBuildCap": cap,
        "activeHeavyBuilds": busy,
        "recommendedFleetSlots": ram.suggested_fleet_slots(busy),
        "cpuCount": ram.cpu_count
    }))
}

pub(crate) async fn doctor_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    let report =
        run_doctor(&state.vault, &resolved, root.as_deref()).with_voice_packs(&state.db.data_dir);
    Json(serde_json::to_value(report).unwrap_or_default())
}

// =========================================================================
// 2. Projects & Worktrees
// =========================================================================

pub(crate) fn project_row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, String>(0)?,
        "name": r.get::<_, String>(1)?,
        "path": r.get::<_, String>(2)?,
        "defaultBranch": r.get::<_, String>(3)?,
        "pinned": r.get::<_, i64>(4)? != 0,
        "archived": r.get::<_, i64>(5)? != 0,
        "createdAt": ts_to_iso(r.get::<_, i64>(6)?),
        "updatedAt": ts_to_iso(r.get::<_, i64>(7)?)
    }))
}

pub(crate) async fn list_projects(State(state): State<Arc<AppState>>) -> ApiResult {
    let projects = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, name, path, default_branch, pinned, archived, created_at, updated_at
                 FROM projects ORDER BY pinned DESC, updated_at DESC",
            )?;
            let rows = stmt
                .query_map([], project_row_to_json)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "projects": projects })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateProjectReq {
    pub(crate) name: String,
    pub(crate) path: String,
}

pub(crate) async fn create_project(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateProjectReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let name = req.name.trim();
    let path_str = req.path.trim();
    if name.is_empty() || path_str.is_empty() {
        return Err(ApiError::bad_request(
            "invalid_project",
            "Project name and path are required.",
        ));
    }
    let path = PathBuf::from(path_str);
    if !path.exists() || !path.is_dir() {
        return Err(ApiError::bad_request(
            "invalid_project_path",
            "Project folder does not exist on disk.",
        ));
    }

    let physical = path.canonicalize().map_err(|_| {
        ApiError::bad_request(
            "invalid_project_path",
            "Cannot open this project folder. Check its permissions.",
        )
    })?;
    let default_branch = default_branch_for(&physical);
    let id = format!("proj_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    // Resolve identity once and serialize registration across windows. Keep
    // prior project IDs and all their conversations, including archived ones.
    #[cfg(not(windows))]
    let norm_path = physical.to_string_lossy().into_owned();
    #[cfg(windows)]
    let norm_path = std::path::absolute(&path)
        .map_err(|_| {
            ApiError::bad_request("invalid_project_path", "Cannot open this project folder.")
        })?
        .to_string_lossy()
        .replace('\\', "/");
    let existing = state
        .db
        .with(|c| {
            let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)?;
            {
                let mut projects = tx.prepare(
                    "SELECT id, name, path, default_branch, pinned, archived, created_at, updated_at
                     FROM projects ORDER BY archived, updated_at DESC",
                )?;
                let mut rows = projects.query([])?;
                while let Some(row) = rows.next()? {
                    let stored: String = row.get(2)?;
                    if stored == norm_path || PathBuf::from(stored).canonicalize().is_ok_and(|p| p == physical) {
                        return Ok(Some(project_row_to_json(row)?));
                    }
                }
            }
            tx.execute(
                "INSERT INTO projects (id, name, path, default_branch, protected_branch, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?5)",
                rusqlite::params![id, name, norm_path, default_branch, now],
            )?;
            tx.commit()?;
            Ok(None)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if let Some(project) = existing {
        return Ok((
            StatusCode::OK,
            Json(json!({ "project": project, "alreadyOpen": true })),
        ));
    }

    let project = json!({
        "id": id,
        "name": name,
        "path": norm_path,
        "defaultBranch": default_branch,
        "pinned": false,
        "archived": false,
        "createdAt": ts_to_iso(now),
        "updatedAt": ts_to_iso(now)
    });
    Ok((StatusCode::CREATED, Json(json!({ "project": project }))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PatchProjectReq {
    name: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
}

pub(crate) async fn patch_project(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchProjectReq>,
) -> ApiResult {
    if let Some(ref name) = req.name
        && name.trim().is_empty()
    {
        return Err(ApiError::bad_request(
            "invalid_project_name",
            "Project name cannot be empty.",
        ));
    }
    let now = now_ms();
    let updated = state
        .db
        .with(|c| {
            if let Some(ref name) = req.name {
                c.execute(
                    "UPDATE projects SET name = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![name.trim(), now, id],
                )?;
            }
            if let Some(pinned) = req.pinned {
                c.execute(
                    "UPDATE projects SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![if pinned { 1 } else { 0 }, now, id],
                )?;
            }
            if let Some(archived) = req.archived {
                c.execute(
                    "UPDATE projects SET archived = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![if archived { 1 } else { 0 }, now, id],
                )?;
            }
            let row = c
                .query_row(
                    "SELECT id, name, path, default_branch, pinned, archived, created_at, updated_at
                     FROM projects WHERE id = ?1",
                    [&id],
                    project_row_to_json,
                )
                .ok();
            Ok(row)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let Some(project) = updated else {
        return Err(ApiError::not_found(
            "project_not_found",
            "Project not found.",
        ));
    };
    Ok(Json(json!({ "project": project })))
}

pub(crate) async fn delete_project(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    state
        .db
        .with(|c| {
            c.execute("DELETE FROM projects WHERE id = ?1", [&id])?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

pub(crate) fn require_project_root(state: &AppState, project_id: &str) -> Result<PathBuf, ApiError> {
    state
        .project_root(Some(project_id))
        .ok_or_else(|| ApiError::not_found("project_not_found", "Project not found."))
}

pub(crate) async fn list_project_worktrees(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let worktrees = list_worktrees(&root)?;
    Ok(Json(json!({ "worktrees": worktrees })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateWorktreeReq {
    name: String,
    base_branch: Option<String>,
    #[serde(default = "default_true_val")]
    run_setup: bool,
}

pub(crate) fn default_true_val() -> bool {
    true
}

pub(crate) async fn create_project_worktree(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CreateWorktreeReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let root = require_project_root(&state, &id)?;
    let resolved = state.settings.resolve(Some(&id), Some(&root));
    let includes: Vec<String> = resolved.effective["worktreeInclude"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let caches: Vec<String> = resolved.effective["sharedCachePaths"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let create_hooks = parse_hook_definitions(&resolved.effective["hooks"]["WorktreeCreate"]);
    let setup_hooks = parse_hook_definitions(&resolved.effective["hooks"]["Setup"]);
    let disable_all = resolved.effective["hooks"]["disableAllHooks"]
        .as_bool()
        .unwrap_or(false);

    let mut env_vars: Vec<(String, String)> = state
        .settings
        .env_with_provenance(Some(&root))
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect();
    env_vars.extend(state.vault.runtime_env_map(Some(&id)));

    let worktrees_base = state.db.data_dir.join("worktrees").join(&id);
    let masker = state.vault.masker();

    let (worktree, copied_includes, hook_results) = create_worktree(
        &root,
        &worktrees_base,
        &req.name,
        req.base_branch.as_deref(),
        &includes,
        &caches,
        &create_hooks,
        &setup_hooks,
        disable_all,
        &env_vars,
        &masker,
        req.run_setup,
    )?;

    Ok((
        StatusCode::CREATED,
        Json(json!({
            "worktree": worktree,
            "copiedIncludes": copied_includes,
            "hookResults": hook_results
        })),
    ))
}

pub(crate) async fn delete_project_worktree(
    State(state): State<Arc<AppState>>,
    UrlPath((id, wt_id)): UrlPath<(String, String)>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let name = wt_id.strip_prefix("wt_").unwrap_or(&wt_id);
    let managed = state.db.data_dir.join("worktrees").join(&id).join(name);
    let selected = resolve_worktree_path(&root, Some(&wt_id))?;
    if !vectocode_core::git::valid_worktree_name(name)
        || managed.is_symlink()
        || selected
            .canonicalize()
            .ok()
            .is_none_or(|p| Some(p) != managed.canonicalize().ok())
    {
        return Err(ApiError::forbidden(
            "unmanaged_worktree",
            "Only safe copies created in this project can be removed.",
        ));
    }
    vectocode_core::git::ensure_checkout_idle(&state.db, &id, &selected)?;
    let resolved = state.settings.resolve(Some(&id), Some(&root));
    let remove_hooks = parse_hook_definitions(&resolved.effective["hooks"]["WorktreeRemove"]);
    let disable_all = resolved.effective["hooks"]["disableAllHooks"]
        .as_bool()
        .unwrap_or(false);
    let mut env_vars: Vec<(String, String)> = state
        .settings
        .env_with_provenance(Some(&root))
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect();
    env_vars.extend(state.vault.runtime_env_map(Some(&id)));
    let masker = state.vault.masker();

    let _removed = remove_worktree(
        &root,
        &wt_id,
        &remove_hooks,
        disable_all,
        &env_vars,
        &masker,
    )?;
    Ok(Json(json!({ "ok": true, "id": wt_id })))
}

pub(crate) async fn list_project_files(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_name = q.get("worktree").map(String::as_str).unwrap_or("main");
    let rel_path = q.get("path").map(String::as_str).unwrap_or("");
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let resolved = state.settings.resolve(Some(&id), Some(&root));
    let respect_gitignore = resolved.effective["respectGitignore"]
        .as_bool()
        .unwrap_or(true);
    let entries = list_files(&wt_dir, rel_path, respect_gitignore)?;
    Ok(Json(json!({
        "worktree": wt_name,
        "path": rel_path,
        "entries": entries
    })))
}

pub(crate) async fn read_project_file(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_name = q.get("worktree").map(String::as_str).unwrap_or("main");
    let rel_path = q.get("path").map(String::as_str).unwrap_or("");
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let masker = state.vault.masker();
    let content = read_file_content(&wt_dir, rel_path, &masker)?;
    Ok(Json(serde_json::to_value(content).unwrap_or_default()))
}

pub(crate) async fn project_diff(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_name = q.get("worktree").map(String::as_str).unwrap_or("main");
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let masker = state.vault.masker();
    let report = get_diff(&wt_dir, wt_name, &masker)?;
    Ok(Json(serde_json::to_value(report).unwrap_or_default()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HunkActionReq {
    worktree: Option<String>,
    path: String,
    patch: String,
}

pub(crate) async fn project_stage_hunk(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<HunkActionReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    vectocode_core::git::ensure_checkout_idle(&state.db, &id, &wt_dir)?;
    stage_hunk(&wt_dir, &req.path, &req.patch)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn project_unstage_hunk(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<HunkActionReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    vectocode_core::git::ensure_checkout_idle(&state.db, &id, &wt_dir)?;
    vectocode_core::git::unstage_hunk(&wt_dir, &req.path, &req.patch)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn project_revert_hunk(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<HunkActionReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    vectocode_core::git::ensure_checkout_idle(&state.db, &id, &wt_dir)?;
    revert_hunk(&wt_dir, &req.path, &req.patch)?;
    Ok(Json(json!({ "ok": true })))
}

pub(crate) async fn list_project_checkpoints(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let store = Checkpoints::open(&state.db, &id, &root, q.get("worktree").map(String::as_str))?;
    Ok(Json(json!({ "checkpoints": store.list()? })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateCheckpointReq {
    worktree: Option<String>,
    thread_id: Option<String>,
    message: Option<String>,
}

pub(crate) async fn create_project_checkpoint(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CreateCheckpointReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let root = require_project_root(&state, &id)?;
    let store = Checkpoints::open(&state.db, &id, &root, req.worktree.as_deref())?;
    let checkpoint = store.save(req.thread_id.as_deref(), req.message.as_deref())?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "checkpoint": checkpoint })),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RewindReq {
    worktree: Option<String>,
    checkpoint_id: String,
    #[serde(default)]
    confirmed: bool,
}

pub(crate) async fn project_rewind(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<RewindReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let store = Checkpoints::open(&state.db, &id, &root, req.worktree.as_deref())?;
    let selected = store.find(&req.checkpoint_id)?.ok_or_else(|| {
        ApiError::not_found(
            "checkpoint_not_found",
            "Checkpoint not found in this checkout.",
        )
    })?;
    if !req.confirmed {
        return Err(ApiError::conflict(
            "confirmation_required",
            "Confirm the checkpoint and folder before restoring files.",
        ));
    }
    let (target, recovery) = store.rewind(&selected.id)?;
    Ok(Json(json!({
        "ok": true, "checkpointId": target.id, "restoredRef": target.reference,
        "recoveryCheckpoint": recovery,
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunSetupReq {
    worktree: Option<String>,
}

pub(crate) async fn run_project_setup_scripts(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<RunSetupReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    let resolved = state.settings.resolve(Some(&id), Some(&root));
    let disable_all = resolved.effective["hooks"]["disableAllHooks"]
        .as_bool()
        .unwrap_or(false);
    let setup_hooks = parse_hook_definitions(&resolved.effective["hooks"]["Setup"]);
    let mut env_vars: Vec<(String, String)> = state
        .settings
        .env_with_provenance(Some(&root))
        .into_iter()
        .map(|(k, v, _)| (k, v))
        .collect();
    env_vars.extend(state.vault.runtime_env_map(Some(&id)));
    let masker = state.vault.masker();

    let mut results = Vec::new();
    if !disable_all {
        for hook in setup_hooks.into_iter().filter(|h| h.enabled) {
            let r = run_hook_command(
                &wt_dir,
                "Setup",
                &hook.command,
                &env_vars,
                hook.timeout_secs,
                &masker,
            );
            results.push(json!({
                "command": r.command,
                "exitCode": r.exit_code,
                "output": r.output
            }));
        }
    }
    Ok(Json(json!({ "ok": true, "results": results })))
}


pub(crate) fn pct_enc_query(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

pub(crate) async fn get_github_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(github::status(&state.db, &state.vault))
}

#[derive(Deserialize)]
pub(crate) struct OriginReq {
    origin: String,
}

pub(crate) fn html_escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) async fn post_github_setup(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OriginReq>,
) -> ApiResult {
    let mut res = github::setup(&state.vault, &req.origin)
        .map_err(|m| ApiError::bad_request("github_setup_failed", m))?;
    if let (Some(st), Some(action), Some(manifest)) = (
        res["state"].as_str().map(str::to_string),
        res["action"].as_str().map(str::to_string),
        res["manifest"].as_str().map(str::to_string),
    ) {
        github::store_launch(&st, &action, &manifest);
        let origin = req.origin.trim_end_matches('/');
        if let Some(obj) = res.as_object_mut() {
            obj.insert(
                "launchUrl".into(),
                Value::String(format!(
                    "{origin}/api/github/launch?state={}",
                    pct_enc_query(&st)
                )),
            );
        }
    }
    Ok(Json(res))
}

pub(crate) async fn get_github_launch(Query(q): Query<HashMap<String, String>>) -> Response {
    let st = q.get("state").map(String::as_str).unwrap_or("");
    let Some((action, manifest)) = github::take_launch(st) else {
        return Redirect::to("/?github=error&why=GitHub%20setup%20link%20expired.%20Try%20again.")
            .into_response();
    };
    let html = format!(
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Opening GitHub setup...</title>
<style>body{{background:#0b0c0e;color:#ededef;font-family:system-ui,sans-serif;display:grid;place-items:center;min-height:100vh;margin:0}}button{{background:#ededef;color:#0b0c0e;border:0;border-radius:8px;padding:10px 16px;font:inherit;font-weight:500;cursor:pointer}}</style>
</head>
<body>
<form id="f" method="POST" action="{action}">
  <input type="hidden" name="manifest" value="{manifest}">
  <noscript><button type="submit">Continue to GitHub</button></noscript>
</form>
<p>Opening GitHub setup...</p>
<script>document.getElementById("f").submit();</script>
</body>
</html>"#,
        action = html_escape_attr(&action),
        manifest = html_escape_attr(&manifest),
    );
    Html(html).into_response()
}

pub(crate) async fn get_github_created(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let code = q.get("code").map(String::as_str).unwrap_or("");
    let st = q.get("state").map(String::as_str).unwrap_or("");
    match github::handle_created(&state.vault, code, st).await {
        Ok(url) => Redirect::to(&url).into_response(),
        Err(why) => {
            Redirect::to(&format!("/?github=error&why={}", pct_enc_query(&why))).into_response()
        }
    }
}

pub(crate) async fn post_github_sign_in(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OriginReq>,
) -> ApiResult {
    let res = github::sign_in(&state.vault, &req.origin)
        .map_err(|m| ApiError::bad_request("github_sign_in_failed", m))?;
    Ok(Json(res))
}

pub(crate) async fn get_github_callback(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Some(err) = q.get("error") {
        let msg = format!(
            "Sign-in was cancelled ({})",
            err.chars().take(60).collect::<String>()
        );
        return Redirect::to(&format!("/?github=error&why={}", pct_enc_query(&msg)))
            .into_response();
    }
    let code = q.get("code").map(String::as_str).unwrap_or("");
    let st = q.get("state").map(String::as_str).unwrap_or("");
    match github::handle_callback(&state.db, &state.vault, code, st).await {
        Ok(()) => {
            let _ = state.desktop_focus_tx.send(());
            Redirect::to("/?github=connected").into_response()
        }
        Err(why) => {
            Redirect::to(&format!("/?github=error&why={}", pct_enc_query(&why))).into_response()
        }
    }
}

pub(crate) async fn post_github_refresh(State(state): State<Arc<AppState>>) -> ApiResult {
    let res = github::refresh_repos(&state.db, &state.vault)
        .await
        .map_err(|m| ApiError::conflict("github_refresh_failed", m))?;
    Ok(Json(res))
}

pub(crate) async fn get_github_repos(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let needle = q.get("q").map(String::as_str).unwrap_or("");
    let repos = github::list_repos(&state.db, needle);
    Json(json!({ "repos": repos }))
}

pub(crate) async fn post_github_disconnect(State(state): State<Arc<AppState>>) -> ApiResult {
    github::disconnect(&state.db, &state.vault).map_err(ApiError::internal)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CloneGithubProjectReq {
    repo: String,
    name: Option<String>,
    dest_parent: Option<String>,
}

pub(crate) async fn post_github_project(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CloneGithubProjectReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let repo = req.repo.trim();
    if !github::valid_repo(repo) {
        return Err(ApiError::bad_request(
            "invalid_repo",
            "Pick a valid owner/repo from your GitHub list.",
        ));
    }
    let short = repo.split('/').nth(1).unwrap_or(repo);
    let proj_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(short)
        .to_string();
    let parent_dir = match req
        .dest_parent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => {
            let pb = PathBuf::from(p);
            if !pb.is_dir() {
                return Err(ApiError::bad_request(
                    "invalid_dest",
                    "Destination parent folder does not exist.",
                ));
            }
            pb
        }
        None => {
            let base = state.db.data_dir.join("repos");
            std::fs::create_dir_all(&base).map_err(|e| ApiError::internal(e.to_string()))?;
            base
        }
    };
    let dest_dir = parent_dir.join(short);
    let default_branch = github::clone_and_heal(&state.db, &state.vault, repo, &dest_dir)
        .await
        .map_err(|m| ApiError::conflict("github_clone_failed", m))?;

    let id = format!("proj_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let norm_path = dest_dir.to_string_lossy().replace('\\', "/");
    state
        .db
        .with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO projects (id, name, path, default_branch, protected_branch, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?5)",
                rusqlite::params![id, proj_name, norm_path, default_branch, now],
            )?;
            tx.execute(
                "INSERT OR REPLACE INTO github_project_links (project_id, repo, default_branch, status, error, updated_at)
                 VALUES (?1, ?2, ?3, 'ready', '', ?4)",
                rusqlite::params![id, repo, default_branch, now],
            )?;
            tx.commit()?;
            Ok(())
        })
        .map_err(|_| ApiError::internal(format!("The copy is at {norm_path}. Open that folder after restoring local database access.")))?;

    let project = json!({
        "id": id,
        "name": proj_name,
        "path": norm_path,
        "defaultBranch": default_branch,
        "pinned": false,
        "archived": false,
        "createdAt": ts_to_iso(now),
        "updatedAt": ts_to_iso(now),
    });
    Ok((StatusCode::CREATED, Json(json!({ "project": project }))))
}

pub(crate) async fn get_project_github(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let dir = resolve_worktree_path(&root, q.get("worktree").map(String::as_str))?;
    let ov = github::inspect_project_github(&state.db, &state.vault, &dir).await;
    Ok(Json(serde_json::to_value(ov).unwrap_or_default()))
}

#[derive(Deserialize)]
pub(crate) struct CreateGithubRepoReq {
    name: Option<String>,
    worktree: Option<String>,
    branch: Option<String>,
}

pub(crate) async fn post_project_github_create_repo(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CreateGithubRepoReq>,
) -> ApiResult {
    let Some(root) = state.project_root(Some(&id)) else {
        return Err(ApiError::not_found(
            "project_not_found",
            "Project not found.",
        ));
    };
    let dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    github::selected_branch(&dir, req.branch.as_deref())
        .map_err(|m| ApiError::conflict("github_checkout_changed", m))?;
    let folder_name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("my-project")
        .to_string();
    let target_name = req
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&folder_name)
        .to_string();
    let res =
        github::create_private_repo_for_project(&state.db, &state.vault, &id, &target_name, &dir)
            .await
            .map_err(|m| ApiError::conflict("github_create_repo_failed", m))?;
    Ok(Json(res))
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GithubCheckout {
    worktree: Option<String>,
    branch: Option<String>,
    owner_repo: Option<String>,
}

impl GithubCheckout {
    fn resolve(&self, state: &AppState, id: &str) -> Result<(PathBuf, String, String), ApiError> {
        let root = require_project_root(state, id)?;
        let dir = resolve_worktree_path(&root, self.worktree.as_deref())?;
        let branch = github::selected_branch(&dir, self.branch.as_deref())
            .map_err(|m| ApiError::conflict("github_checkout_changed", m))?;
        let repo = github::selected_origin(&dir, self.owner_repo.as_deref())
            .map_err(|m| ApiError::conflict("github_destination_changed", m))?;
        Ok((dir, branch, repo))
    }
}

pub(crate) async fn post_project_github_push(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<GithubCheckout>,
) -> ApiResult {
    if req.branch.is_none() {
        return Err(ApiError::bad_request(
            "branch_required",
            "Choose a branch to push.",
        ));
    }
    let (dir, branch, repo) = req.resolve(&state, &id)?;
    let branch = github::push_work_branch(&state.db, &state.vault, &dir, &repo, &branch)
        .await
        .map_err(|m| ApiError::conflict("github_push_failed", m))?;
    Ok(Json(json!({ "ok": true, "branch": branch })))
}

pub(crate) async fn post_project_github_latest(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    request: Option<Json<GithubCheckout>>,
) -> ApiResult {
    let req = request.map(|Json(value)| value).unwrap_or_default();
    let (dir, branch, repo) = req.resolve(&state, &id)?;
    vectocode_core::git::ensure_checkout_idle(&state.db, &id, &dir)?;
    let msg = github::fetch_latest_branch(&state.db, &state.vault, &dir, &repo, &branch)
        .await
        .map_err(|m| ApiError::conflict("github_fetch_failed", m))?;
    Ok(Json(
        json!({ "ok": true, "branch": branch, "message": msg }),
    ))
}

pub(crate) async fn post_project_github_pr(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<github::CreatePrRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let Some(root) = state.project_root(Some(&id)) else {
        return Err(ApiError::not_found(
            "project_not_found",
            "Project not found.",
        ));
    };
    let resolved = state.settings.resolve(Some(&id), Some(&root));
    let footer = if resolved.effective["gitAttribution"]["enabled"]
        .as_bool()
        .unwrap_or(true)
    {
        resolved.effective["gitAttribution"]["prFooter"]
            .as_str()
            .map(String::from)
    } else {
        None
    };
    let dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    let pr = github::create_pull_request(&dir, &state.vault, req, footer.as_deref())
        .await
        .map_err(|m| ApiError::conflict("github_pr_failed", m))?;
    Ok((StatusCode::CREATED, Json(json!({ "pullRequest": pr }))))
}
