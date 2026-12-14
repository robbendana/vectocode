use crate::*;

// =========================================================================
// 6. Settings (5-Tier Precedence)
// =========================================================================

pub(crate) async fn get_settings(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    Json(serde_json::to_value(resolved).unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PutSettingsReq {
    project_id: Option<String>,
    values: Value,
}

pub(crate) async fn put_settings_scope(
    State(state): State<Arc<AppState>>,
    UrlPath(scope): UrlPath<String>,
    Json(req): Json<PutSettingsReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    let resolved = state.settings.update_scope(
        &scope,
        req.project_id.as_deref(),
        root.as_deref(),
        &req.values,
    )?;
    vectocode_core::connector_grants::record_choice(
        &state.db,
        &scope,
        req.project_id.as_deref(),
        &req.values,
    )
    .map_err(ApiError::internal)?;
    if let Some(ka) = resolved.effective["keepAwake"].as_bool() {
        let _ka = state.keep_awake.set_enabled(ka);
    }
    Ok(Json(serde_json::to_value(resolved).unwrap_or_default()))
}

pub(crate) async fn get_settings_schema() -> Json<Value> {
    Json(parity_schema_json())
}

// =========================================================================
// 7. Vault & Secret Masking
// =========================================================================

pub(crate) async fn get_vault_secrets(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let secrets = state.vault.list_secrets(pid)?;
    Ok(Json(json!({ "secrets": secrets })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateSecretReq {
    name: String,
    value: String,
    scope: Option<String>,
    project_id: Option<String>,
}

pub(crate) async fn post_vault_secret(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateSecretReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let meta = state.vault.set_secret(
        &req.name,
        &req.value,
        req.scope.as_deref(),
        req.project_id.as_deref(),
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "secret": meta }))))
}

pub(crate) async fn delete_vault_secret(
    State(state): State<Arc<AppState>>,
    UrlPath(name): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let scope = q.get("scope").map(String::as_str);
    let _deleted = state.vault.delete_secret_scoped(&name, scope, pid)?;
    if let Err(err) = passwords::sync_masker(&state.vault, &state.db.data_dir) {
        tracing::warn!(error = %err, "failed to refresh secret masker after vault delete");
    }
    Ok(Json(json!({ "ok": true, "name": name })))
}

#[derive(Deserialize)]
pub(crate) struct MaskPreviewReq {
    text: String,
}

pub(crate) async fn post_vault_mask_preview(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MaskPreviewReq>,
) -> Json<Value> {
    let masked = state.vault.masker().mask(&req.text);
    Json(json!({ "masked": masked }))
}

// =========================================================================
// 8. Quota & Providers
// =========================================================================

pub(crate) async fn get_quota(State(state): State<Arc<AppState>>) -> Json<Value> {
    let snapshot = fetch_quota_snapshot(&state.db).await;
    Json(serde_json::to_value(snapshot).unwrap_or_default())
}

pub(crate) async fn get_providers() -> Json<Value> {
    Json(serde_json::to_value(list_providers()).unwrap_or_default())
}

pub(crate) async fn post_detect_local_providers() -> Json<Value> {
    let endpoints = detect_local_endpoints().await;
    Json(json!({ "endpoints": endpoints }))
}


// =========================================================================
// Vault Detection / Verification, Quota Refresh & Inherited GitHub Connector
// =========================================================================

#[derive(Deserialize)]
pub(crate) struct DetectSecretReq {
    value: String,
}

pub(crate) async fn post_vault_detect(Json(req): Json<DetectSecretReq>) -> Json<Value> {
    let detected = keys::detect_key_kind(&req.value);
    Json(json!({ "detected": detected }))
}

pub(crate) async fn post_vault_verify_secret(
    State(state): State<Arc<AppState>>,
    UrlPath(name): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let scope = q.get("scope").map(String::as_str);
    let Some(val) = state.vault.get_runtime_secret_scoped(&name, scope, pid)? else {
        return Err(ApiError::not_found("secret_not_found", "Secret not found."));
    };
    let result = keys::verify_secret_key(&name, &val).await;
    Ok(Json(json!({ "result": result })))
}

pub(crate) async fn post_quota_refresh(State(state): State<Arc<AppState>>) -> Json<Value> {
    let snapshot = refresh_all_quotas(&state.db).await;
    state.broadcast(json!({ "type": "quota.updated" }));
    Json(serde_json::to_value(snapshot).unwrap_or_default())
}


// =========================================================================
// 7b. Vault PUT & Encrypted Password Vault
// =========================================================================

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PutSecretReq {
    value: String,
    scope: Option<String>,
    project_id: Option<String>,
}

pub(crate) async fn put_vault_secret(
    State(state): State<Arc<AppState>>,
    UrlPath(name): UrlPath<String>,
    Json(req): Json<PutSecretReq>,
) -> ApiResult {
    let meta = state.vault.set_secret(
        &name,
        &req.value,
        req.scope.as_deref(),
        req.project_id.as_deref(),
    )?;
    Ok(Json(json!({ "secret": meta })))
}

pub(crate) async fn get_passwords_status(State(state): State<Arc<AppState>>) -> ApiResult {
    let st = passwords::status(&state.vault, &state.db.data_dir)?;
    Ok(Json(serde_json::to_value(st).unwrap_or_else(|_| json!({}))))
}

pub(crate) async fn get_passwords(State(state): State<Arc<AppState>>) -> ApiResult {
    let entries = passwords::list(&state.vault, &state.db.data_dir)?;
    Ok(Json(json!({ "entries": entries })))
}

pub(crate) async fn post_password(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PasswordInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let entry = passwords::add(&state.vault, &state.db.data_dir, req)?;
    Ok((StatusCode::CREATED, Json(json!({ "entry": entry }))))
}

pub(crate) async fn get_passwords_match(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let url = q.get("url").map(String::as_str).unwrap_or("");
    let matches = passwords::match_for_url(&state.vault, &state.db.data_dir, url)?;
    Ok(Json(json!({ "matches": matches, "entries": matches })))
}

pub(crate) async fn put_password(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PasswordInput>,
) -> ApiResult {
    let entry = passwords::update(&state.vault, &state.db.data_dir, &id, req)?;
    Ok(Json(json!({ "entry": entry })))
}

pub(crate) async fn delete_password(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let deleted = passwords::remove(&state.vault, &state.db.data_dir, &id)?;
    Ok(Json(json!({ "ok": true, "deleted": deleted })))
}

pub(crate) async fn get_password_secret(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let secret = passwords::reveal_secret(&state.vault, &state.db.data_dir, &id)?;
    Ok(Json(
        serde_json::to_value(secret).unwrap_or_else(|_| json!({})),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ImportPasswordsReq {
    csv: Option<String>,
    text: Option<String>,
}

pub(crate) async fn post_passwords_import(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ImportPasswordsReq>,
) -> ApiResult {
    let raw = req.csv.or(req.text).unwrap_or_default();
    let res = passwords::import_csv(&state.vault, &state.db.data_dir, &raw)?;
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}
