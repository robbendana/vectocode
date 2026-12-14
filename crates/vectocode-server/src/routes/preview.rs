use crate::*;

pub(crate) async fn get_artifacts(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q
        .get("project_id")
        .map(String::as_str)
        .filter(|s| !s.is_empty());
    let artifacts = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, project_id, thread_id, title, kind, path, content, preview_url, status, version, created_at,
                        EXISTS(SELECT 1 FROM review_versions r WHERE r.artifact_id = a.id AND r.version = a.version),
                        (SELECT r.worktree FROM review_versions r WHERE r.artifact_id = a.id AND r.version = a.version)
                 FROM artifacts a ORDER BY created_at DESC",
            )?;
            let mut rows = stmt
                .query_map([], |r| {
                    let preview_url: String = r.get(7)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "projectId": r.get::<_, String>(1)?,
                        "threadId": r.get::<_, String>(2)?,
                        "title": r.get::<_, String>(3)?,
                        "kind": r.get::<_, String>(4)?,
                        "path": r.get::<_, String>(5)?,
                        "content": r.get::<_, String>(6)?,
                        "previewUrl": if preview_url.is_empty() { Value::Null } else { Value::String(preview_url) },
                        "status": r.get::<_, String>(8)?,
                        "version": r.get::<_, i64>(9)?,
                        "createdAt": ts_to_iso(r.get::<_, i64>(10)?),
                        "reviewCopy": r.get::<_, bool>(11)?,
                        "worktree": r.get::<_, Option<String>>(12)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(pid) = pid {
                rows.retain(|a| a["projectId"].as_str() == Some(pid));
            }
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "artifacts": artifacts })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateArtifactReq {
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
    title: String,
    #[serde(default = "default_md")]
    kind: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    preview_url: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    version: Option<i64>,
}

pub(crate) fn default_md() -> String {
    "markdown".into()
}

pub(crate) async fn post_artifact(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateArtifactReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let tid = req
        .thread_id
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let id = format!("art_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let masked = state.vault.masker().mask(&req.content);
    let preview_url = req.preview_url.unwrap_or_default().trim().to_string();
    let status = match req.status.as_deref().unwrap_or("pending") {
        "pending" | "approved" | "changes_requested" | "rejected" => {
            req.status.as_deref().unwrap_or("pending")
        }
        _ => "pending",
    };
    let version = req.version.unwrap_or(1).max(1);
    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO artifacts (id, project_id, thread_id, title, kind, path, content, preview_url, status, version, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
                rusqlite::params![id, pid, tid, req.title, req.kind, req.path, masked, preview_url, status, version, now],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let artifact = json!({
        "id": id,
        "projectId": pid,
        "threadId": tid,
        "title": req.title,
        "kind": req.kind,
        "path": req.path,
        "content": masked,
        "previewUrl": if preview_url.is_empty() { Value::Null } else { Value::String(preview_url) },
        "status": status,
        "version": version,
        "createdAt": ts_to_iso(now)
    });
    state.broadcast(json!({ "type": "artifact.updated", "artifactId": id, "status": status }));
    Ok((StatusCode::CREATED, Json(json!({ "artifact": artifact }))))
}

// =========================================================================
// 11. Phase 2 Interactive Review, Pin Comments, Live Preview, Media & Browser
// =========================================================================

pub(crate) async fn get_review_comments(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let filter = ReviewCommentFilter {
        project_id: q.get("project_id").cloned(),
        thread_id: q.get("thread_id").cloned(),
        artifact_id: q.get("artifact_id").cloned(),
        status: q.get("status").cloned(),
    };
    let comments = list_review_comments(&state.db, &filter)?;
    Ok(Json(json!({ "comments": comments })))
}

pub(crate) async fn post_review_comment(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateReviewCommentInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let masker = state.vault.masker();
    let comment = create_review_comment(&state.db, req, &masker)?;
    Ok((StatusCode::CREATED, Json(json!({ "comment": comment }))))
}

pub(crate) async fn patch_review_comment_handler(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchReviewCommentInput>,
) -> ApiResult {
    let masker = state.vault.masker();
    let comment = patch_review_comment(&state.db, &id, req, &masker)?;
    Ok(Json(json!({ "comment": comment })))
}

pub(crate) async fn delete_review_comment_handler(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let _deleted = delete_review_comment(&state.db, &id)?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SendBatchReq {
    thread_id: String,
    comment_ids: Vec<String>,
    intro: Option<String>,
}

pub(crate) async fn post_review_comments_send_batch(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SendBatchReq>,
) -> ApiResult {
    let masker = state.vault.masker();
    let res = send_review_batch(
        &state.db,
        &req.thread_id,
        &req.comment_ids,
        req.intro.as_deref(),
        &masker,
    )?;
    state.broadcast(json!({
        "type": "review.batch_sent",
        "projectId": res.project_id,
        "threadId": req.thread_id,
        "sentCount": res.sent_count
    }));
    state.broadcast(json!({ "type": "thread.updated", "threadId": req.thread_id }));
    Ok(Json(serde_json::to_value(res).unwrap_or_default()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ArtifactDecisionReq {
    #[serde(default)]
    expected_version: i64,
    expected_status: Option<String>,
    decision: String,
    #[serde(default)]
    note: String,
    thread_id: Option<String>,
}

pub(crate) async fn post_artifact_decision(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<ArtifactDecisionReq>,
) -> ApiResult {
    let masker = state.vault.masker();
    let (artifact, decision) = record_artifact_decision(
        &state.db,
        &id,
        &req.decision,
        &req.note,
        DecisionTarget {
            thread_id: req.thread_id.as_deref(),
            expected_version: req.expected_version,
            expected_status: req.expected_status.as_deref(),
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
        state.broadcast(json!({
            "type": "thread.updated",
            "threadId": decision.thread_id
        }));
    }
    Ok(Json(json!({ "artifact": artifact, "decision": decision })))
}

pub(crate) async fn get_artifact_raw(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> Result<Response, ApiError> {
    let found: Option<(String, String, bool)> = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT kind, content, EXISTS(SELECT 1 FROM review_versions r WHERE r.artifact_id = a.id AND r.version = a.version) FROM artifacts a WHERE a.id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let Some((kind, content, review_copy)) = found else {
        return Err(ApiError::not_found(
            "artifact_not_found",
            "Artifact not found.",
        ));
    };
    let masker = state.vault.masker();
    let (content_type, body) = render_raw_artifact(&kind, &content, &masker);

    let mut resp = (StatusCode::OK, body).into_response();
    let headers = resp.headers_mut();
    if let Ok(ct) = header::HeaderValue::from_str(&content_type) {
        headers.insert(header::CONTENT_TYPE, ct);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        header::HeaderValue::from_static(if review_copy {
            // A saved review must remain static even when opened in the older preview pane.
            "default-src 'none'; img-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'; sandbox"
        } else {
            RAW_ARTIFACT_CSP
        }),
    );
    Ok(resp)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ValidatePreviewUrlReq {
    project_id: Option<String>,
    url: String,
}

pub(crate) async fn post_preview_validate_url(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ValidatePreviewUrlReq>,
) -> Json<Value> {
    let root = state.project_root(req.project_id.as_deref());
    let resolved = state
        .settings
        .resolve(req.project_id.as_deref(), root.as_deref());
    let validation = validate_preview_url(&req.url, &resolved.effective);
    Json(serde_json::to_value(validation).unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaInspectReq {
    project_id: String,
    worktree: Option<String>,
    path: String,
}

pub(crate) async fn post_media_inspect(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MediaInspectReq>,
) -> ApiResult {
    let root = require_project_root(&state, &req.project_id)?;
    let wt_name = req.worktree.as_deref().unwrap_or("main");
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let info = inspect_local_media(&wt_dir, &req.project_id, wt_name, &req.path)?;
    Ok(Json(serde_json::to_value(info).unwrap_or_default()))
}

pub(crate) async fn get_media_stream(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
    req_headers: HeaderMap,
) -> Result<Response, ApiError> {
    let pid = q
        .get("project_id")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| ApiError::bad_request("missing_project_id", "project_id is required."))?;
    let wt_name = q.get("worktree").map(String::as_str).unwrap_or("main");
    let rel_raw = q.get("path").map(String::as_str).unwrap_or("");
    let root = require_project_root(&state, pid)?;
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let (rel, mut file) = vectocode_core::review::media::open_media(&wt_dir, rel_raw)?;

    let (mime, _kind) = detect_media_mime_and_kind(&rel);
    // Ordinary browser downloads must not be cut off at the preview limit.
    // Continue to mask text through the existing preview path below.
    if q.get("download").is_some_and(|s| s == "1") && !is_text_mime(mime) {
        let size = file
            .metadata()
            .map_err(|e| ApiError::internal(e.to_string()))?
            .len();
        let stream = futures_util::stream::try_unfold(
            (tokio::fs::File::from_std(file), size),
            |(mut file, left)| async move {
                use tokio::io::AsyncReadExt;
                if left == 0 {
                    return Ok::<_, std::io::Error>(None);
                }
                let mut bytes = vec![0u8; left.min(128 * 1024) as usize];
                file.read_exact(&mut bytes).await?;
                let remaining = left - bytes.len() as u64;
                Ok(Some((bytes, (file, remaining))))
            },
        );
        let mut response = Response::new(axum::body::Body::from_stream(stream));
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/octet-stream"),
        );
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, size.into());
        response.headers_mut().insert(
            header::CONTENT_DISPOSITION,
            header::HeaderValue::from_static("attachment"),
        );
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            header::HeaderValue::from_static("no-store"),
        );
        return Ok(response);
    }
    let range_hdr = req_headers.get(header::RANGE).and_then(|v| v.to_str().ok());

    // Text files pass through SecretMasker
    if is_text_mime(mime) {
        let mut raw_bytes = Vec::new();
        file.take(64 * 1024 * 1024 + 1)
            .read_to_end(&mut raw_bytes)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        if raw_bytes.len() > 64 * 1024 * 1024 {
            return Err(ApiError::bad_request(
                "large_text",
                "Choose a smaller text excerpt.",
            ));
        }
        let masked_bytes = state
            .vault
            .masker()
            .mask(&String::from_utf8_lossy(&raw_bytes))
            .into_bytes();
        let total = masked_bytes.len() as u64;
        return build_stream_response(mime, total, range_hdr, |start, len| {
            Ok(masked_bytes[start as usize..(start + len) as usize].to_vec())
        });
    }

    // Binary / large media (zero upload cap: seeks straight on disk without loading full file!)
    let total = file
        .metadata()
        .map_err(|e| ApiError::internal(e.to_string()))?
        .len();
    build_stream_response(mime, total, range_hdr, |start, len| {
        let f = &mut file;
        f.seek(SeekFrom::Start(start))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let mut buf = vec![0u8; len as usize];
        f.read_exact(&mut buf)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        Ok(buf)
    })
}

pub(crate) fn build_stream_response<F>(
    mime: &str,
    total_len: u64,
    range_hdr: Option<&str>,
    read_slice: F,
) -> Result<Response, ApiError>
where
    F: FnOnce(u64, u64) -> Result<Vec<u8>, ApiError>,
{
    let range_max_chunk: u64 = 4 * 1024 * 1024;
    let full_max_chunk: u64 = 64 * 1024 * 1024;
    if let Some(rh) = range_hdr {
        let Some((start, raw_end)) = parse_byte_range(rh, total_len) else {
            let mut resp = (StatusCode::RANGE_NOT_SATISFIABLE, Vec::<u8>::new()).into_response();
            if let Ok(cr) = header::HeaderValue::from_str(&format!("bytes */{total_len}")) {
                resp.headers_mut().insert(header::CONTENT_RANGE, cr);
            }
            return Ok(resp);
        };
        let end = raw_end
            .min(start.saturating_add(range_max_chunk - 1))
            .min(total_len - 1);
        let len = end - start + 1;
        let bytes = read_slice(start, len)?;
        let mut resp = (StatusCode::PARTIAL_CONTENT, bytes).into_response();
        let headers = resp.headers_mut();
        if let Ok(ct) = header::HeaderValue::from_str(mime) {
            headers.insert(header::CONTENT_TYPE, ct);
        }
        headers.insert(
            header::CONTENT_DISPOSITION,
            header::HeaderValue::from_static("inline"),
        );
        headers.insert(
            header::ACCEPT_RANGES,
            header::HeaderValue::from_static("bytes"),
        );
        if let Ok(cr) = header::HeaderValue::from_str(&format!("bytes {start}-{end}/{total_len}")) {
            headers.insert(header::CONTENT_RANGE, cr);
        }
        if let Ok(cl) = header::HeaderValue::from_str(&len.to_string()) {
            headers.insert(header::CONTENT_LENGTH, cl);
        }
        headers.insert(
            header::X_CONTENT_TYPE_OPTIONS,
            header::HeaderValue::from_static("nosniff"),
        );
        return Ok(resp);
    }

    let len = total_len.min(full_max_chunk);
    let bytes = if len == 0 {
        Vec::new()
    } else {
        read_slice(0, len)?
    };
    let mut resp = (StatusCode::OK, bytes).into_response();
    let headers = resp.headers_mut();
    if let Ok(ct) = header::HeaderValue::from_str(mime) {
        headers.insert(header::CONTENT_TYPE, ct);
    }
    headers.insert(
        header::CONTENT_DISPOSITION,
        header::HeaderValue::from_static("inline"),
    );
    headers.insert(
        header::ACCEPT_RANGES,
        header::HeaderValue::from_static("bytes"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    Ok(resp)
}

pub(crate) async fn post_browser_session(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateBrowserSessionInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid_opt = req
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "default");
    let root = state.project_root(pid_opt);
    let resolved = state.settings.resolve(pid_opt, root.as_deref());
    let session =
        launch_browser_session(&state.db, req, &resolved.effective, is_test_adapter_mode())?;
    if !session.save_history {
        let mut mem = state
            .memory_browser_sessions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        mem.insert(0, session.clone());
        mem.truncate(50);
    }
    Ok((StatusCode::CREATED, Json(json!({ "session": session }))))
}

pub(crate) async fn get_browser_sessions(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let mut sessions = list_persisted_browser_sessions(&state.db, pid)?;
    let mem = state
        .memory_browser_sessions
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    for s in mem.iter() {
        if let Some(p) = pid.map(str::trim).filter(|x| !x.is_empty())
            && s.project_id != p
        {
            continue;
        }
        if !sessions.iter().any(|existing| existing.id == s.id) {
            sessions.push(s.clone());
        }
    }
    sessions.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(Json(json!({ "sessions": sessions })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaExtractReq {
    project_id: String,
    worktree: Option<String>,
    path: String,
    #[serde(flatten)]
    options: vectocode_core::review::MediaExtractOptions,
}

pub(crate) async fn post_media_extract(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MediaExtractReq>,
) -> ApiResult {
    let root = require_project_root(&state, &req.project_id)?;
    let wt_name = req.worktree.as_deref().unwrap_or("main");
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let masker = state.vault.masker();
    let result =
        extract_local_media(&wt_dir, &state.db.data_dir, &req.path, req.options, &masker).await?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}


// =========================================================================
// 11b. Live Chromium Browser (CDP Screencast & Computer Use)
// =========================================================================

pub(crate) async fn get_browser_live_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let st = state.live_browser.status().await;
    Json(serde_json::to_value(st).unwrap_or_else(|_| json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct BrowserTabReq {
    action: String,
    id: String,
    active_tab: String,
}
pub(crate) async fn post_browser_tab(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BrowserTabReq>,
) -> ApiResult {
    let result = state
        .live_browser
        .change_tab(&req.action, &req.id, &req.active_tab)
        .await?;
    Ok(Json(json!(result)))
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveBrowserStartReq {
    #[serde(flatten)]
    base: StartBrowserReq,
    #[serde(alias = "deviceScaleFactor", alias = "device_scale_factor")]
    dpr: Option<f64>,
}

pub(crate) async fn post_browser_live_start(
    State(state): State<Arc<AppState>>,
    body: Option<Json<LiveBrowserStartReq>>,
) -> ApiResult {
    let req = body.map(|Json(r)| r).unwrap_or_default();
    let st = state.live_browser.start_with_dpr(req.base, req.dpr).await?;
    Ok(Json(serde_json::to_value(st).unwrap_or_else(|_| json!({}))))
}

pub(crate) async fn post_browser_live_stop(State(state): State<Arc<AppState>>) -> Json<Value> {
    state.live_browser.stop().await;
    let st = state.live_browser.status().await;
    Json(json!({ "ok": true, "status": st }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveBrowserResizeReq {
    width: u32,
    height: u32,
    #[serde(alias = "deviceScaleFactor", alias = "device_scale_factor")]
    dpr: Option<f64>,
}

pub(crate) async fn post_browser_live_resize(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LiveBrowserResizeReq>,
) -> ApiResult {
    state
        .live_browser
        .resize_with_dpr(req.width, req.height, req.dpr)
        .await?;
    let st = state.live_browser.status().await;
    Ok(Json(json!({
        "ok": true,
        "width": st.width,
        "height": st.height,
        "dpr": st.dpr
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveBrowserNavigateReq {
    url: String,
    width: Option<u32>,
    height: Option<u32>,
    #[serde(alias = "deviceScaleFactor", alias = "device_scale_factor")]
    dpr: Option<f64>,
}

pub(crate) async fn post_browser_live_navigate(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LiveBrowserNavigateReq>,
) -> ApiResult {
    if req.width.is_some() || req.height.is_some() || req.dpr.is_some() {
        let cur = state.live_browser.status().await;
        if cur.running {
            let w = req.width.unwrap_or(cur.width);
            let h = req.height.unwrap_or(cur.height);
            if let Err(err) = state.live_browser.resize_with_dpr(w, h, req.dpr).await {
                tracing::warn!(error = %err, "live browser pre-navigate resize failed");
            }
        }
    }
    let st = state.live_browser.navigate(&req.url).await?;
    Ok(Json(serde_json::to_value(st).unwrap_or_else(|_| json!({}))))
}

pub(crate) async fn post_browser_live_action(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BrowserActionReq>,
) -> ApiResult {
    let res = state.live_browser.perform_action(req).await?;
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn get_browser_live_snapshot(State(state): State<Arc<AppState>>) -> ApiResult {
    let snap = state.live_browser.snapshot().await?;
    Ok(Json(
        serde_json::to_value(snap).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn get_browser_live_screenshot(State(state): State<Arc<AppState>>) -> ApiResult {
    let png_base64 = state.live_browser.screenshot().await?;
    Ok(Json(json!({
        "pngBase64": png_base64,
        "data": png_base64
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LiveBrowserVaultFillReq {
    entry_id: Option<String>,
    id: Option<String>,
    #[serde(default)]
    submit: bool,
}

pub(crate) async fn post_browser_live_vault_fill(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LiveBrowserVaultFillReq>,
) -> ApiResult {
    let entry_id = req
        .entry_id
        .or(req.id)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("missing_entry_id", "entryId is required."))?;
    let res = state
        .live_browser
        .vault_fill(&state.vault, &entry_id, req.submit)
        .await?;
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}

pub(crate) async fn ws_browser(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| handle_browser_ws(socket, state))
}

pub(crate) async fn handle_browser_ws(socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.live_browser.subscribe();
    let (mut sender, mut receiver) = socket.split();

    let st = state.live_browser.status().await;
    let initial_meta = BrowserWsEvent::Meta {
        running: st.running,
        visible: st.visible,
        url: st.url,
        title: st.title,
        width: st.width,
        height: st.height,
        dpr: st.dpr,
    };
    if let Ok(txt) = serde_json::to_string(&initial_meta)
        && sender.send(WsMessage::Text(txt.into())).await.is_err()
    {
        return;
    }
    if let Some(frame) = state.live_browser.latest_frame().await
        && let Ok(txt) = serde_json::to_string(&frame)
        && sender.send(WsMessage::Text(txt.into())).await.is_err()
    {
        return;
    }

    let send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Ok(txt) = serde_json::to_string(&ev)
                        && sender.send(WsMessage::Text(txt.into())).await.is_err()
                    {
                        break;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        match msg {
            WsMessage::Text(raw) => {
                let Ok(v) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                match v["type"].as_str().unwrap_or("") {
                    "mouse" => {
                        let ev = v["event"]
                            .as_str()
                            .or_else(|| v["eventType"].as_str())
                            .unwrap_or("mouseMoved");
                        let x = v["x"].as_f64().unwrap_or(0.0);
                        let y = v["y"].as_f64().unwrap_or(0.0);
                        let button = v["button"].as_str().unwrap_or("left");
                        let click_count = v["clickCount"].as_u64().unwrap_or(1) as u32;
                        let delta_x = v["deltaX"].as_f64().unwrap_or(0.0);
                        let delta_y = v["deltaY"].as_f64().unwrap_or(0.0);
                        if let Err(err) = state
                            .live_browser
                            .dispatch_mouse(ev, x, y, button, click_count, delta_x, delta_y)
                            .await
                        {
                            tracing::warn!(error = %err, event = ev, "live browser ws mouse dispatch failed");
                        }
                    }
                    "key" => {
                        let ev = v["event"]
                            .as_str()
                            .or_else(|| v["eventType"].as_str())
                            .unwrap_or("keyDown");
                        let key = v["key"].as_str().unwrap_or("");
                        let code = v["code"].as_str().unwrap_or("");
                        let text = v["text"].as_str().unwrap_or("");
                        let modifiers = v["modifiers"].as_u64().unwrap_or(0) as u32;
                        if let Err(err) = state
                            .live_browser
                            .dispatch_key(ev, key, code, text, modifiers)
                            .await
                        {
                            tracing::warn!(error = %err, event = ev, "live browser ws key dispatch failed");
                        }
                    }
                    "text" => {
                        if let Some(text) = v["text"].as_str()
                            && let Err(err) = state.live_browser.insert_text(text).await
                        {
                            tracing::warn!(error = %err, "live browser ws text insert failed");
                        }
                    }
                    "resize" => {
                        let w = v["width"].as_u64().unwrap_or(1280) as u32;
                        let h = v["height"].as_u64().unwrap_or(800) as u32;
                        let dpr = v["dpr"]
                            .as_f64()
                            .or_else(|| v["deviceScaleFactor"].as_f64())
                            .or_else(|| v["device_scale_factor"].as_f64());
                        if let Err(err) = state.live_browser.resize_with_dpr(w, h, dpr).await {
                            tracing::warn!(error = %err, "live browser ws resize failed");
                        }
                    }
                    "nav" => {
                        let dpr = v["dpr"]
                            .as_f64()
                            .or_else(|| v["deviceScaleFactor"].as_f64())
                            .or_else(|| v["device_scale_factor"].as_f64());
                        if let Some(d) = dpr {
                            let cur = state.live_browser.status().await;
                            if cur.running
                                && let Err(err) = state
                                    .live_browser
                                    .resize_with_dpr(cur.width, cur.height, Some(d))
                                    .await
                            {
                                tracing::warn!(error = %err, "live browser ws nav resize failed");
                            }
                        }
                        if let Some(url) = v["url"].as_str()
                            && let Err(err) = state.live_browser.navigate(url).await
                        {
                            tracing::warn!(error = %err, "live browser ws navigate failed");
                        }
                    }
                    "back" => {
                        if let Err(err) = state.live_browser.back().await {
                            tracing::warn!(error = %err, "live browser ws back failed");
                        }
                    }
                    "forward" => {
                        if let Err(err) = state.live_browser.forward().await {
                            tracing::warn!(error = %err, "live browser ws forward failed");
                        }
                    }
                    "reload" => {
                        if let Err(err) = state.live_browser.reload().await {
                            tracing::warn!(error = %err, "live browser ws reload failed");
                        }
                    }
                    _ => {}
                }
            }
            WsMessage::Close(_) => break,
            _ => {}
        }
    }

    send_task.abort();
}

// =========================================================================
// 11d. Managed Local Preview Servers (Decoupled from AI turn lifecycle)
// =========================================================================

pub(crate) fn preview_servers_router() -> Router<Arc<AppState>> {
    Router::new()
        .route(
            "/api/preview-servers",
            get(list_preview_servers).post(start_preview_server),
        )
        .route("/api/preview-servers/{id}", delete(stop_preview_server))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StartPreviewServerReq {
    #[serde(default)]
    pub(crate) project_id: Option<String>,
    #[serde(default)]
    pub(crate) worktree: Option<String>,
    pub(crate) command: String,
    #[serde(default)]
    pub(crate) port_hint: Option<u16>,
}

pub(crate) async fn list_preview_servers(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q
        .get("project_id")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());
    let servers = state.preview_servers.list(pid);
    Ok(Json(json!({ "servers": servers })))
}

pub(crate) async fn start_preview_server(
    State(state): State<Arc<AppState>>,
    Json(req): Json<StartPreviewServerReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let cmd = req.command.trim();
    if cmd.is_empty() {
        return Err(ApiError::bad_request(
            "invalid_preview_command",
            "Preview server command cannot be empty.",
        ));
    }
    let pid = normalize_project_id(req.project_id.as_deref());
    let wt = req
        .worktree
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
        .to_string();
    let root = state.project_root(Some(&pid));
    let cwd = execution_dir(
        &state.db.data_dir,
        Some(&pid),
        root.as_deref(),
        Some(&wt),
    )
    .map_err(|e| ApiError::bad_request("invalid_preview_cwd", e.to_string()))?;

    let server = state
        .preview_servers
        .start(&pid, &wt, &cwd, cmd, req.port_hint)
        .map_err(|msg| ApiError::bad_request("preview_server_failed", msg))?;
    state.broadcast(json!({
        "type": "preview_servers.updated",
        "projectId": pid,
        "id": server.id,
    }));
    Ok((StatusCode::CREATED, Json(json!({ "server": server }))))
}

pub(crate) async fn stop_preview_server(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let stopped = state
        .preview_servers
        .stop(&id)
        .map_err(|msg| ApiError::internal(msg))?;
    state.broadcast(json!({
        "type": "preview_servers.updated",
        "id": id,
    }));
    Ok(Json(json!({ "ok": true, "id": id, "stopped": stopped })))
}
