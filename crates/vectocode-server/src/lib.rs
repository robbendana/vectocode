use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tower_http::services::{ServeDir, ServeFile};
use vectocode_core::adapters::{
    AdapterRunRequest, detect_local_endpoints, is_test_adapter_mode, list_providers,
    model_context_window, run_doctor, run_prompt,
};
use vectocode_core::browser::{
    BrowserActionReq, BrowserError, BrowserWsEvent, LiveBrowserManager, StartBrowserReq,
};
use vectocode_core::commands::{
    CommandContext, effective_autocompact_ceiling, execute_command, list_commands,
    list_queued_steers, queue_steer_message, resolve_mentions, run_compaction,
};
use vectocode_core::companion::{
    CompanionError, KeepAwakeController, build_companion_overview, companion_status,
    desktop_capabilities, pair_companion, pick_files, pick_folder, revoke_companion,
    verify_companion_auth,
};
use vectocode_core::db::{Db, general_workspace_dir, normalize_project_id, now_ms};
use vectocode_core::extensions::{
    create_skill, delete_skill, get_mcp_config, get_project_memory, list_rules, save_mcp_config,
    save_rule, scan_skills, set_project_memory,
};
use vectocode_core::git::{
    GitError, create_checkpoint_ref, create_worktree, default_branch_for, get_diff,
    is_forbidden_secret_path, is_safe_relative_path, list_files, list_worktrees,
    read_file_content, remove_worktree, resolve_worktree_path, revert_hunk, rewind_to_ref,
    run_hook_command, stage_hunk, sweep_orphan_worktrees,
};
use vectocode_core::orchestrator::{
    HeavyBuildLimiter, HiveRunParams, HiveWorkerSpec, OrchError, RunRegistry, ThreadRunParams,
    acquire_lease, apply_triage_action, cancel_thread_run, create_hive_post,
    infer_provider_for_model, list_hive_posts, list_leases, list_thread_runs, list_triage_items,
    release_lease, spawn_thread_run, start_hive_run,
};
use vectocode_core::passwords::{self, PasswordError, PasswordInput};
use vectocode_core::pty::PtySession;
use vectocode_core::quota::{fetch_quota_snapshot, refresh_all_quotas};
use vectocode_core::{computer, connectors, github, keys, mcp_builtin};
use vectocode_core::review::{
    BrowserSession, CreateBrowserSessionInput, CreateReviewCommentInput, PatchReviewCommentInput,
    RAW_ARTIFACT_CSP, ReviewCommentFilter, ReviewError, create_review_comment,
    delete_review_comment, detect_media_mime_and_kind, extract_local_media, inspect_local_media,
    is_text_mime, launch_browser_session, list_persisted_browser_sessions, list_review_comments,
    parse_byte_range, patch_review_comment, record_artifact_decision, render_raw_artifact,
    send_review_batch, validate_preview_url,
};
use vectocode_core::schedules::{
    CreateScheduleInput, PatchScheduleInput, ScheduleError, create_schedule, delete_schedule,
    list_schedules, update_schedule,
};
use vectocode_core::settings::{
    HOOK_EVENTS, SettingsError, SettingsStore, detect_system_ram, parity_schema_json,
    parse_hook_definitions,
};
use vectocode_core::vault::{SecretVault, VaultError};
use vectocode_core::voice::{
    PatchVoiceConfig, RealtimeUpstreamBridge, UpstreamVoiceOut, VoiceDispatchRequest, VoiceEngine,
    VoiceError, pcm16_to_wav, synthesize_local_piper, transcribe_local_whisper, transcribe_wav,
};

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub settings: SettingsStore,
    pub vault: SecretVault,
    pub limiter: HeavyBuildLimiter,
    pub run_registry: RunRegistry,
    pub voice: VoiceEngine,
    pub keep_awake: KeepAwakeController,
    pub live_browser: Arc<LiveBrowserManager>,
    pub events_tx: broadcast::Sender<Value>,
    pub desktop_focus_tx: broadcast::Sender<()>,
    pub desktop_focus_token: Arc<Mutex<Option<String>>>,
    pub ui_dist_dir: PathBuf,
    pub memory_browser_sessions: Arc<Mutex<Vec<BrowserSession>>>,
}

impl AppState {
    pub fn new(data_dir: PathBuf, ui_dist_dir: PathBuf) -> Result<Self, String> {
        let db = Db::open_in_dir(&data_dir).map_err(|e| e.to_string())?;
        let settings = SettingsStore::new(data_dir.clone(), json!({}));
        let vault = SecretVault::new(data_dir.clone(), false);
        let _ = passwords::sync_masker(&vault, &data_dir);
        let live_browser = Arc::new(LiveBrowserManager::new(data_dir));
        let limiter = HeavyBuildLimiter::new();
        let run_registry = RunRegistry::new();
        let voice = VoiceEngine::new();
        let keep_awake = KeepAwakeController::new();
        let resolved = settings.resolve(None, None);
        if resolved.effective["keepAwake"].as_bool().unwrap_or(false) {
            let _ = keep_awake.set_enabled(true);
        }
        let (events_tx, _) = broadcast::channel(256);
        let (desktop_focus_tx, _) = broadcast::channel(16);
        Ok(Self {
            db,
            settings,
            vault,
            limiter,
            run_registry,
            voice,
            keep_awake,
            live_browser,
            events_tx,
            desktop_focus_tx,
            desktop_focus_token: Arc::new(Mutex::new(None)),
            ui_dist_dir,
            memory_browser_sessions: Arc::new(Mutex::new(Vec::new())),
        })
    }

    pub fn broadcast(&self, event: Value) {
        let _ = self.events_tx.send(event);
    }

    pub fn project_root(&self, project_id: Option<&str>) -> Option<PathBuf> {
        let pid = project_id
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "default")?;
        self.db
            .with(|c| {
                let path: Option<String> = c
                    .query_row(
                        "SELECT path FROM projects WHERE id = ?1",
                        [pid],
                        |r| r.get(0),
                    )
                    .ok();
                Ok(path.map(PathBuf::from))
            })
            .ok()
            .flatten()
    }
}

pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    fn bad_request(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: msg.into(),
        }
    }

    fn forbidden(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code,
            message: msg.into(),
        }
    }

    fn not_found(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: msg.into(),
        }
    }

    fn conflict(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: msg.into(),
        }
    }

    fn service_unavailable(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code,
            message: msg.into(),
        }
    }

    fn internal(msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            code: "internal_error",
            message: msg.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({ "error": self.message, "code": self.code })),
        )
            .into_response()
    }
}

impl From<GitError> for ApiError {
    fn from(e: GitError) -> Self {
        match e {
            GitError::Invalid(m) => Self::bad_request("invalid_request", m),
            GitError::Forbidden(m) => Self::forbidden("forbidden_path", m),
            GitError::HookBlocked(m) => Self::conflict("hook_blocked", m),
            GitError::CommandFailed(m) => Self::bad_request("git_error", m),
            GitError::Io(err) => Self::internal(err.to_string()),
        }
    }
}

impl From<SettingsError> for ApiError {
    fn from(e: SettingsError) -> Self {
        match e {
            SettingsError::Invalid(m) => Self::bad_request("invalid_setting", m),
            other => Self::internal(other.to_string()),
        }
    }
}

impl From<VaultError> for ApiError {
    fn from(e: VaultError) -> Self {
        match e {
            VaultError::InvalidKey(m) => Self::bad_request("invalid_secret_name", m),
            VaultError::Backend(m) => Self::bad_request("vault_error", m),
            other => Self::internal(other.to_string()),
        }
    }
}

impl From<OrchError> for ApiError {
    fn from(e: OrchError) -> Self {
        match e {
            OrchError::Conflict(m) => Self::conflict("lease_conflict", m),
            OrchError::Invalid(m) => Self::bad_request("invalid_request", m),
            OrchError::Db(err) => Self::internal(err.to_string()),
        }
    }
}

impl From<ScheduleError> for ApiError {
    fn from(e: ScheduleError) -> Self {
        match e {
            ScheduleError::Invalid(m) => Self::bad_request("invalid_schedule", m),
            ScheduleError::Db(err) => Self::internal(err.to_string()),
        }
    }
}

impl From<ReviewError> for ApiError {
    fn from(e: ReviewError) -> Self {
        match e {
            ReviewError::Invalid(m) => Self::bad_request("invalid_review_request", m),
            ReviewError::NotFound(m) => Self::not_found("not_found", m),
            ReviewError::Forbidden(m) => Self::forbidden("forbidden_path", m),
            ReviewError::UrlNotAllowlisted(m) => Self::forbidden("url_not_allowlisted", m),
            ReviewError::Db(err) => Self::internal(err.to_string()),
            ReviewError::Io(err) => Self::internal(err.to_string()),
        }
    }
}

impl From<VoiceError> for ApiError {
    fn from(e: VoiceError) -> Self {
        match e {
            VoiceError::Invalid(m) => Self::bad_request("invalid_voice_request", m),
            VoiceError::NotFound(m) => Self::not_found("voice_session_not_found", m),
            VoiceError::SsrfBlocked(m) => Self::bad_request("ssrf_blocked", m),
            VoiceError::Db(err) => Self::internal(err.to_string()),
        }
    }
}

impl From<CompanionError> for ApiError {
    fn from(e: CompanionError) -> Self {
        match e {
            CompanionError::Invalid(m) => Self::bad_request("invalid_companion_request", m),
            CompanionError::Unauthorized => Self {
                status: StatusCode::UNAUTHORIZED,
                code: "unauthorized",
                message: "Valid Phone Companion token or pairing code is required.".into(),
            },
            CompanionError::Db(err) => Self::internal(err.to_string()),
        }
    }
}

impl From<PasswordError> for ApiError {
    fn from(e: PasswordError) -> Self {
        match e {
            PasswordError::Invalid(m) => Self::bad_request("invalid_password_request", m),
            PasswordError::NotFound(m) => Self::not_found("password_not_found", m),
            PasswordError::Vault(m) => Self::bad_request("password_vault_error", m),
            PasswordError::Sqlite(err) => Self::internal(err.to_string()),
            PasswordError::Io(err) => Self::internal(err.to_string()),
        }
    }
}

impl From<BrowserError> for ApiError {
    fn from(e: BrowserError) -> Self {
        match e {
            BrowserError::Blocked(m) => Self::forbidden("browser_blocked", m),
            BrowserError::Unavailable(m) => Self::service_unavailable("browser_unavailable", m),
            BrowserError::Invalid(m) => Self::bad_request("invalid_browser_request", m),
            BrowserError::Engine(m) => Self::internal(m),
        }
    }
}

type ApiResult<T = Json<Value>> = Result<T, ApiError>;

fn ts_to_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

async fn ui_cache_headers(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let path = req.uri().path().to_string();
    let mut res = next.run(req).await;
    if !path.starts_with("/api/") && !path.starts_with("/ws/") {
        if path.starts_with("/assets/") {
            res.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
        } else {
            res.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("no-store, no-cache, must-revalidate, max-age=0"),
            );
            res.headers_mut()
                .insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
            res.headers_mut()
                .insert(header::EXPIRES, HeaderValue::from_static("0"));
            res.headers_mut().remove(header::LAST_MODIFIED);
            res.headers_mut().remove(header::ETAG);
        }
    }
    res
}

pub fn build_router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        // 1. Health, System Info & Doctor
        .route("/api/health", get(health_handler))
        .route("/api/system/info", get(system_info_handler))
        .route("/api/doctor", get(doctor_handler))
        // 2. Projects & Worktrees
        .route("/api/projects", get(list_projects).post(create_project))
        .route(
            "/api/projects/{id}",
            delete(delete_project).patch(patch_project),
        )
        .route(
            "/api/projects/{id}/worktrees",
            get(list_project_worktrees).post(create_project_worktree),
        )
        .route(
            "/api/projects/{id}/worktrees/{wt_id}",
            delete(delete_project_worktree),
        )
        .route("/api/projects/{id}/files", get(list_project_files))
        .route("/api/projects/{id}/file-content", get(read_project_file))
        .route("/api/projects/{id}/diff", get(project_diff))
        .route("/api/projects/{id}/diff/stage-hunk", post(project_stage_hunk))
        .route("/api/projects/{id}/diff/revert-hunk", post(project_revert_hunk))
        .route(
            "/api/projects/{id}/checkpoints",
            get(list_project_checkpoints).post(create_project_checkpoint),
        )
        .route("/api/projects/{id}/rewind", post(project_rewind))
        .route(
            "/api/projects/{id}/setup-scripts/run",
            post(run_project_setup_scripts),
        )
        // 3. Threads, Messages, Steering & Auto-Compacting
        .route("/api/threads", get(list_threads).post(create_thread))
        .route("/api/threads/{id}", patch(patch_thread).delete(delete_thread))
        .route(
            "/api/threads/{id}/messages",
            get(get_thread_messages).post(post_thread_message),
        )
        .route(
            "/api/threads/{id}/runs",
            get(get_thread_runs).post(post_thread_run),
        )
        .route(
            "/api/threads/{id}/runs/{run_id}/cancel",
            post(post_thread_run_cancel),
        )
        .route("/api/threads/{id}/steer", post(post_thread_steer))
        .route("/api/threads/{id}/compact", post(post_thread_compact))
        .route("/api/threads/{id}/context", get(get_thread_context))
        // 4. VectoHive & Work Triage
        .route("/api/hive/posts", get(get_hive_posts).post(post_hive_post))
        .route("/api/hive/leases", get(get_hive_leases).post(post_hive_lease))
        .route("/api/hive/leases/{id}", delete(delete_hive_lease))
        .route("/api/hive/runs", post(post_hive_run))
        .route("/api/work/triage", get(get_work_triage))
        .route("/api/work/triage/{id}/action", post(post_triage_action))
        // 5. Slash Commands & Mentions
        .route("/api/commands", get(get_commands))
        .route("/api/commands/execute", post(post_execute_command))
        .route("/api/mentions", get(get_mentions))
        // 6. Settings
        .route("/api/settings", get(get_settings))
        .route("/api/settings/schema", get(get_settings_schema))
        .route("/api/settings/{scope}", put(put_settings_scope))
        // 7. Vault, Password Vault & Secret Masking
        .route("/api/vault/secrets", get(get_vault_secrets).post(post_vault_secret))
        .route(
            "/api/vault/secrets/{name}",
            put(put_vault_secret).delete(delete_vault_secret),
        )
        .route(
            "/api/vault/secrets/{name}/verify",
            post(post_vault_verify_secret),
        )
        .route("/api/vault/detect", post(post_vault_detect))
        .route("/api/vault/mask-preview", post(post_vault_mask_preview))
        .route("/api/passwords/status", get(get_passwords_status))
        .route("/api/passwords", get(get_passwords).post(post_password))
        .route("/api/passwords/match", get(get_passwords_match))
        .route("/api/passwords/import", post(post_passwords_import))
        .route(
            "/api/passwords/{id}",
            put(put_password).delete(delete_password),
        )
        .route("/api/passwords/{id}/secret", get(get_password_secret))
        // 8. Quota & Providers
        .route("/api/quota", get(get_quota))
        .route("/api/quota/refresh", post(post_quota_refresh))
        .route("/api/providers", get(get_providers))
        .route("/api/providers/detect-local", post(post_detect_local_providers))
        // 8b. Inherited GitHub App Connector
        .route("/api/github/status", get(get_github_status))
        .route("/api/github/setup", post(post_github_setup))
        .route("/api/github/launch", get(get_github_launch))
        .route("/api/github/created", get(get_github_created))
        .route("/api/github/sign-in", post(post_github_sign_in))
        .route("/api/github/callback", get(get_github_callback))
        .route("/api/github/refresh", post(post_github_refresh))
        .route("/api/github/repos", get(get_github_repos))
        .route("/api/github/disconnect", post(post_github_disconnect))
        .route("/api/github/projects", post(post_github_project))
        .route("/api/projects/{id}/github", get(get_project_github))
        .route(
            "/api/projects/{id}/github/create-repo",
            post(post_project_github_create_repo),
        )
        .route("/api/projects/{id}/github/push", post(post_project_github_push))
        .route(
            "/api/projects/{id}/github/latest",
            post(post_project_github_latest),
        )
        .route("/api/projects/{id}/github/pr", post(post_project_github_pr))
        // 9. Extensions, Hooks, Schedules & Artifacts
        .route("/api/extensions/mcp", get(get_ext_mcp).put(put_ext_mcp))
        .route(
            "/api/extensions/skills",
            get(get_ext_skills).post(post_ext_skill),
        )
        .route(
            "/api/extensions/skills/{scope}/{slug}",
            delete(delete_ext_skill),
        )
        .route("/api/extensions/rules", get(get_ext_rules).put(put_ext_rules))
        .route("/api/extensions/memory", get(get_ext_memory).put(put_ext_memory))
        .route("/api/hooks", get(get_hooks).put(put_hooks))
        .route("/api/hooks/test", post(post_hooks_test))
        .route("/api/hooks/review", post(post_hooks_review))
        .route("/api/schedules", get(get_schedules).post(post_schedule))
        .route(
            "/api/schedules/{id}",
            patch(patch_schedule).delete(delete_schedule_handler),
        )
        .route("/api/artifacts", get(get_artifacts).post(post_artifact))
        // 11. Phase 2 Interactive Review, Pin Comments, Live Preview, Media & Dual Browser
        .route(
            "/api/review/comments",
            get(get_review_comments).post(post_review_comment),
        )
        .route(
            "/api/review/comments/send-batch",
            post(post_review_comments_send_batch),
        )
        .route(
            "/api/review/comments/{id}",
            patch(patch_review_comment_handler).delete(delete_review_comment_handler),
        )
        .route(
            "/api/artifacts/{id}/decision",
            post(post_artifact_decision),
        )
        .route("/api/artifacts/{id}/raw", get(get_artifact_raw))
        .route("/api/preview/validate-url", post(post_preview_validate_url))
        .route("/api/media/inspect", post(post_media_inspect))
        .route("/api/media/extract", post(post_media_extract))
        .route("/api/media/stream", get(get_media_stream))
        .route("/api/browser/session", post(post_browser_session))
        .route("/api/browser/sessions", get(get_browser_sessions))
        // 11b. Live Chromium Browser (CDP screencast & computer-use)
        .route("/api/browser/live/status", get(get_browser_live_status))
        .route("/api/browser/live/start", post(post_browser_live_start))
        .route("/api/browser/live/stop", post(post_browser_live_stop))
        .route("/api/browser/live/navigate", post(post_browser_live_navigate))
        .route("/api/browser/live/action", post(post_browser_live_action))
        .route("/api/browser/live/snapshot", get(get_browser_live_snapshot))
        .route("/api/browser/live/screenshot", get(get_browser_live_screenshot))
        .route(
            "/api/browser/live/vault-fill",
            post(post_browser_live_vault_fill),
        )
        // 11c. Desktop Computer Use, Connectors Hub & Built-in MCP
        .route("/api/computer/status", get(get_computer_status))
        .route("/api/computer/screenshot", get(get_computer_screenshot))
        .route("/api/computer/windows", get(get_computer_windows))
        .route("/api/computer/action", post(post_computer_action))
        .route("/api/connectors", get(get_connectors))
        .route("/api/connectors/{id}/connect", post(post_connector_connect))
        .route("/api/connectors/{id}/test", post(post_connector_test))
        .route(
            "/api/connectors/{id}/disconnect",
            post(post_connector_disconnect),
        )
        .route("/api/connectors/{id}/action", post(post_connector_action))
        .route("/api/mcp/builtin", post(post_mcp_builtin))
        // 12. Phase 3 Live Voice Command Center
        .route("/api/voice/status", get(get_voice_status))
        .route("/api/voice/voices", get(get_voice_voices))
        .route("/api/voice/config", put(put_voice_config))
        .route("/api/voice/snapshot", get(get_voice_snapshot))
        .route("/api/voice/session/start", post(post_voice_session_start))
        .route("/api/voice/session/stop", post(post_voice_session_stop))
        .route(
            "/api/voice/sessions/{id}/transcript",
            get(get_voice_session_transcript),
        )
        .route("/api/voice/barge-in", post(post_voice_barge_in))
        .route("/api/voice/dispatch", post(post_voice_dispatch))
        .route(
            "/api/voice/transcribe",
            post(post_voice_transcribe).layer(DefaultBodyLimit::max(8 * 1024 * 1024)),
        )
        // 13. Phase 4 Native Desktop Shell & Phone Companion
        .route("/api/desktop/capabilities", get(get_desktop_capabilities))
        .route("/api/desktop/focus", post(post_desktop_focus))
        .route("/api/system/pick-folder", post(post_system_pick_folder))
        .route("/api/system/pick-files", post(post_system_pick_files))
        .route("/api/system/open-external", post(post_system_open_external))
        .route("/api/desktop/keep-awake", post(post_desktop_keep_awake))
        .route("/api/companion/status", get(get_companion_status))
        .route("/api/companion/pair", post(post_companion_pair))
        .route("/api/companion/revoke", post(post_companion_revoke))
        .route("/api/companion/overview", get(get_companion_overview))
        .route(
            "/api/companion/triage/{id}/action",
            post(post_companion_triage_action),
        )
        .route("/api/companion/steer", post(post_companion_steer))
        // 10. WebSockets
        .route("/ws/terminal", get(ws_terminal))
        .route("/ws/events", get(ws_events))
        .route("/ws/voice", get(ws_voice))
        .route("/ws/browser", get(ws_browser))
        .with_state(state.clone());

    let index_html = state.ui_dist_dir.join("index.html");
    let app = if index_html.is_file() {
        let serve = ServeDir::new(&state.ui_dist_dir)
            .not_found_service(ServeFile::new(index_html));
        api.fallback_service(serve)
    } else {
        api.fallback(ui_placeholder_fallback)
    };
    app.layer(axum::middleware::from_fn(ui_cache_headers))
}

async fn ui_placeholder_fallback(uri: Uri) -> Response {
    if uri.path().starts_with("/api/") {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "API route not found.", "code": "not_found" })),
        )
            .into_response();
    }
    let html = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>VectoCode Local Server</title>
<style>
  body { background:#0b0c0e; color:#e6e8ec; font-family:Inter,system-ui,sans-serif; display:grid; place-items:center; min-height:100vh; margin:0; }
  .card { background:#111214; border:1px solid #24262d; border-radius:12px; padding:28px 32px; max-width:520px; }
  h1 { margin:0 0 10px; font-size:20px; }
  p { margin:0 0 14px; color:#a2a7b4; line-height:1.5; }
  code { background:#18191d; padding:3px 7px; border-radius:6px; font-family:monospace; color:#d7dce6; }
</style>
</head>
<body>
  <div class="card">
    <h1>VectoCode Core Server is Running</h1>
    <p>The local Rust API and WebSocket engine is online. Build the frontend bundle to load the full workbench UI:</p>
    <p><code>npm --prefix ui run build</code></p>
  </div>
</body>
</html>"#;
    (StatusCode::OK, [(header::CONTENT_TYPE, "text/html; charset=utf-8")], Html(html))
        .into_response()
}

// =========================================================================
// 1. Health, System Info & Doctor
// =========================================================================

async fn health_handler(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(json!({
        "ok": true,
        "version": vectocode_core::version(),
        "dataDir": if state.db.data_dir.exists() { "active" } else { "pending" },
        "testAdapter": is_test_adapter_mode()
    }))
}

async fn system_info_handler(State(state): State<Arc<AppState>>) -> Json<Value> {
    let ram = detect_system_ram();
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
        "activeHeavyBuilds": state.limiter.active_count(),
        "cpuCount": ram.cpu_count
    }))
}

async fn doctor_handler(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    let report = run_doctor(&state.vault, &resolved, root.as_deref());
    Json(serde_json::to_value(report).unwrap_or_default())
}

// =========================================================================
// 2. Projects & Worktrees
// =========================================================================

fn project_row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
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

async fn list_projects(State(state): State<Arc<AppState>>) -> ApiResult {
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
struct CreateProjectReq {
    name: String,
    path: String,
}

async fn create_project(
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

    // Startup orphan worktree sweep for the registered repository
    let _ = sweep_orphan_worktrees(&path);
    let default_branch = default_branch_for(&path);
    let id = format!("proj_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let norm_path = path.to_string_lossy().replace('\\', "/");

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO projects (id, name, path, default_branch, protected_branch, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?5)",
                rusqlite::params![id, name, norm_path, default_branch, now],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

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
struct PatchProjectReq {
    name: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
}

async fn patch_project(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchProjectReq>,
) -> ApiResult {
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
        return Err(ApiError::not_found("project_not_found", "Project not found."));
    };
    Ok(Json(json!({ "project": project })))
}

async fn delete_project(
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

fn require_project_root(state: &AppState, project_id: &str) -> Result<PathBuf, ApiError> {
    state
        .project_root(Some(project_id))
        .ok_or_else(|| ApiError::not_found("project_not_found", "Project not found."))
}

async fn list_project_worktrees(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let worktrees = list_worktrees(&root)?;
    Ok(Json(json!({ "worktrees": worktrees })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateWorktreeReq {
    name: String,
    base_branch: Option<String>,
    #[serde(default = "default_true_val")]
    run_setup: bool,
}

fn default_true_val() -> bool {
    true
}

async fn create_project_worktree(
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

async fn delete_project_worktree(
    State(state): State<Arc<AppState>>,
    UrlPath((id, wt_id)): UrlPath<(String, String)>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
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

    let _ = remove_worktree(
        &root,
        &wt_id,
        &remove_hooks,
        disable_all,
        &env_vars,
        &masker,
    )?;
    Ok(Json(json!({ "ok": true, "id": wt_id })))
}

async fn list_project_files(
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

async fn read_project_file(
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

async fn project_diff(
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
struct HunkActionReq {
    worktree: Option<String>,
    path: String,
    patch: String,
}

async fn project_stage_hunk(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<HunkActionReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    stage_hunk(&wt_dir, &req.path, &req.patch)?;
    Ok(Json(json!({ "ok": true })))
}

async fn project_revert_hunk(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<HunkActionReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    revert_hunk(&wt_dir, &req.path, &req.patch)?;
    Ok(Json(json!({ "ok": true })))
}

async fn list_project_checkpoints(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Query(_q): Query<HashMap<String, String>>,
) -> ApiResult {
    let _ = require_project_root(&state, &id)?;
    let checkpoints = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT c.id, c.ref_name, c.commit_sha, c.label, c.created_at
                 FROM checkpoints c
                 LEFT JOIN threads t ON t.id = c.thread_id
                 WHERE t.project_id = ?1 OR c.thread_id = ?1
                 ORDER BY c.created_at DESC LIMIT 50",
            )?;
            let rows = stmt
                .query_map([&id], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "ref": r.get::<_, String>(1)?,
                        "sha": r.get::<_, String>(2)?,
                        "message": r.get::<_, String>(3)?,
                        "createdAt": ts_to_iso(r.get::<_, i64>(4)?)
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "checkpoints": checkpoints })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateCheckpointReq {
    worktree: Option<String>,
    thread_id: Option<String>,
    message: Option<String>,
}

async fn create_project_checkpoint(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CreateCheckpointReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    let tid = req.thread_id.unwrap_or_else(|| id.clone());
    let turn: i64 = state
        .db
        .with(|c| {
            let max_turn: i64 = c
                .query_row(
                    "SELECT COALESCE(MAX(turn), 0) FROM checkpoints WHERE thread_id = ?1",
                    [&tid],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            Ok(max_turn + 1)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let msg = req.message.unwrap_or_else(|| format!("Checkpoint #{turn}"));
    let (ref_name, sha) = create_checkpoint_ref(&wt_dir, &tid, turn, &msg)?;
    let ckpt_id = format!("ckpt_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO checkpoints (id, thread_id, turn, ref_name, commit_sha, label, summary, files_json, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', '[]', ?7)",
                rusqlite::params![ckpt_id, tid, turn, ref_name, sha, msg, now],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let ckpt = json!({
        "id": ckpt_id,
        "ref": ref_name,
        "sha": sha,
        "message": msg,
        "createdAt": ts_to_iso(now)
    });
    Ok((StatusCode::CREATED, Json(json!({ "checkpoint": ckpt }))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RewindReq {
    worktree: Option<String>,
    checkpoint_id: String,
}

async fn project_rewind(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<RewindReq>,
) -> ApiResult {
    let root = require_project_root(&state, &id)?;
    let wt_dir = resolve_worktree_path(&root, req.worktree.as_deref())?;
    let ref_name: Option<String> = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT ref_name FROM checkpoints WHERE id = ?1 OR ref_name = ?1",
                [&req.checkpoint_id],
                |r| r.get(0),
            )
            .ok())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let Some(ref_name) = ref_name else {
        return Err(ApiError::not_found(
            "checkpoint_not_found",
            "Checkpoint not found.",
        ));
    };
    rewind_to_ref(&wt_dir, &ref_name)?;
    Ok(Json(json!({ "ok": true, "restoredRef": ref_name })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunSetupReq {
    worktree: Option<String>,
}

async fn run_project_setup_scripts(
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

// =========================================================================
// 3. Threads, Messages, Steering & Auto-Compacting
// =========================================================================

fn thread_row_to_json(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let raw_pid: String = r.get(1)?;
    let pid_json = if raw_pid.trim().is_empty() || raw_pid == "default" {
        Value::Null
    } else {
        Value::String(raw_pid)
    };
    let plan_raw: String = r.get(12)?;
    let plan: Vec<String> = serde_json::from_str(&plan_raw).unwrap_or_default();
    let model: String = r.get(5)?;
    let stored_cw: i64 = r.get(13)?;
    let budget = if stored_cw == 200_000 {
        model_context_window(&model)
    } else {
        stored_cw
    };
    Ok(json!({
        "id": r.get::<_, String>(0)?,
        "projectId": pid_json,
        "worktree": r.get::<_, String>(2)?,
        "title": r.get::<_, String>(3)?,
        "gear": r.get::<_, String>(4)?,
        "model": model,
        "effort": r.get::<_, String>(6)?,
        "shieldMode": r.get::<_, String>(7)?,
        "pinned": r.get::<_, i64>(8)? != 0,
        "archived": r.get::<_, i64>(9)? != 0,
        "status": r.get::<_, String>(10)?,
        "tokenCount": r.get::<_, i64>(11)?,
        "tokenBudget": budget,
        "planChecklist": plan,
        "createdAt": ts_to_iso(r.get::<_, i64>(14)?),
        "updatedAt": ts_to_iso(r.get::<_, i64>(15)?)
    }))
}

fn load_thread_json(db: &Db, thread_id: &str) -> Result<Option<Value>, ApiError> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT id, project_id, worktree_path, title, mode, model, effort, shield_mode, pinned, archived, status, tokens_used, plan_checklist_json, context_window, created_at, updated_at
             FROM threads WHERE id = ?1",
            [thread_id],
            thread_row_to_json,
        )
        .ok())
    })
    .map_err(|e| ApiError::internal(e.to_string()))
}

async fn list_threads(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str).filter(|s| !s.is_empty());
    let archived_filter = q.get("archived").map(String::as_str);

    let threads = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, project_id, worktree_path, title, mode, model, effort, shield_mode, pinned, archived, status, tokens_used, plan_checklist_json, context_window, created_at, updated_at
                 FROM threads ORDER BY pinned DESC, updated_at DESC",
            )?;
            let mut rows = stmt
                .query_map([], thread_row_to_json)?
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(pid) = pid {
                if pid == "default" {
                    rows.retain(|t| t["projectId"].is_null() || t["projectId"].as_str() == Some("default"));
                } else {
                    rows.retain(|t| t["projectId"].as_str() == Some(pid));
                }
            }
            if let Some(arch) = archived_filter {
                let want = arch == "true" || arch == "1";
                rows.retain(|t| t["archived"].as_bool() == Some(want));
            }
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "threads": threads })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateThreadReq {
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    worktree: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    gear: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    shield_mode: Option<String>,
}

async fn create_thread(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateThreadReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let root = state.project_root(Some(&pid));
    let clean_pid = if pid == "default" { None } else { Some(pid.as_str()) };
    let resolved = state.settings.resolve(clean_pid, root.as_deref());

    let model = req
        .model
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            resolved.effective["model"]
                .as_str()
                .unwrap_or("claude-sonnet-4-6")
                .to_string()
        });
    let effort = req
        .effort
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            resolved.effective["effort"]
                .as_str()
                .unwrap_or("medium")
                .to_string()
        });
    let shield = req
        .shield_mode
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            resolved.effective["shieldMode"]
                .as_str()
                .unwrap_or("Balanced")
                .to_string()
        });
    let gear = match req.gear.as_deref().map(str::trim).unwrap_or("Quick") {
        "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive" => {
            req.gear.as_deref().map(str::trim).unwrap_or("Quick")
        }
        _ => "Quick",
    };

    let id = format!("thr_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let title = req
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("New Chat");
    let wt = req
        .worktree
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main");
    let ctx_win = model_context_window(&model);
    let provider = infer_provider_for_model(&model, None);

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, tokens_used, context_window, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, 'idle', 'Active', ?11, 0, ?10, ?9, ?9)",
                rusqlite::params![id, pid, title, gear, model, effort, shield, wt, now, ctx_win, provider],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let thread = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::internal("Created thread could not be loaded."))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok((StatusCode::CREATED, Json(json!({ "thread": thread }))))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PatchThreadReq {
    title: Option<String>,
    gear: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    shield_mode: Option<String>,
    pinned: Option<bool>,
    archived: Option<bool>,
    worktree: Option<String>,
    plan_checklist: Option<Vec<String>>,
}

async fn patch_thread(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchThreadReq>,
) -> ApiResult {
    let now = now_ms();
    state
        .db
        .with(|c| {
            if let Some(ref v) = req.title {
                c.execute(
                    "UPDATE threads SET title = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v.trim(), now, id],
                )?;
            }
            if let Some(ref v) = req.gear {
                c.execute(
                    "UPDATE threads SET mode = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(ref v) = req.model {
                let ctx_win = model_context_window(v);
                c.execute(
                    "UPDATE threads SET model = ?1, context_window = ?2, updated_at = ?3 WHERE id = ?4",
                    rusqlite::params![v, ctx_win, now, id],
                )?;
            }
            if let Some(ref v) = req.effort {
                c.execute(
                    "UPDATE threads SET effort = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(ref v) = req.shield_mode {
                c.execute(
                    "UPDATE threads SET shield_mode = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(v) = req.pinned {
                c.execute(
                    "UPDATE threads SET pinned = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![if v { 1 } else { 0 }, now, id],
                )?;
            }
            if let Some(v) = req.archived {
                c.execute(
                    "UPDATE threads SET archived = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![if v { 1 } else { 0 }, now, id],
                )?;
            }
            if let Some(ref v) = req.worktree {
                c.execute(
                    "UPDATE threads SET worktree_path = ?1, branch = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![v, now, id],
                )?;
            }
            if let Some(ref plan) = req.plan_checklist {
                let pj = serde_json::to_string(plan).unwrap_or_else(|_| "[]".into());
                c.execute(
                    "UPDATE threads SET plan_checklist_json = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![pj, now, id],
                )?;
            }
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok(Json(json!({ "thread": thread })))
}

async fn delete_thread(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    state
        .db
        .with(|c| {
            c.execute("DELETE FROM messages WHERE thread_id = ?1", [&id])?;
            c.execute("DELETE FROM steering_queue WHERE thread_id = ?1", [&id])?;
            c.execute("DELETE FROM threads WHERE id = ?1", [&id])?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn get_thread_messages(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let messages = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, thread_id, role, kind, content, metadata_json, created_at
                 FROM messages WHERE thread_id = ?1 ORDER BY created_at ASC",
            )?;
            let rows = stmt
                .query_map([&id], |r| {
                    let meta_str: String = r.get(5)?;
                    let meta: Value = serde_json::from_str(&meta_str).unwrap_or_else(|_| json!({}));
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "threadId": r.get::<_, String>(1)?,
                        "role": r.get::<_, String>(2)?,
                        "kind": r.get::<_, String>(3)?,
                        "content": r.get::<_, String>(4)?,
                        "meta": meta,
                        "createdAt": ts_to_iso(r.get::<_, i64>(6)?)
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    let queued = list_queued_steers(&state.db, &id);
    Ok(Json(json!({ "messages": messages, "queuedSteers": queued })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostMessageReq {
    content: String,
    #[serde(default)]
    mentions: Vec<String>,
    #[serde(default)]
    simulate_tokens: i64,
    #[serde(default)]
    stream: bool,
    gear: Option<String>,
    model: Option<String>,
    provider: Option<String>,
}

async fn post_thread_message(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PostMessageReq>,
) -> ApiResult<Response> {
    if req.stream {
        let (status, body) = start_streaming_thread_run(
            state,
            id,
            PostRunReq {
                content: req.content,
                mentions: req.mentions,
                gear: req.gear,
                model: req.model,
                provider: req.provider,
                simulate_tokens: req.simulate_tokens,
            },
        )
        .await?;
        return Ok((status, body).into_response());
    }
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    let content = req.content.trim();
    if content.is_empty() {
        return Err(ApiError::bad_request(
            "empty_message",
            "Message content cannot be empty.",
        ));
    }

    let pid = thread["projectId"].as_str().unwrap_or("default");
    let wt = thread["worktree"].as_str().unwrap_or("main");
    let gear = req
        .gear
        .as_deref()
        .filter(|g| matches!(*g, "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive"))
        .unwrap_or_else(|| thread["gear"].as_str().unwrap_or("Quick"));
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["model"].as_str().unwrap_or("claude-sonnet-4-6"));
    let effort = thread["effort"].as_str().unwrap_or("medium");
    let shield = thread["shieldMode"].as_str().unwrap_or("Balanced");
    let cur_tokens = thread["tokenCount"].as_i64().unwrap_or(0);
    let token_budget = thread["tokenBudget"].as_i64().unwrap_or(200_000);

    let root = state.project_root(Some(pid));
    let clean_pid = if pid == "default" { None } else { Some(pid) };
    let resolved = state.settings.resolve(clean_pid, root.as_deref());
    let masker = state.vault.masker();
    let masked_user_content = masker.mask(content);

    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let user_meta = json!({ "mentions": req.mentions });

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                 VALUES (?1, ?2, 'user', 'user', ?3, 'chat', ?4, ?5, ?6)",
                rusqlite::params![
                    user_msg_id,
                    id,
                    masked_user_content,
                    user_meta.to_string(),
                    (masked_user_content.len() / 4) as i64,
                    now
                ],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let user_message = json!({
        "id": user_msg_id,
        "threadId": id,
        "role": "user",
        "kind": "chat",
        "content": masked_user_content,
        "meta": user_meta,
        "createdAt": ts_to_iso(now)
    });

    // Dispatch slash command or !shell directly if sent through chat
    let (assistant_text, assistant_kind, assistant_meta, delta_tokens) =
        if content.starts_with('/') || content.starts_with('!') || content == "?" {
            let cmd_ctx = CommandContext {
                db: &state.db,
                settings: &state.settings,
                vault: &state.vault,
                limiter: &state.limiter,
                voice: &state.voice,
                project_id: Some(pid),
                project_root: root.as_deref(),
                thread_id: Some(&id),
                worktree: Some(wt),
            };
            match execute_command(&cmd_ctx, content).await {
                Ok(res) => {
                    let kind = if content.starts_with('!') {
                        "shell"
                    } else {
                        "chat"
                    };
                    (
                        masker.mask(&res.message),
                        kind,
                        json!({ "command": res.command, "uiAction": res.ui_action, "data": res.data }),
                        (res.message.len() / 4).max(16) as i64,
                    )
                }
                Err(err) => (err, "chat", json!({ "error": true }), 16),
            }
        } else {
            let cwd = root
                .as_deref()
                .and_then(|r| resolve_worktree_path(r, Some(wt)).ok())
                .or_else(|| root.clone())
                .unwrap_or_else(|| general_workspace_dir(&state.db.data_dir));
            let mut env_vars: Vec<(String, String)> = state
                .settings
                .env_with_provenance(root.as_deref())
                .into_iter()
                .map(|(k, v, _)| (k, v))
                .collect();
            env_vars.extend(state.vault.runtime_env_map(Some(pid)));
            let provider = infer_provider_for_model(model, req.provider.as_deref());
            let resp = run_prompt(&AdapterRunRequest {
                provider: provider.clone(),
                model: model.to_string(),
                effort: effort.to_string(),
                gear: gear.to_string(),
                shield_mode: shield.to_string(),
                prompt: content.to_string(),
                cwd,
                strict_mcp: resolved.effective["cliInheritance"]["strictMcpConfig"]
                    .as_bool()
                    .unwrap_or(true),
                inherit_cli: resolved.effective["cliInheritance"][&provider]
                    .as_bool()
                    .unwrap_or(false),
                env_vars,
            })
            .await;
            (
                masker.mask(&resp.text),
                "chat",
                json!({ "provider": resp.provider, "model": resp.model }),
                resp.tokens_estimate,
            )
        };

    let asst_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let asst_now = now_ms();
    let new_total_tokens = cur_tokens + delta_tokens + req.simulate_tokens.max(0);

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                 VALUES (?1, ?2, 'assistant', 'assistant', ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    asst_msg_id,
                    id,
                    assistant_text,
                    assistant_kind,
                    assistant_meta.to_string(),
                    delta_tokens,
                    asst_now
                ],
            )?;
            c.execute(
                "UPDATE threads SET tokens_used = ?1, last_prompt_at = ?2, updated_at = ?2 WHERE id = ?3",
                rusqlite::params![new_total_tokens, asst_now, id],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let assistant_message = json!({
        "id": asst_msg_id,
        "threadId": id,
        "role": "assistant",
        "kind": assistant_kind,
        "content": assistant_text,
        "meta": assistant_meta,
        "createdAt": ts_to_iso(asst_now)
    });

    // Check Auto-Compacting threshold
    let (ac_enabled, ceiling, _, _) =
        effective_autocompact_ceiling(&resolved.effective, token_budget);
    let mut auto_compacted = false;
    let mut compaction_val = Value::Null;
    if ac_enabled && new_total_tokens >= ceiling {
        if let Ok(cmp) = run_compaction(
            &state.db,
            &id,
            Some(pid),
            root.as_deref(),
            Some(wt),
            None,
            "auto",
            &masker,
        ) {
            auto_compacted = true;
            compaction_val = serde_json::to_value(&cmp).unwrap_or(Value::Null);
            state.broadcast(json!({
                "type": "compaction.done",
                "threadId": id,
                "compaction": compaction_val
            }));
        }
    }

    let updated_thread = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));

    Ok(Json(json!({
        "userMessage": user_message,
        "assistantMessage": assistant_message,
        "autoCompacted": auto_compacted,
        "compaction": compaction_val,
        "thread": updated_thread
    }))
    .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostRunReq {
    content: String,
    #[serde(default)]
    mentions: Vec<String>,
    gear: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    #[serde(default)]
    simulate_tokens: i64,
}

async fn start_streaming_thread_run(
    state: Arc<AppState>,
    id: String,
    req: PostRunReq,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    let content = req.content.trim();
    if content.is_empty() {
        return Err(ApiError::bad_request(
            "empty_message",
            "Prompt content cannot be empty.",
        ));
    }

    let pid = thread["projectId"].as_str().unwrap_or("default").to_string();
    let wt = thread["worktree"].as_str().unwrap_or("main").to_string();
    let gear = req
        .gear
        .as_deref()
        .filter(|g| matches!(*g, "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive"))
        .unwrap_or_else(|| thread["gear"].as_str().unwrap_or("Quick"))
        .to_string();
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["model"].as_str().unwrap_or("claude-sonnet-4-6"))
        .to_string();
    let provider = infer_provider_for_model(&model, req.provider.as_deref());
    let effort = thread["effort"].as_str().unwrap_or("medium").to_string();
    let shield = thread["shieldMode"]
        .as_str()
        .unwrap_or("Balanced")
        .to_string();
    let token_budget = thread["tokenBudget"].as_i64().unwrap_or(200_000);
    let session_id: Option<String> = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT cli_session_id FROM threads WHERE id = ?1",
                [&id],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .filter(|s| !s.trim().is_empty()))
        })
        .unwrap_or(None);

    let root = state.project_root(Some(&pid));
    let masker = state.vault.masker();
    let masked_user_content = masker.mask(content);
    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let user_meta = json!({ "mentions": req.mentions });

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                 VALUES (?1, ?2, 'user', 'user', ?3, 'chat', ?4, ?5, ?6)",
                rusqlite::params![
                    user_msg_id,
                    id,
                    masked_user_content,
                    user_meta.to_string(),
                    (masked_user_content.len() / 4) as i64,
                    now
                ],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let user_message = json!({
        "id": user_msg_id,
        "threadId": id,
        "role": "user",
        "kind": "chat",
        "content": masked_user_content,
        "meta": user_meta,
        "createdAt": ts_to_iso(now)
    });

    let run = spawn_thread_run(ThreadRunParams {
        db: state.db.clone(),
        settings: state.settings.clone(),
        vault: state.vault.clone(),
        registry: state.run_registry.clone(),
        events_tx: state.events_tx.clone(),
        project_id: pid,
        project_root: root,
        thread_id: id,
        worktree: wt,
        gear,
        provider,
        model,
        effort,
        shield_mode: shield,
        prompt: content.to_string(),
        session_id,
        token_budget,
        simulate_tokens: req.simulate_tokens,
    })?;

    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "run": run, "userMessage": user_message })),
    ))
}

async fn post_thread_run(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PostRunReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    start_streaming_thread_run(state, id, req).await
}

async fn get_thread_runs(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let runs = list_thread_runs(&state.db, &id).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "runs": runs })))
}

async fn post_thread_run_cancel(
    State(state): State<Arc<AppState>>,
    UrlPath((id, run_id)): UrlPath<(String, String)>,
) -> ApiResult {
    let run = cancel_thread_run(&state.db, &state.run_registry, &state.events_tx, &id, &run_id)?;
    Ok(Json(json!({ "ok": true, "run": run })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SteerReq {
    content: String,
}

async fn post_thread_steer(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<SteerReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if load_thread_json(&state.db, &id)?.is_none() {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    }
    let queued = queue_steer_message(&state.db, &id, &req.content)
        .map_err(|e| ApiError::bad_request("invalid_steer", e))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok((StatusCode::ACCEPTED, Json(json!({ "queued": queued }))))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct CompactReq {
    focus: Option<String>,
    reason: Option<String>,
}

async fn post_thread_compact(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CompactReq>,
) -> ApiResult {
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    let pid = thread["projectId"].as_str();
    let wt = thread["worktree"].as_str();
    let root = state.project_root(pid);
    let masker = state.vault.masker();

    let cmp = run_compaction(
        &state.db,
        &id,
        pid,
        root.as_deref(),
        wt,
        req.focus.as_deref(),
        req.reason.as_deref().unwrap_or("manual"),
        &masker,
    )
    .map_err(ApiError::internal)?;

    let updated = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;
    let cmp_val = serde_json::to_value(&cmp).unwrap_or_default();
    state.broadcast(json!({
        "type": "compaction.done",
        "threadId": id,
        "compaction": cmp_val
    }));
    Ok(Json(json!({ "compaction": cmp_val, "thread": updated })))
}

async fn get_thread_context(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    let pid = thread["projectId"].as_str();
    let wt = thread["worktree"].as_str().unwrap_or("main");
    let root = state.project_root(pid);
    let resolved = state.settings.resolve(pid, root.as_deref());
    let token_count = thread["tokenCount"].as_i64().unwrap_or(0);
    let model_name = thread["model"].as_str().unwrap_or("claude-sonnet-4-6");
    let token_budget = model_context_window(model_name);
    let (ac_enabled, ceiling, pct, win_tokens) =
        effective_autocompact_ceiling(&resolved.effective, token_budget);

    let rules = list_rules(&state.db.data_dir, root.as_deref());
    let rules_tokens: i64 = rules.iter().map(|r| (r.content.len() / 4) as i64).sum();
    let memory_pid = pid.filter(|p| !p.trim().is_empty()).unwrap_or("default");
    let memory = get_project_memory(&state.db, memory_pid)
        .ok()
        .unwrap_or_default();
    let memory_tokens = (memory.len() / 4) as i64;
    let tools_tokens = 1200i64;
    let files_tokens = (token_count / 5).min(12_000);
    let chat_tokens = (token_count - rules_tokens - memory_tokens - files_tokens - tools_tokens).max(0);

    let env_vars: Vec<Value> = state
        .settings
        .env_with_provenance(root.as_deref())
        .into_iter()
        .map(|(k, v, layer)| json!({ "key": k, "value": v, "layer": layer }))
        .collect();

    Ok(Json(json!({
        "threadId": id,
        "model": model_name,
        "tokenCount": token_count,
        "tokenBudget": token_budget,
        "autoCompact": {
            "enabled": ac_enabled,
            "windowPercent": pct,
            "windowTokens": win_tokens,
            "effectiveCeilingTokens": ceiling
        },
        "breakdown": {
            "rulesTokens": rules_tokens,
            "memoryTokens": memory_tokens,
            "filesTokens": files_tokens,
            "toolsTokens": tools_tokens,
            "chatTokens": chat_tokens
        },
        "loadedRules": rules.into_iter().map(|r| r.source).collect::<Vec<_>>(),
        "envVars": env_vars,
        "shieldMode": thread["shieldMode"],
        "activeWorktree": wt
    })))
}

// =========================================================================
// 4. VectoHive & Work Triage
// =========================================================================

async fn get_hive_posts(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = normalize_project_id(q.get("project_id").map(String::as_str));
    let since: i64 = q.get("since").and_then(|s| s.parse().ok()).unwrap_or(0);
    let posts = list_hive_posts(&state.db, &pid, since)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "posts": posts })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateHivePostReq {
    #[serde(default)]
    project_id: Option<String>,
    author: String,
    body: String,
    #[serde(default)]
    thread_id: Option<String>,
}

async fn post_hive_post(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateHivePostReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let tid = req.thread_id.as_deref().map(str::trim).unwrap_or("");
    let masked = state.vault.masker().mask(&req.body);
    let post = create_hive_post(&state.db, &pid, tid, &req.author, &masked)?;
    let val = serde_json::to_value(&post).unwrap_or_default();
    state.broadcast(json!({ "type": "hive.post", "post": val }));
    Ok((StatusCode::CREATED, Json(json!({ "post": val }))))
}

async fn get_hive_leases(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = normalize_project_id(q.get("project_id").map(String::as_str));
    let leases = list_leases(&state.db, &pid).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "leases": leases })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcquireLeaseReq {
    #[serde(default)]
    project_id: Option<String>,
    owner: String,
    path_prefix: String,
    #[serde(default)]
    worktree: Option<String>,
}

async fn post_hive_lease(
    State(state): State<Arc<AppState>>,
    Json(req): Json<AcquireLeaseReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let wt = req.worktree.as_deref().map(str::trim).unwrap_or("");
    let lease = acquire_lease(
        &state.db,
        &pid,
        &req.owner,
        &req.path_prefix,
        wt,
    )?;
    Ok((StatusCode::CREATED, Json(json!({ "lease": lease }))))
}

async fn delete_hive_lease(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let _ = release_lease(&state.db, &id).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostHiveRunReq {
    #[serde(default)]
    project_id: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
    goal: String,
    workers: Vec<HiveWorkerSpec>,
}

async fn post_hive_run(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PostHiveRunReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let tid = req.thread_id.as_deref().map(str::trim).unwrap_or("").to_string();
    let root = state.project_root(Some(&pid));
    let run = start_hive_run(HiveRunParams {
        db: state.db.clone(),
        settings: state.settings.clone(),
        vault: state.vault.clone(),
        limiter: state.limiter.clone(),
        registry: state.run_registry.clone(),
        events_tx: state.events_tx.clone(),
        project_id: pid,
        project_root: root,
        thread_id: tid,
        goal: req.goal,
        workers: req.workers,
    })?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "run": run }))))
}

async fn get_work_triage(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let items = list_triage_items(&state.db, pid).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TriageActionReq {
    action: String,
    #[serde(default)]
    note: String,
}

async fn post_triage_action(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<TriageActionReq>,
) -> ApiResult {
    let item = apply_triage_action(&state.db, &id, &req.action, &req.note)?;
    state.broadcast(json!({ "type": "triage.updated", "projectId": item.project_id }));
    Ok(Json(json!({ "item": item })))
}

// =========================================================================
// 5. Slash Commands & Mentions
// =========================================================================

async fn get_commands(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let cmds = list_commands(&state.db.data_dir, root.as_deref());
    Json(json!({ "commands": cmds }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExecuteCommandReq {
    input: String,
    project_id: Option<String>,
    thread_id: Option<String>,
    worktree: Option<String>,
}

async fn post_execute_command(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExecuteCommandReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    let ctx = CommandContext {
        db: &state.db,
        settings: &state.settings,
        vault: &state.vault,
        limiter: &state.limiter,
        voice: &state.voice,
        project_id: req.project_id.as_deref(),
        project_root: root.as_deref(),
        thread_id: req.thread_id.as_deref(),
        worktree: req.worktree.as_deref(),
    };
    let result = execute_command(&ctx, &req.input)
        .await
        .map_err(|e| ApiError::bad_request("command_error", e))?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

async fn get_mentions(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let pid = q.get("project_id").map(String::as_str);
    let wt = q.get("worktree").map(String::as_str);
    let query = q.get("q").map(String::as_str).unwrap_or("");
    let root = state.project_root(pid);
    let mentions = resolve_mentions(&state.db, &state.settings, pid, root.as_deref(), wt, query);
    Json(json!({ "mentions": mentions }))
}

// =========================================================================
// 6. Settings (5-Tier Precedence)
// =========================================================================

async fn get_settings(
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
struct PutSettingsReq {
    project_id: Option<String>,
    values: Value,
}

async fn put_settings_scope(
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
    if let Some(ka) = resolved.effective["keepAwake"].as_bool() {
        let _ = state.keep_awake.set_enabled(ka);
    }
    Ok(Json(serde_json::to_value(resolved).unwrap_or_default()))
}

async fn get_settings_schema() -> Json<Value> {
    Json(parity_schema_json())
}

// =========================================================================
// 7. Vault & Secret Masking
// =========================================================================

async fn get_vault_secrets(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let secrets = state.vault.list_secrets(pid)?;
    Ok(Json(json!({ "secrets": secrets })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateSecretReq {
    name: String,
    value: String,
    scope: Option<String>,
    project_id: Option<String>,
}

async fn post_vault_secret(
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

async fn delete_vault_secret(
    State(state): State<Arc<AppState>>,
    UrlPath(name): UrlPath<String>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let scope = q.get("scope").map(String::as_str);
    let _ = state.vault.delete_secret_scoped(&name, scope, pid)?;
    let _ = passwords::sync_masker(&state.vault, &state.db.data_dir);
    Ok(Json(json!({ "ok": true, "name": name })))
}

#[derive(Deserialize)]
struct MaskPreviewReq {
    text: String,
}

async fn post_vault_mask_preview(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MaskPreviewReq>,
) -> Json<Value> {
    let masked = state.vault.masker().mask(&req.text);
    Json(json!({ "masked": masked }))
}

// =========================================================================
// 8. Quota & Providers
// =========================================================================

async fn get_quota(State(state): State<Arc<AppState>>) -> Json<Value> {
    let snapshot = fetch_quota_snapshot(&state.db).await;
    Json(serde_json::to_value(snapshot).unwrap_or_default())
}

async fn get_providers() -> Json<Value> {
    Json(serde_json::to_value(list_providers()).unwrap_or_default())
}

async fn post_detect_local_providers() -> Json<Value> {
    let endpoints = detect_local_endpoints().await;
    Json(json!({ "endpoints": endpoints }))
}

// =========================================================================
// 9. Extensions, Hooks, Schedules & Artifacts
// =========================================================================

async fn get_ext_mcp(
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
struct PutMcpReq {
    scope: String,
    project_id: Option<String>,
    mcp_servers: Value,
}

async fn put_ext_mcp(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PutMcpReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    save_mcp_config(&state.db.data_dir, &req.scope, root.as_deref(), req.mcp_servers)
        .map_err(|e| ApiError::bad_request("mcp_error", e))?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_ext_skills(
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
struct CreateSkillReq {
    #[serde(default = "default_global_scope")]
    scope: String,
    project_id: Option<String>,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    instructions: String,
}

fn default_global_scope() -> String {
    "global".to_string()
}

async fn post_ext_skill(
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

async fn delete_ext_skill(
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

async fn get_ext_rules(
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
struct PutRuleReq {
    project_id: Option<String>,
    source: String,
    content: String,
}

async fn put_ext_rules(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PutRuleReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    save_rule(&state.db.data_dir, root.as_deref(), &req.source, &req.content)
        .map_err(|e| ApiError::bad_request("rule_error", e))?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_ext_memory(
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
struct PutMemoryReq {
    #[serde(default)]
    project_id: Option<String>,
    content: String,
}

async fn put_ext_memory(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PutMemoryReq>,
) -> ApiResult {
    let pid = normalize_project_id(req.project_id.as_deref());
    set_project_memory(&state.db, &pid, &req.content)
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

async fn get_hooks(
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
struct PutHooksReq {
    scope: String,
    project_id: Option<String>,
    disable_all_hooks: Option<bool>,
    hooks: Option<Value>,
}

async fn put_hooks(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PutHooksReq>,
) -> ApiResult {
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
struct TestHookReq {
    project_id: Option<String>,
    worktree: Option<String>,
    event: String,
    command: String,
}

async fn post_hooks_test(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TestHookReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    let cwd = root
        .as_deref()
        .and_then(|r| resolve_worktree_path(r, req.worktree.as_deref()).ok())
        .or_else(|| root.clone())
        .unwrap_or_else(|| general_workspace_dir(&state.db.data_dir));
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
struct ReviewHookReq {
    project_id: Option<String>,
    worktree: Option<String>,
    event: String,
    tool_name: String,
    #[serde(default)]
    tool_input: Value,
}

async fn post_hooks_review(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ReviewHookReq>,
) -> ApiResult {
    let root = state.project_root(req.project_id.as_deref());
    let resolved = state.settings.resolve(req.project_id.as_deref(), root.as_deref());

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
        if rule.contains(".env") && input_str.contains(".env") && !input_str.contains(".env.example")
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
        let cwd = root
            .as_deref()
            .and_then(|r| resolve_worktree_path(r, req.worktree.as_deref()).ok())
            .or_else(|| root.clone())
            .unwrap_or_else(|| general_workspace_dir(&state.db.data_dir));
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

async fn get_schedules(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let schedules =
        list_schedules(&state.db, pid).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "schedules": schedules })))
}

async fn post_schedule(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateScheduleInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let schedule = create_schedule(&state.db, req)?;
    Ok((StatusCode::CREATED, Json(json!({ "schedule": schedule }))))
}

async fn patch_schedule(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchScheduleInput>,
) -> ApiResult {
    let schedule = update_schedule(&state.db, &id, req)?;
    Ok(Json(json!({ "schedule": schedule })))
}

async fn delete_schedule_handler(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let _ = delete_schedule(&state.db, &id).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn get_artifacts(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str).filter(|s| !s.is_empty());
    let artifacts = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, project_id, thread_id, title, kind, path, content, preview_url, status, version, created_at
                 FROM artifacts ORDER BY created_at DESC",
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
                        "createdAt": ts_to_iso(r.get::<_, i64>(10)?)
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
struct CreateArtifactReq {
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

fn default_md() -> String {
    "markdown".into()
}

async fn post_artifact(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateArtifactReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let pid = normalize_project_id(req.project_id.as_deref());
    let tid = req.thread_id.as_deref().map(str::trim).unwrap_or("").to_string();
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

async fn get_review_comments(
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

async fn post_review_comment(
    State(state): State<Arc<AppState>>,
    Json(req): Json<CreateReviewCommentInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let masker = state.vault.masker();
    let comment = create_review_comment(&state.db, req, &masker)?;
    Ok((StatusCode::CREATED, Json(json!({ "comment": comment }))))
}

async fn patch_review_comment_handler(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PatchReviewCommentInput>,
) -> ApiResult {
    let masker = state.vault.masker();
    let comment = patch_review_comment(&state.db, &id, req, &masker)?;
    Ok(Json(json!({ "comment": comment })))
}

async fn delete_review_comment_handler(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let _ = delete_review_comment(&state.db, &id)?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendBatchReq {
    thread_id: String,
    comment_ids: Vec<String>,
    intro: Option<String>,
}

async fn post_review_comments_send_batch(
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
struct ArtifactDecisionReq {
    decision: String,
    #[serde(default)]
    note: String,
    thread_id: Option<String>,
}

async fn post_artifact_decision(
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
        req.thread_id.as_deref(),
        &masker,
    )?;
    state.broadcast(json!({
        "type": "artifact.updated",
        "artifactId": id,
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

async fn get_artifact_raw(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> Result<Response, ApiError> {
    let found: Option<(String, String)> = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT kind, content FROM artifacts WHERE id = ?1",
                [&id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

    let Some((kind, content)) = found else {
        return Err(ApiError::not_found("artifact_not_found", "Artifact not found."));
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
        header::HeaderValue::from_static(RAW_ARTIFACT_CSP),
    );
    Ok(resp)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ValidatePreviewUrlReq {
    project_id: Option<String>,
    url: String,
}

async fn post_preview_validate_url(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ValidatePreviewUrlReq>,
) -> Json<Value> {
    let root = state.project_root(req.project_id.as_deref());
    let resolved = state.settings.resolve(req.project_id.as_deref(), root.as_deref());
    let validation = validate_preview_url(&req.url, &resolved.effective);
    Json(serde_json::to_value(validation).unwrap_or_default())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MediaInspectReq {
    project_id: String,
    worktree: Option<String>,
    path: String,
}

async fn post_media_inspect(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MediaInspectReq>,
) -> ApiResult {
    let root = require_project_root(&state, &req.project_id)?;
    let wt_name = req.worktree.as_deref().unwrap_or("main");
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let info = inspect_local_media(&wt_dir, &req.project_id, wt_name, &req.path)?;
    Ok(Json(serde_json::to_value(info).unwrap_or_default()))
}

async fn get_media_stream(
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
    let rel = rel_raw.trim().trim_start_matches('/').replace('\\', "/");

    if rel.is_empty() || !is_safe_relative_path(&rel) {
        return Err(ApiError::forbidden(
            "forbidden_path",
            "Path traversal outside the project folder is blocked.",
        ));
    }
    if is_forbidden_secret_path(&rel) {
        return Err(ApiError::forbidden(
            "forbidden_path",
            format!("Streaming secret file '{rel}' is blocked by Safety Shield."),
        ));
    }

    let root = require_project_root(&state, pid)?;
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let full = wt_dir.join(&rel);
    if !full.exists() || !full.is_file() {
        return Err(ApiError::not_found("file_not_found", "Requested file was not found."));
    }

    let (mime, _kind) = detect_media_mime_and_kind(&rel);
    let range_hdr = req_headers
        .get(header::RANGE)
        .and_then(|v| v.to_str().ok());

    // Text files pass through SecretMasker
    if is_text_mime(mime) {
        let raw_bytes = std::fs::read(&full).map_err(|e| ApiError::internal(e.to_string()))?;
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
    let total = std::fs::metadata(&full)
        .map_err(|e| ApiError::internal(e.to_string()))?
        .len();
    build_stream_response(mime, total, range_hdr, |start, len| {
        let mut f = std::fs::File::open(&full).map_err(|e| ApiError::internal(e.to_string()))?;
        f.seek(SeekFrom::Start(start))
            .map_err(|e| ApiError::internal(e.to_string()))?;
        let mut buf = vec![0u8; len as usize];
        f.read_exact(&mut buf)
            .map_err(|e| ApiError::internal(e.to_string()))?;
        Ok(buf)
    })
}

fn build_stream_response<F>(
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
        if let Ok(cr) =
            header::HeaderValue::from_str(&format!("bytes {start}-{end}/{total_len}"))
        {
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

async fn post_browser_session(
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
    let session = launch_browser_session(
        &state.db,
        req,
        &resolved.effective,
        is_test_adapter_mode(),
    )?;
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

async fn get_browser_sessions(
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
struct MediaExtractReq {
    project_id: String,
    worktree: Option<String>,
    path: String,
    #[serde(default = "default_max_frames")]
    max_frames: usize,
}

fn default_max_frames() -> usize {
    4
}

async fn post_media_extract(
    State(state): State<Arc<AppState>>,
    Json(req): Json<MediaExtractReq>,
) -> ApiResult {
    let root = require_project_root(&state, &req.project_id)?;
    let wt_name = req.worktree.as_deref().unwrap_or("main");
    let wt_dir = resolve_worktree_path(&root, Some(wt_name))?;
    let masker = state.vault.masker();
    let result = extract_local_media(
        &wt_dir,
        &state.db.data_dir,
        &req.path,
        req.max_frames,
        &masker,
    )?;
    Ok(Json(serde_json::to_value(result).unwrap_or_default()))
}

// =========================================================================
// 12. Phase 3 Live Voice Command Center
// =========================================================================

async fn get_voice_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let status = state.voice.status_async(&state.db, &state.vault).await;
    Json(serde_json::to_value(status).unwrap_or_default())
}

#[derive(Deserialize)]
struct VoiceVoicesQuery {
    provider: Option<String>,
}

async fn get_voice_voices(
    State(state): State<Arc<AppState>>,
    Query(q): Query<VoiceVoicesQuery>,
) -> ApiResult {
    let catalog = state
        .voice
        .list_voices(&state.db, &state.vault, q.provider.as_deref())
        .await;
    Ok(Json(serde_json::to_value(catalog).unwrap_or_default()))
}

async fn put_voice_config(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PatchVoiceConfig>,
) -> ApiResult {
    let status = state
        .voice
        .update_config_async(&state.db, &state.vault, req)
        .await?;
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

async fn get_voice_snapshot(State(state): State<Arc<AppState>>) -> Json<Value> {
    let snap = state.voice.build_snapshot(&state.db, &state.vault).await;
    Json(serde_json::to_value(snap).unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VoiceStartReq {
    project_id: Option<String>,
    thread_id: Option<String>,
    provider: Option<String>,
}

async fn post_voice_session_start(
    State(state): State<Arc<AppState>>,
    body: Option<Json<VoiceStartReq>>,
) -> ApiResult {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let status = state
        .voice
        .start_session_async(
            &state.db,
            &state.vault,
            req.project_id.as_deref(),
            req.thread_id.as_deref(),
            req.provider.as_deref(),
        )
        .await?;
    if let Some(ref tid) = req.thread_id {
        state.broadcast(json!({ "type": "thread.updated", "threadId": tid }));
    }
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct VoiceStopReq {
    thread_id: Option<String>,
}

async fn post_voice_session_stop(
    State(state): State<Arc<AppState>>,
    body: Option<Json<VoiceStopReq>>,
) -> ApiResult {
    let tid = body.and_then(|Json(v)| v.thread_id);
    let status = state
        .voice
        .stop_session_async(&state.db, &state.vault, tid.as_deref())
        .await?;
    if let Some(ref thread_id) = tid {
        state.broadcast(json!({ "type": "thread.updated", "threadId": thread_id }));
    }
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

async fn get_voice_session_transcript(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let card = state
        .voice
        .get_session_transcript(&state.db, &state.vault, &id)?;
    Ok(Json(json!({ "transcriptCard": card })))
}

async fn post_voice_barge_in(State(state): State<Arc<AppState>>) -> ApiResult {
    let status = state
        .voice
        .barge_in_async(&state.db, &state.vault)
        .await?;
    Ok(Json(serde_json::to_value(status).unwrap_or_default()))
}

async fn post_voice_dispatch(
    State(state): State<Arc<AppState>>,
    Json(req): Json<VoiceDispatchRequest>,
) -> ApiResult {
    let res = state
        .voice
        .dispatch_intent(&state.db, &state.settings, &state.vault, req)
        .await?;
    if let Some(ref tri) = res.triage_item {
        state.broadcast(json!({ "type": "triage.updated", "projectId": tri.project_id }));
    }
    if let Some(ref tid) = res.thread_id {
        state.broadcast(json!({ "type": "thread.updated", "threadId": tid }));
    }
    Ok(Json(serde_json::to_value(res).unwrap_or_default()))
}

async fn ws_voice(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> Response {
    ws.on_upgrade(move |socket| handle_voice_ws(socket, state))
}

async fn handle_voice_ws(socket: WebSocket, state: Arc<AppState>) {
    let mut rx = state.voice.subscribe();
    let (mut sender, mut receiver) = socket.split();

    let initial = state.voice.status_async(&state.db, &state.vault).await;
    let _ = sender
        .send(WsMessage::Text(
            json!({
                "type": "voice.state",
                "sessionState": initial.state.session_state,
                "active": initial.state.active,
                "bargeInCount": initial.state.barge_in_count
            })
            .to_string()
            .into(),
        ))
        .await;
    let _ = sender
        .send(WsMessage::Text(
            json!({
                "type": "voice.bridge",
                "transport": initial.bridge.transport,
                "ready": initial.bridge.ready,
                "sampleRate": initial.bridge.sample_rate,
                "detail": initial.bridge.detail
            })
            .to_string()
            .into(),
        ))
        .await;

    let (direct_tx, mut direct_rx) = tokio::sync::mpsc::channel::<WsMessage>(64);

    // Attempt to connect real outbound cloud Realtime WS bridge when configured
    let (up_tx, mut up_rx) = tokio::sync::mpsc::channel::<UpstreamVoiceOut>(64);
    let cfg_now = state.voice.load_config(&state.db);
    let upstream: Option<RealtimeUpstreamBridge> = if cfg_now.provider != "local_whisper_piper" {
        match RealtimeUpstreamBridge::connect(&cfg_now, &state.vault, up_tx).await {
            Ok(bridge) => Some(bridge),
            Err(err_msg) => {
                let _ = direct_tx
                    .send(WsMessage::Text(
                        json!({ "type": "voice.error", "message": err_msg })
                            .to_string()
                            .into(),
                    ))
                    .await;
                None
            }
        }
    } else {
        None
    };

    let state_up = state.clone();
    let direct_up_tx = direct_tx.clone();
    let up_forward_task = tokio::spawn(async move {
        while let Some(ev) = up_rx.recv().await {
            match ev {
                UpstreamVoiceOut::AudioPcm(pcm) => {
                    let _ = direct_up_tx.send(WsMessage::Binary(pcm.into())).await;
                }
                UpstreamVoiceOut::Transcript(text) => {
                    state_up
                        .voice
                        .record_realtime_turn(&state_up.db, &state_up.vault, "user", &text);
                    let _ = direct_up_tx
                        .send(WsMessage::Text(
                            json!({ "type": "voice.transcript", "text": text })
                                .to_string()
                                .into(),
                        ))
                        .await;
                }
                UpstreamVoiceOut::ReplyText(text) => {
                    state_up.voice.record_realtime_turn(
                        &state_up.db,
                        &state_up.vault,
                        "assistant",
                        &text,
                    );
                    let _ = direct_up_tx
                        .send(WsMessage::Text(
                            json!({
                                "type": "voice.reply",
                                "action": "realtime_reply",
                                "text": text,
                                "threadId": null
                            })
                            .to_string()
                            .into(),
                        ))
                        .await;
                }
                UpstreamVoiceOut::BargeInAck => {
                    let _ = direct_up_tx
                        .send(WsMessage::Text(
                            json!({
                                "type": "voice.state",
                                "sessionState": "interrupted",
                                "active": true
                            })
                            .to_string()
                            .into(),
                        ))
                        .await;
                }
                UpstreamVoiceOut::Error(msg) => {
                    let _ = direct_up_tx
                        .send(WsMessage::Text(
                            json!({ "type": "voice.error", "message": msg })
                                .to_string()
                                .into(),
                        ))
                        .await;
                }
            }
        }
    });

    let send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(v) => {
                        if sender.send(WsMessage::Text(v.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
                direct = direct_rx.recv() => match direct {
                    Some(msg) => {
                        if sender.send(msg).await.is_err() {
                            break;
                        }
                    }
                    None => break,
                }
            }
        }
    });

    let mut pcm_buf: Vec<u8> = Vec::new();
    let mut pcm_sample_rate: u32 = 16_000;
    let mut active_project: Option<String> = None;
    let mut active_thread: Option<String> = None;
    let tts_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));

    while let Some(Ok(msg)) = receiver.next().await {
        match msg {
            WsMessage::Binary(bin) => {
                if let Some(ref up) = upstream {
                    up.append_pcm(bin.to_vec(), pcm_sample_rate).await;
                } else if pcm_buf.len() < 4 * 1024 * 1024 {
                    pcm_buf.extend_from_slice(&bin);
                }
            }
            WsMessage::Text(txt) => {
                let Ok(v) = serde_json::from_str::<Value>(&txt) else {
                    let _ = direct_tx
                        .send(WsMessage::Text(
                            json!({ "type": "voice.error", "message": "Invalid JSON frame." })
                                .to_string()
                                .into(),
                        ))
                        .await;
                    continue;
                };
                match v["type"].as_str() {
                    Some("ping") => {
                        let _ = direct_tx
                            .send(WsMessage::Text(json!({ "type": "pong" }).to_string().into()))
                            .await;
                    }
                    Some("audio_pcm") => {
                        if let Some(sr) = v["sampleRate"].as_u64() {
                            pcm_sample_rate = (sr as u32).clamp(8_000, 48_000);
                        }
                        if let Some(pid) = v["projectId"].as_str() {
                            active_project = Some(pid.to_string());
                        }
                        if let Some(tid) = v["threadId"].as_str() {
                            active_thread = Some(tid.to_string());
                        }
                        if let Some(b64) = v["dataBase64"].as_str()
                            && let Ok(bytes) = B64.decode(b64.trim())
                        {
                            if let Some(ref up) = upstream {
                                up.append_pcm(bytes, pcm_sample_rate).await;
                            } else if pcm_buf.len() < 4 * 1024 * 1024 {
                                pcm_buf.extend_from_slice(&bytes);
                            }
                        }
                    }
                    Some("audio_commit") => {
                        if let Some(ref up) = upstream {
                            up.commit().await;
                        } else if !pcm_buf.is_empty() {
                            let pcm = std::mem::take(&mut pcm_buf);
                            let wav = pcm16_to_wav(&pcm, pcm_sample_rate);
                            let state_c = state.clone();
                            let tx_c = direct_tx.clone();
                            let gen_c = tts_gen.clone();
                            let my_gen = gen_c.load(std::sync::atomic::Ordering::SeqCst);
                            let pid_opt = v["projectId"]
                                .as_str()
                                .map(str::to_string)
                                .or_else(|| active_project.clone());
                            let tid_opt = v["threadId"]
                                .as_str()
                                .map(str::to_string)
                                .or_else(|| active_thread.clone());
                            let gear_opt = v["gear"].as_str().map(str::to_string);
                            tokio::spawn(async move {
                                let cfg = state_c.voice.load_config(&state_c.db);
                                let masker = state_c.vault.masker();
                                match transcribe_local_whisper(&cfg.local_whisper_url, wav, &masker)
                                    .await
                                {
                                    Ok(transcript) if !transcript.trim().is_empty() => {
                                        if gen_c.load(std::sync::atomic::Ordering::SeqCst) != my_gen
                                        {
                                            return;
                                        }
                                        let req = VoiceDispatchRequest {
                                            project_id: pid_opt,
                                            thread_id: tid_opt,
                                            transcript,
                                            gear: gear_opt,
                                            require_confirm_on_external: true,
                                        };
                                        match state_c
                                            .voice
                                            .dispatch_intent(
                                                &state_c.db,
                                                &state_c.settings,
                                                &state_c.vault,
                                                req,
                                            )
                                            .await
                                        {
                                            Ok(rep) => {
                                                if let Some(ref tri) = rep.triage_item {
                                                    state_c.broadcast(json!({
                                                        "type": "triage.updated",
                                                        "projectId": tri.project_id
                                                    }));
                                                }
                                                if let Some(ref tid) = rep.thread_id {
                                                    state_c.broadcast(json!({
                                                        "type": "thread.updated",
                                                        "threadId": tid
                                                    }));
                                                }
                                                let mut payload = serde_json::to_value(&rep)
                                                    .unwrap_or_else(|_| json!({}));
                                                if let Some(obj) = payload.as_object_mut() {
                                                    obj.insert(
                                                        "type".into(),
                                                        json!("voice.dispatch"),
                                                    );
                                                }
                                                let _ = tx_c
                                                    .send(WsMessage::Text(
                                                        payload.to_string().into(),
                                                    ))
                                                    .await;
                                                if gen_c.load(std::sync::atomic::Ordering::SeqCst)
                                                    != my_gen
                                                {
                                                    return;
                                                }
                                                if let Some(pcm24k) = synthesize_local_piper(
                                                    &cfg.local_piper_url,
                                                    &rep.spoken_response,
                                                    cfg.speed,
                                                )
                                                .await
                                                {
                                                    if gen_c
                                                        .load(std::sync::atomic::Ordering::SeqCst)
                                                        != my_gen
                                                    {
                                                        return;
                                                    }
                                                    let _ = tx_c
                                                        .send(WsMessage::Binary(pcm24k.into()))
                                                        .await;
                                                }
                                            }
                                            Err(e) => {
                                                let _ = tx_c
                                                    .send(WsMessage::Text(
                                                        json!({
                                                            "type": "voice.error",
                                                            "message": masker.mask(&e.to_string())
                                                        })
                                                        .to_string()
                                                        .into(),
                                                    ))
                                                    .await;
                                            }
                                        }
                                    }
                                    Ok(_) => {}
                                    Err(err) => {
                                        let _ = tx_c
                                            .send(WsMessage::Text(
                                                json!({
                                                    "type": "voice.error",
                                                    "message": masker.mask(&err)
                                                })
                                                .to_string()
                                                .into(),
                                            ))
                                            .await;
                                    }
                                }
                            });
                        }
                    }
                    Some("barge_in") => {
                        tts_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        pcm_buf.clear();
                        if let Some(ref up) = upstream {
                            up.barge_in().await;
                        }
                        if let Err(e) = state.voice.barge_in(&state.db, &state.vault) {
                            let _ = direct_tx
                                .send(WsMessage::Text(
                                    json!({
                                        "type": "voice.error",
                                        "message": state.vault.masker().mask(&e.to_string())
                                    })
                                    .to_string()
                                    .into(),
                                ))
                                .await;
                        }
                    }
                    Some("speak_summary") => {
                        let snap = state.voice.build_snapshot(&state.db, &state.vault).await;
                        let _ = direct_tx
                            .send(WsMessage::Text(
                                json!({
                                    "type": "voice.reply",
                                    "action": "status_reply",
                                    "text": snap.spoken_summary,
                                    "threadId": null
                                })
                                .to_string()
                                .into(),
                            ))
                            .await;
                        let state_c = state.clone();
                        let tx_c = direct_tx.clone();
                        let gen_c = tts_gen.clone();
                        let my_gen = gen_c.load(std::sync::atomic::Ordering::SeqCst);
                        let summary_text = snap.spoken_summary;
                        tokio::spawn(async move {
                            let cfg = state_c.voice.load_config(&state_c.db);
                            if let Some(pcm24k) = synthesize_local_piper(
                                &cfg.local_piper_url,
                                &summary_text,
                                cfg.speed,
                            )
                            .await
                            {
                                if gen_c.load(std::sync::atomic::Ordering::SeqCst) != my_gen {
                                    return;
                                }
                                let _ = tx_c.send(WsMessage::Binary(pcm24k.into())).await;
                            } else if gen_c.load(std::sync::atomic::Ordering::SeqCst) == my_gen {
                                let _ = tx_c
                                    .send(WsMessage::Text(
                                        json!({
                                            "type": "voice.tts_audio",
                                            "mode": "browser",
                                            "text": summary_text,
                                            "mime": "audio/wav",
                                            "audioBase64": null
                                        })
                                        .to_string()
                                        .into(),
                                    ))
                                    .await;
                            }
                        });
                    }
                    Some("audio_transcript") => {
                        let text = v["text"].as_str().unwrap_or("").to_string();
                        let req = VoiceDispatchRequest {
                            project_id: v["projectId"].as_str().map(str::to_string),
                            thread_id: v["threadId"].as_str().map(str::to_string),
                            transcript: text,
                            gear: v["gear"].as_str().map(str::to_string),
                            require_confirm_on_external: true,
                        };
                        let state_c = state.clone();
                        let tx_c = direct_tx.clone();
                        tokio::spawn(async move {
                            match state_c
                                .voice
                                .dispatch_intent(&state_c.db, &state_c.settings, &state_c.vault, req)
                                .await
                            {
                                Ok(rep) => {
                                    if let Some(ref tri) = rep.triage_item {
                                        state_c.broadcast(json!({
                                            "type": "triage.updated",
                                            "projectId": tri.project_id
                                        }));
                                    }
                                    if let Some(ref tid) = rep.thread_id {
                                        state_c.broadcast(json!({
                                            "type": "thread.updated",
                                            "threadId": tid
                                        }));
                                    }
                                    let mut payload =
                                        serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
                                    if let Some(obj) = payload.as_object_mut() {
                                        obj.insert("type".into(), json!("voice.dispatch"));
                                    }
                                    let _ = tx_c
                                        .send(WsMessage::Text(payload.to_string().into()))
                                        .await;
                                }
                                Err(e) => {
                                    let _ = tx_c
                                        .send(WsMessage::Text(
                                            json!({
                                                "type": "voice.error",
                                                "message": state_c.vault.masker().mask(&e.to_string())
                                            })
                                            .to_string()
                                            .into(),
                                        ))
                                        .await;
                                }
                            }
                        });
                    }
                    _ => {}
                }
            }
            WsMessage::Close(_) => break,
            _ => {}
        }
    }
    if let Some(up) = upstream {
        up.close().await;
    }
    up_forward_task.abort();
    send_task.abort();
}

// =========================================================================
// 13. Phase 4 Native Desktop Shell & Phone Companion
// =========================================================================

async fn get_desktop_capabilities(State(state): State<Arc<AppState>>) -> Json<Value> {
    let caps = desktop_capabilities(&state.keep_awake);
    Json(serde_json::to_value(caps).unwrap_or_default())
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct DesktopFocusReq {
    token: Option<String>,
}

async fn post_desktop_focus(
    State(state): State<Arc<AppState>>,
    body: Option<Json<DesktopFocusReq>>,
) -> Result<Json<Value>, ApiError> {
    let expected = state
        .desktop_focus_token
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let provided = body
        .and_then(|Json(v)| v.token)
        .unwrap_or_default();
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscribeReq {
    wav_base64: String,
}

async fn post_voice_transcribe(
    State(state): State<Arc<AppState>>,
    Json(req): Json<TranscribeReq>,
) -> ApiResult {
    let bytes = B64
        .decode(req.wav_base64.trim())
        .map_err(|_| ApiError::bad_request("invalid_audio", "Invalid audio recording."))?;
    let transcript = transcribe_wav(&state.db, &state.vault, bytes)
        .await
        .map_err(|msg| ApiError::service_unavailable("stt_unavailable", msg))?;
    Ok(Json(json!({ "text": transcript })))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PickFolderReq {
    title: Option<String>,
}

async fn post_system_pick_folder(body: Option<Json<PickFolderReq>>) -> Json<Value> {
    let title = body.and_then(|Json(v)| v.title);
    let res = tokio::task::spawn_blocking(move || pick_folder(title.as_deref()))
        .await
        .unwrap_or(vectocode_core::companion::PickFolderResult {
            canceled: true,
            path: None,
        });
    Json(serde_json::to_value(res).unwrap_or_default())
}

async fn post_system_pick_files(body: Option<Json<PickFolderReq>>) -> Json<Value> {
    let title = body.and_then(|Json(v)| v.title);
    let paths = tokio::task::spawn_blocking(move || pick_files(title.as_deref()))
        .await
        .unwrap_or_default();
    Json(json!({ "canceled": paths.is_empty(), "paths": paths }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenExternalReq {
    url: String,
}

async fn post_system_open_external(Json(req): Json<OpenExternalReq>) -> ApiResult {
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
struct KeepAwakeReq {
    enabled: bool,
}

async fn post_desktop_keep_awake(
    State(state): State<Arc<AppState>>,
    Json(req): Json<KeepAwakeReq>,
) -> Json<Value> {
    let res = state.keep_awake.set_enabled(req.enabled);
    Json(serde_json::to_value(res).unwrap_or_default())
}

async fn get_companion_status(State(state): State<Arc<AppState>>) -> ApiResult {
    let st = companion_status(&state.db)?;
    Ok(Json(serde_json::to_value(st).unwrap_or_default()))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct PairCompanionReq {
    label: Option<String>,
}

async fn post_companion_pair(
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
struct RevokeCompanionReq {
    pairing_code: Option<String>,
}

async fn post_companion_revoke(
    State(state): State<Arc<AppState>>,
    body: Option<Json<RevokeCompanionReq>>,
) -> ApiResult {
    let code = body.and_then(|Json(v)| v.pairing_code);
    let revoked_count = revoke_companion(&state.db, code.as_deref())?;
    Ok(Json(json!({ "ok": true, "revokedCount": revoked_count })))
}

fn require_companion_auth(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    let auth = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    let code = headers
        .get("x-companion-code")
        .and_then(|v| v.to_str().ok());
    if verify_companion_auth(&state.db, auth, code) {
        Ok(())
    } else {
        Err(CompanionError::Unauthorized.into())
    }
}

async fn get_companion_overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult {
    require_companion_auth(&state, &headers)?;
    let overview = build_companion_overview(&state.db, &state.vault).await?;
    Ok(Json(serde_json::to_value(overview).unwrap_or_default()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompanionTriageActionReq {
    action: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    thread_id: Option<String>,
}

async fn post_companion_triage_action(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CompanionTriageActionReq>,
) -> ApiResult {
    require_companion_auth(&state, &headers)?;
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
            req.thread_id.as_deref(),
            &masker,
        )?;
        state.broadcast(json!({
            "type": "artifact.updated",
            "artifactId": id,
            "status": decision.decision
        }));
        return Ok(Json(json!({ "ok": true, "item": artifact, "decision": decision })));
    }
    let item = apply_triage_action(&state.db, &id, &req.action, &masker.mask(&req.note))?;
    state.broadcast(json!({ "type": "triage.updated", "projectId": item.project_id }));
    Ok(Json(json!({ "ok": true, "item": item })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompanionSteerReq {
    thread_id: String,
    content: String,
}

async fn post_companion_steer(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<CompanionSteerReq>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    require_companion_auth(&state, &headers)?;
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

async fn ws_terminal(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let pid = q.get("project_id").cloned();
    let wt = q.get("worktree").cloned();
    ws.on_upgrade(move |socket| handle_terminal_ws(socket, state, pid, wt))
}

async fn handle_terminal_ws(
    mut socket: WebSocket,
    state: Arc<AppState>,
    project_id: Option<String>,
    worktree: Option<String>,
) {
    let root = state.project_root(project_id.as_deref());
    let cwd = root
        .as_deref()
        .and_then(|r| resolve_worktree_path(r, worktree.as_deref()).ok())
        .or_else(|| root.clone())
        .unwrap_or_else(|| general_workspace_dir(&state.db.data_dir));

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
            let _ = socket
                .send(WsMessage::Text(
                    json!({ "type": "error", "message": err }).to_string().into(),
                ))
                .await;
            return;
        }
    };

    let _ = socket
        .send(WsMessage::Text(
            json!({ "type": "ready", "shell": pty.shell_name })
                .to_string()
                .into(),
        ))
        .await;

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
                        let _ = socket.send(WsMessage::Text(
                            json!({ "type": "exit", "code": code }).to_string().into(),
                        )).await;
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

async fn ws_events(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> Response {
    ws.on_upgrade(move |socket| handle_events_ws(socket, state))
}

async fn handle_events_ws(socket: WebSocket, state: Arc<AppState>) {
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

pub fn resolve_ui_dist_dir() -> PathBuf {
    if let Ok(p) = std::env::var("VECTOCODE_UI_DIR")
        && !p.trim().is_empty()
    {
        return PathBuf::from(p);
    }
    let cwd_dist = Path::new("ui").join("dist");
    if cwd_dist.exists() {
        return cwd_dist;
    }
    PathBuf::from("ui/dist")
}

// =========================================================================
// Vault Detection / Verification, Quota Refresh & Inherited GitHub Connector
// =========================================================================

#[derive(Deserialize)]
struct DetectSecretReq {
    value: String,
}

async fn post_vault_detect(Json(req): Json<DetectSecretReq>) -> Json<Value> {
    let detected = keys::detect_key_kind(&req.value);
    Json(json!({ "detected": detected }))
}

async fn post_vault_verify_secret(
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

async fn post_quota_refresh(State(state): State<Arc<AppState>>) -> Json<Value> {
    let snapshot = refresh_all_quotas(&state.db).await;
    let _ = state.events_tx.send(json!({ "type": "quota.updated" }));
    Json(serde_json::to_value(snapshot).unwrap_or_default())
}

fn pct_enc_query(s: &str) -> String {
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

async fn get_github_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    Json(github::status(&state.db, &state.vault))
}

#[derive(Deserialize)]
struct OriginReq {
    origin: String,
}

fn html_escape_attr(s: &str) -> String {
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

async fn post_github_setup(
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
                Value::String(format!("{origin}/api/github/launch?state={}", pct_enc_query(&st))),
            );
        }
    }
    Ok(Json(res))
}

async fn get_github_launch(Query(q): Query<HashMap<String, String>>) -> Response {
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

async fn get_github_created(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let code = q.get("code").map(String::as_str).unwrap_or("");
    let st = q.get("state").map(String::as_str).unwrap_or("");
    match github::handle_created(&state.vault, code, st).await {
        Ok(url) => Redirect::to(&url).into_response(),
        Err(why) => Redirect::to(&format!("/?github=error&why={}", pct_enc_query(&why))).into_response(),
    }
}

async fn post_github_sign_in(
    State(state): State<Arc<AppState>>,
    Json(req): Json<OriginReq>,
) -> ApiResult {
    let res = github::sign_in(&state.vault, &req.origin)
        .map_err(|m| ApiError::bad_request("github_sign_in_failed", m))?;
    Ok(Json(res))
}

async fn get_github_callback(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    if let Some(err) = q.get("error") {
        let msg = format!(
            "Sign-in was cancelled ({})",
            err.chars().take(60).collect::<String>()
        );
        return Redirect::to(&format!("/?github=error&why={}", pct_enc_query(&msg))).into_response();
    }
    let code = q.get("code").map(String::as_str).unwrap_or("");
    let st = q.get("state").map(String::as_str).unwrap_or("");
    match github::handle_callback(&state.db, &state.vault, code, st).await {
        Ok(()) => {
            let _ = state.desktop_focus_tx.send(());
            Redirect::to("/?github=connected").into_response()
        }
        Err(why) => Redirect::to(&format!("/?github=error&why={}", pct_enc_query(&why))).into_response(),
    }
}

async fn post_github_refresh(State(state): State<Arc<AppState>>) -> ApiResult {
    let res = github::refresh_repos(&state.db, &state.vault)
        .await
        .map_err(|m| ApiError::conflict("github_refresh_failed", m))?;
    Ok(Json(res))
}

async fn get_github_repos(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> Json<Value> {
    let needle = q.get("q").map(String::as_str).unwrap_or("");
    let repos = github::list_repos(&state.db, needle);
    Json(json!({ "repos": repos }))
}

async fn post_github_disconnect(State(state): State<Arc<AppState>>) -> ApiResult {
    github::disconnect(&state.db, &state.vault)
        .map_err(|m| ApiError::internal(m))?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CloneGithubProjectReq {
    repo: String,
    name: Option<String>,
    dest_parent: Option<String>,
}

async fn post_github_project(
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
            c.execute(
                "INSERT INTO projects (id, name, path, default_branch, protected_branch, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?5)",
                rusqlite::params![id, proj_name, norm_path, default_branch, now],
            )?;
            c.execute(
                "INSERT OR REPLACE INTO github_project_links (project_id, repo, default_branch, status, error, updated_at)
                 VALUES (?1, ?2, ?3, 'ready', '', ?4)",
                rusqlite::params![id, repo, default_branch, now],
            )?;
            Ok(())
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;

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

async fn get_project_github(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let Some(root) = state.project_root(Some(&id)) else {
        return Err(ApiError::not_found("project_not_found", "Project not found."));
    };
    let ov = github::inspect_project_github(&state.db, &state.vault, &root).await;
    Ok(Json(serde_json::to_value(ov).unwrap_or_default()))
}

#[derive(Deserialize)]
struct CreateGithubRepoReq {
    name: Option<String>,
}

async fn post_project_github_create_repo(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<CreateGithubRepoReq>,
) -> ApiResult {
    let Some(root) = state.project_root(Some(&id)) else {
        return Err(ApiError::not_found("project_not_found", "Project not found."));
    };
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
    let res = github::create_private_repo_for_project(
        &state.db,
        &state.vault,
        &id,
        &target_name,
        &root,
    )
    .await
    .map_err(|m| ApiError::conflict("github_create_repo_failed", m))?;
    Ok(Json(res))
}

#[derive(Deserialize)]
struct PushGithubReq {
    branch: String,
    worktree: Option<String>,
}

async fn post_project_github_push(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PushGithubReq>,
) -> ApiResult {
    let Some(root) = state.project_root(Some(&id)) else {
        return Err(ApiError::not_found("project_not_found", "Project not found."));
    };
    let dir = match req.worktree.as_deref().map(str::trim).filter(|s| !s.is_empty() && *s != "main") {
        Some(wt) => resolve_worktree_path(&root, Some(wt))?,
        None => root.clone(),
    };
    let ov = github::inspect_project_github(&state.db, &state.vault, &root).await;
    let Some(repo) = ov.owner_repo else {
        return Err(ApiError::bad_request(
            "not_github_repo",
            "Project has no GitHub origin remote.",
        ));
    };
    let branch = github::push_work_branch(&state.db, &state.vault, &dir, &repo, req.branch.trim())
        .await
        .map_err(|m| ApiError::conflict("github_push_failed", m))?;
    Ok(Json(json!({ "ok": true, "branch": branch })))
}

async fn post_project_github_latest(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let Some(root) = state.project_root(Some(&id)) else {
        return Err(ApiError::not_found("project_not_found", "Project not found."));
    };
    let ov = github::inspect_project_github(&state.db, &state.vault, &root).await;
    let Some(repo) = ov.owner_repo else {
        return Err(ApiError::bad_request(
            "not_github_repo",
            "Project has no GitHub origin remote.",
        ));
    };
    let msg = github::fetch_latest_main(&state.db, &state.vault, &root, &repo)
        .await
        .map_err(|m| ApiError::conflict("github_fetch_failed", m))?;
    Ok(Json(json!({ "ok": true, "message": msg })))
}

async fn post_project_github_pr(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<github::CreatePrRequest>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let Some(root) = state.project_root(Some(&id)) else {
        return Err(ApiError::not_found("project_not_found", "Project not found."));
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
    let pr = github::create_pull_request(&root, &state.vault, req, footer.as_deref())
        .await
        .map_err(|m| ApiError::conflict("github_pr_failed", m))?;
    Ok((StatusCode::CREATED, Json(json!({ "pullRequest": pr }))))
}

// =========================================================================
// 7b. Vault PUT & Encrypted Password Vault
// =========================================================================

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PutSecretReq {
    value: String,
    scope: Option<String>,
    project_id: Option<String>,
}

async fn put_vault_secret(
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

async fn get_passwords_status(State(state): State<Arc<AppState>>) -> ApiResult {
    let st = passwords::status(&state.vault, &state.db.data_dir)?;
    Ok(Json(serde_json::to_value(st).unwrap_or_else(|_| json!({}))))
}

async fn get_passwords(State(state): State<Arc<AppState>>) -> ApiResult {
    let entries = passwords::list(&state.vault, &state.db.data_dir)?;
    Ok(Json(json!({ "entries": entries })))
}

async fn post_password(
    State(state): State<Arc<AppState>>,
    Json(req): Json<PasswordInput>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let entry = passwords::add(&state.vault, &state.db.data_dir, req)?;
    Ok((StatusCode::CREATED, Json(json!({ "entry": entry }))))
}

async fn get_passwords_match(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let url = q.get("url").map(String::as_str).unwrap_or("");
    let matches = passwords::match_for_url(&state.vault, &state.db.data_dir, url)?;
    Ok(Json(json!({ "matches": matches, "entries": matches })))
}

async fn put_password(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PasswordInput>,
) -> ApiResult {
    let entry = passwords::update(&state.vault, &state.db.data_dir, &id, req)?;
    Ok(Json(json!({ "entry": entry })))
}

async fn delete_password(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let deleted = passwords::remove(&state.vault, &state.db.data_dir, &id)?;
    Ok(Json(json!({ "ok": true, "deleted": deleted })))
}

async fn get_password_secret(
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
struct ImportPasswordsReq {
    csv: Option<String>,
    text: Option<String>,
}

async fn post_passwords_import(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ImportPasswordsReq>,
) -> ApiResult {
    let raw = req.csv.or(req.text).unwrap_or_default();
    let res = passwords::import_csv(&state.vault, &state.db.data_dir, &raw)?;
    Ok(Json(serde_json::to_value(res).unwrap_or_else(|_| json!({}))))
}

// =========================================================================
// 11b. Live Chromium Browser (CDP Screencast & Computer Use)
// =========================================================================

async fn get_browser_live_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let st = state.live_browser.status().await;
    Json(serde_json::to_value(st).unwrap_or_else(|_| json!({})))
}

async fn post_browser_live_start(
    State(state): State<Arc<AppState>>,
    body: Option<Json<StartBrowserReq>>,
) -> ApiResult {
    let req = body.map(|Json(r)| r).unwrap_or_default();
    let st = state.live_browser.start(req).await?;
    Ok(Json(serde_json::to_value(st).unwrap_or_else(|_| json!({}))))
}

async fn post_browser_live_stop(State(state): State<Arc<AppState>>) -> Json<Value> {
    state.live_browser.stop().await;
    let st = state.live_browser.status().await;
    Json(json!({ "ok": true, "status": st }))
}

#[derive(Deserialize)]
struct LiveBrowserNavigateReq {
    url: String,
}

async fn post_browser_live_navigate(
    State(state): State<Arc<AppState>>,
    Json(req): Json<LiveBrowserNavigateReq>,
) -> ApiResult {
    let st = state.live_browser.navigate(&req.url).await?;
    Ok(Json(serde_json::to_value(st).unwrap_or_else(|_| json!({}))))
}

async fn post_browser_live_action(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BrowserActionReq>,
) -> ApiResult {
    let res = state.live_browser.perform_action(req).await?;
    Ok(Json(serde_json::to_value(res).unwrap_or_else(|_| json!({}))))
}

async fn get_browser_live_snapshot(State(state): State<Arc<AppState>>) -> ApiResult {
    let snap = state.live_browser.snapshot().await?;
    Ok(Json(
        serde_json::to_value(snap).unwrap_or_else(|_| json!({})),
    ))
}

async fn get_browser_live_screenshot(State(state): State<Arc<AppState>>) -> ApiResult {
    let png_base64 = state.live_browser.screenshot().await?;
    Ok(Json(json!({
        "pngBase64": png_base64,
        "data": png_base64
    })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LiveBrowserVaultFillReq {
    entry_id: Option<String>,
    id: Option<String>,
    #[serde(default)]
    submit: bool,
}

async fn post_browser_live_vault_fill(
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
    Ok(Json(serde_json::to_value(res).unwrap_or_else(|_| json!({}))))
}

async fn ws_browser(
    ws: WebSocketUpgrade,
    State(state): State<Arc<AppState>>,
) -> Response {
    ws.on_upgrade(move |socket| handle_browser_ws(socket, state))
}

async fn handle_browser_ws(socket: WebSocket, state: Arc<AppState>) {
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
    };
    if let Ok(txt) = serde_json::to_string(&initial_meta) {
        if sender.send(WsMessage::Text(txt.into())).await.is_err() {
            return;
        }
    }
    if let Some(frame) = state.live_browser.latest_frame().await {
        if let Ok(txt) = serde_json::to_string(&frame) {
            if sender.send(WsMessage::Text(txt.into())).await.is_err() {
                return;
            }
        }
    }

    let send_task = tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    if let Ok(txt) = serde_json::to_string(&ev) {
                        if sender.send(WsMessage::Text(txt.into())).await.is_err() {
                            break;
                        }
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
                        let _ = state
                            .live_browser
                            .dispatch_mouse(ev, x, y, button, click_count, delta_x, delta_y)
                            .await;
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
                        let _ = state
                            .live_browser
                            .dispatch_key(ev, key, code, text, modifiers)
                            .await;
                    }
                    "text" => {
                        if let Some(text) = v["text"].as_str() {
                            let _ = state.live_browser.insert_text(text).await;
                        }
                    }
                    "resize" => {
                        let w = v["width"].as_u64().unwrap_or(1280) as u32;
                        let h = v["height"].as_u64().unwrap_or(800) as u32;
                        let _ = state.live_browser.resize(w, h).await;
                    }
                    "nav" => {
                        if let Some(url) = v["url"].as_str() {
                            let _ = state.live_browser.navigate(url).await;
                        }
                    }
                    "back" => {
                        let _ = state.live_browser.back().await;
                    }
                    "forward" => {
                        let _ = state.live_browser.forward().await;
                    }
                    "reload" => {
                        let _ = state.live_browser.reload().await;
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
// 11c. Desktop Computer Use, Connectors Hub & Built-in MCP
// =========================================================================

fn api_base_url_from_headers(headers: &HeaderMap) -> String {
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

async fn get_computer_status() -> Json<Value> {
    let st = computer::status();
    Json(serde_json::to_value(st).unwrap_or_else(|_| json!({})))
}

async fn get_computer_screenshot() -> ApiResult {
    let shot = computer::screenshot_png_base64()
        .await
        .map_err(|m| ApiError::service_unavailable("computer_screenshot_failed", m))?;
    Ok(Json(
        serde_json::to_value(shot).unwrap_or_else(|_| json!({})),
    ))
}

async fn get_computer_windows() -> ApiResult {
    let windows = computer::list_windows()
        .await
        .map_err(|m| ApiError::service_unavailable("computer_windows_failed", m))?;
    Ok(Json(json!({ "windows": windows })))
}

async fn post_computer_action(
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

async fn get_connectors(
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

async fn post_connector_connect(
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

async fn post_connector_test(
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

async fn post_connector_disconnect(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let disconnected = connectors::disconnect_connector(&state.vault, &state.db.data_dir, &id)
        .map_err(|m| ApiError::bad_request("connector_disconnect_failed", m))?;
    Ok(Json(json!({ "ok": true, "disconnected": disconnected })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectorActionReq {
    action: String,
    params: Option<Value>,
}

async fn post_connector_action(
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

async fn post_mcp_builtin(
    State(state): State<Arc<AppState>>,
    Json(req): Json<Value>,
) -> Json<Value> {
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn_test_server() -> (
        PathBuf,
        Arc<AppState>,
        String,
        tokio::task::JoinHandle<()>,
    ) {
        // Safe in unit tests run with --test-threads=1
        unsafe {
            std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
        }
        let dir = std::env::temp_dir().join(format!("vc-srv-unit-{}", uuid::Uuid::new_v4()));
        let ui_dir = dir.join("ui-dist");
        std::fs::create_dir_all(&ui_dir).expect("create temp ui dir");
        let state = Arc::new(AppState::new(dir.clone(), ui_dir).expect("AppState::new"));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local_addr");
        let app = build_router(state.clone());
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (dir, state, format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn project_free_endpoints_accept_null_default_and_infer_provider() {
        let (dir, state, base, server_handle) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // 1. Create a project-free thread with an agy model and explicit null projectId.
        let res = client
            .post(format!("{base}/api/threads"))
            .json(&json!({
                "projectId": null,
                "title": "General chat",
                "model": "agy:claude-opus-4-6"
            }))
            .send()
            .await
            .expect("POST /api/threads");
        assert_eq!(res.status(), StatusCode::CREATED);
        let body: Value = res.json().await.expect("thread json");
        assert_eq!(body["thread"]["projectId"], Value::Null);
        let tid = body["thread"]["id"]
            .as_str()
            .expect("thread id")
            .to_string();
        let thread_provider: String = state
            .db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT provider FROM threads WHERE id = ?1",
                    rusqlite::params![tid],
                    |r| r.get(0),
                )?)
            })
            .expect("thread provider row");
        assert_eq!(thread_provider, "agy");

        // 2. Listing all threads or filtering by project_id=default returns the thread with projectId: null.
        let list_all: Value = client
            .get(format!("{base}/api/threads"))
            .send()
            .await
            .expect("GET /api/threads")
            .json()
            .await
            .expect("threads json");
        let found_all = list_all["threads"]
            .as_array()
            .expect("threads array")
            .iter()
            .find(|t| t["id"] == tid)
            .expect("created thread in GET /api/threads");
        assert_eq!(found_all["projectId"], Value::Null);

        let list_default: Value = client
            .get(format!("{base}/api/threads?project_id=default"))
            .send()
            .await
            .expect("GET /api/threads?project_id=default")
            .json()
            .await
            .expect("default threads json");
        assert!(
            list_default["threads"]
                .as_array()
                .expect("default threads array")
                .iter()
                .any(|t| t["id"] == tid && t["projectId"] == Value::Null),
            "expected project_id=default filter to include null-project thread"
        );

        // 3. Sending a message on a project-free thread uses <data_dir>/general and infers provider from model.
        let msg_res = client
            .post(format!("{base}/api/threads/{tid}/messages"))
            .json(&json!({
                "content": "hello general workspace",
                "model": "codex:gpt-5.3-codex"
            }))
            .send()
            .await
            .expect("POST /api/threads/{id}/messages");
        assert!(
            msg_res.status().is_success(),
            "post_thread_message failed: {}",
            msg_res.status()
        );
        let msg_body: Value = msg_res.json().await.expect("message response json");
        assert!(
            msg_body["assistantMessage"]["content"]
                .as_str()
                .unwrap_or("")
                .contains("codex:gpt-5.3-codex"),
            "expected assistant reply to echo inferred model: {msg_body}"
        );
        assert!(
            dir.join("general").is_dir(),
            "expected general workspace directory under data_dir"
        );

        let run_res = client
            .post(format!("{base}/api/threads/{tid}/runs"))
            .json(&json!({
                "content": "run general workspace",
                "model": "codex:gpt-5.3-codex"
            }))
            .send()
            .await
            .expect("POST /api/threads/{id}/runs");
        assert!(
            run_res.status().is_success(),
            "post_thread_run failed: {}",
            run_res.status()
        );
        let run_provider: String = state
            .db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT provider FROM runs WHERE thread_id = ?1 ORDER BY started_at DESC LIMIT 1",
                    rusqlite::params![tid],
                    |r| r.get(0),
                )?)
            })
            .expect("run row inserted for thread run");
        assert_eq!(run_provider, "codex");
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;

        // 4. Project-free /api/mentions returns default threads and built-in helper agents.
        let mentions_body: Value = client
            .get(format!("{base}/api/mentions"))
            .send()
            .await
            .expect("GET /api/mentions")
            .json()
            .await
            .expect("mentions json");
        let mentions_str = mentions_body["mentions"].to_string();
        assert!(
            mentions_str.contains("claude") && mentions_str.contains("General chat"),
            "expected built-in helpers and general thread in mentions: {mentions_str}"
        );

        // 5. All other project-scoped endpoints accept projectId: null cleanly.
        let art_res = client
            .post(format!("{base}/api/artifacts"))
            .json(&json!({
                "projectId": null,
                "threadId": tid,
                "title": "General Artifact",
                "kind": "markdown",
                "content": "# General"
            }))
            .send()
            .await
            .expect("POST /api/artifacts");
        assert!(art_res.status().is_success());
        let art_body: Value = art_res.json().await.expect("artifact json");
        let aid = art_body["artifact"]["id"]
            .as_str()
            .expect("artifact id")
            .to_string();

        let rev_res = client
            .post(format!("{base}/api/review/comments"))
            .json(&json!({
                "projectId": null,
                "threadId": null,
                "targetKind": "artifact_pin",
                "artifactId": aid,
                "xPct": 25.0,
                "yPct": 50.0,
                "body": "Looks good"
            }))
            .send()
            .await
            .expect("POST /api/review/comments");
        assert!(rev_res.status().is_success());

        let hive_res = client
            .post(format!("{base}/api/hive/posts"))
            .json(&json!({
                "projectId": null,
                "threadId": null,
                "author": "user",
                "body": "General hive note"
            }))
            .send()
            .await
            .expect("POST /api/hive/posts");
        assert!(hive_res.status().is_success());

        let lease_res = client
            .post(format!("{base}/api/hive/leases"))
            .json(&json!({
                "projectId": null,
                "owner": "worker-1",
                "pathPrefix": "notes/"
            }))
            .send()
            .await
            .expect("POST /api/hive/leases");
        assert!(lease_res.status().is_success());

        let mem_res = client
            .put(format!("{base}/api/extensions/memory"))
            .json(&json!({
                "projectId": null,
                "content": "Project-free memory note"
            }))
            .send()
            .await
            .expect("PUT /api/extensions/memory");
        assert!(mem_res.status().is_success());

        let browser_res = client
            .post(format!("{base}/api/browser/session"))
            .json(&json!({
                "projectId": null,
                "url": "http://127.0.0.1:4173",
                "task": "Verify preview"
            }))
            .send()
            .await
            .expect("POST /api/browser/session");
        assert!(browser_res.status().is_success());

        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn computer_action_reads_shield_mode_setting() {
        let (dir, _state, base, server_handle) = spawn_test_server().await;
        let client = reqwest::Client::new();

        // Default shieldMode ("Balanced") requires confirmation before action validation.
        let balanced_res = client
            .post(format!("{base}/api/computer/action"))
            .json(&json!({ "action": "click" }))
            .send()
            .await
            .expect("POST /api/computer/action (Balanced)");
        assert_eq!(balanced_res.status(), StatusCode::OK);
        let balanced_body: Value = balanced_res.json().await.expect("balanced json");
        assert_eq!(balanced_body["ok"], false);
        assert_eq!(balanced_body["needsConfirmation"], true);

        // Switching global shieldMode to "Full Auto" must bypass Shield confirmation
        // (and hit missing-coordinate validation rather than returning needsConfirmation: true).
        let put_res = client
            .put(format!("{base}/api/settings/global"))
            .json(&json!({ "values": { "shieldMode": "Full Auto" } }))
            .send()
            .await
            .expect("PUT /api/settings/global");
        assert!(put_res.status().is_success());

        let auto_res = client
            .post(format!("{base}/api/computer/action"))
            .json(&json!({ "action": "click" }))
            .send()
            .await
            .expect("POST /api/computer/action (Full Auto)");
        assert_eq!(auto_res.status(), StatusCode::BAD_REQUEST);
        let auto_body: Value = auto_res.json().await.expect("full auto error json");
        assert_eq!(auto_body["code"], "computer_action_failed");

        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn vault_verify_and_delete_respect_explicit_scope() {
        let (dir, _state, base, server_handle) = spawn_test_server().await;
        let client = reqwest::Client::new();

        let create_global = client
            .post(format!("{base}/api/vault/secrets"))
            .json(&json!({
                "name": "CUSTOM_TEST_KEY",
                "value": "global-secret-value-1111",
                "scope": "global"
            }))
            .send()
            .await
            .expect("create global secret");
        assert_eq!(create_global.status(), StatusCode::CREATED);

        let create_project = client
            .post(format!("{base}/api/vault/secrets"))
            .json(&json!({
                "name": "CUSTOM_TEST_KEY",
                "value": "project-secret-value-2222",
                "scope": "project",
                "projectId": "proj_scoped_1"
            }))
            .send()
            .await
            .expect("create project secret");
        assert_eq!(create_project.status(), StatusCode::CREATED);

        // Explicit scope=global verifies global row even when project_id is present.
        let verify_global = client
            .post(format!(
                "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=global&project_id=proj_scoped_1"
            ))
            .send()
            .await
            .expect("verify global");
        assert_eq!(verify_global.status(), StatusCode::OK);

        // Deleting scope=global must leave scope=project intact.
        let del_global = client
            .delete(format!(
                "{base}/api/vault/secrets/CUSTOM_TEST_KEY?scope=global&project_id=proj_scoped_1"
            ))
            .send()
            .await
            .expect("delete global");
        assert_eq!(del_global.status(), StatusCode::OK);

        let verify_global_after = client
            .post(format!(
                "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=global&project_id=proj_scoped_1"
            ))
            .send()
            .await
            .expect("verify global after delete");
        assert_eq!(verify_global_after.status(), StatusCode::NOT_FOUND);

        let verify_project_after = client
            .post(format!(
                "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=project&project_id=proj_scoped_1"
            ))
            .send()
            .await
            .expect("verify project after global delete");
        assert_eq!(verify_project_after.status(), StatusCode::OK);

        let del_project = client
            .delete(format!(
                "{base}/api/vault/secrets/CUSTOM_TEST_KEY?scope=project&project_id=proj_scoped_1"
            ))
            .send()
            .await
            .expect("delete project");
        assert_eq!(del_project.status(), StatusCode::OK);

        let verify_project_gone = client
            .post(format!(
                "{base}/api/vault/secrets/CUSTOM_TEST_KEY/verify?scope=project&project_id=proj_scoped_1"
            ))
            .send()
            .await
            .expect("verify project after project delete");
        assert_eq!(verify_project_gone.status(), StatusCode::NOT_FOUND);

        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn ui_index_sets_no_store_cache_headers() {
        let dir = std::env::temp_dir().join(format!("vc-srv-cache-{}", uuid::Uuid::new_v4()));
        let ui_dir = dir.join("ui-dist");
        let assets_dir = ui_dir.join("assets");
        std::fs::create_dir_all(&assets_dir).expect("create temp ui assets dir");
        std::fs::write(ui_dir.join("index.html"), "<!doctype html><title>VectoCode</title>")
            .expect("write index.html");
        std::fs::write(assets_dir.join("index-test.js"), "console.log(1);")
            .expect("write asset js");

        let state = Arc::new(AppState::new(dir.clone(), ui_dir).expect("AppState::new"));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local_addr");
        let base = format!("http://{addr}");
        let app = build_router(state);
        let server_handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let index_res = client
            .get(format!("{base}/"))
            .send()
            .await
            .expect("GET /");
        assert_eq!(index_res.status(), StatusCode::OK);
        let index_cc = index_res
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            index_cc.contains("no-store"),
            "expected no-store Cache-Control on /, got {index_cc:?}"
        );
        assert_eq!(
            index_res
                .headers()
                .get(header::PRAGMA)
                .and_then(|v| v.to_str().ok()),
            Some("no-cache")
        );
        assert!(
            index_res.headers().get(header::LAST_MODIFIED).is_none(),
            "Last-Modified must be stripped from / so WebView2 cannot revalidate stale bundles"
        );

        let asset_res = client
            .get(format!("{base}/assets/index-test.js"))
            .send()
            .await
            .expect("GET /assets/index-test.js");
        assert_eq!(asset_res.status(), StatusCode::OK);
        let asset_cc = asset_res
            .headers()
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        assert!(
            asset_cc.contains("immutable"),
            "expected immutable Cache-Control on hashed assets, got {asset_cc:?}"
        );

        server_handle.abort();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
