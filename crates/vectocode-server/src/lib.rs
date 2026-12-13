mod agent_commands;
mod connector_access;
mod documents;
mod fleet;
mod frame_input;
mod legacy_chat;
mod project_checks;
mod reply;
mod review_board;
mod schedule_sessions;
mod verification;
mod voice_coordinator;
mod voice_packs;

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use rusqlite::OptionalExtension;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tower_http::services::{ServeDir, ServeFile};
use vectocode_core::adapters::{
    detect_local_endpoints, is_test_adapter_mode, list_providers, model_context_window, run_doctor,
};
use vectocode_core::browser::{
    BrowserActionReq, BrowserError, BrowserWsEvent, LiveBrowserManager, StartBrowserReq,
};
use vectocode_core::commands::{
    CommandContext, context, execute_command, list_commands, list_queued_steers,
    queue_steer_message, resolve_mentions, run_compaction,
};
use vectocode_core::companion::{
    CompanionError, KeepAwakeController, build_companion_overview, companion_status,
    desktop_capabilities, pair_companion, pick_files, pick_folder, revoke_companion,
    verify_companion_auth,
};
use vectocode_core::continuation::PriorRun;
use vectocode_core::db::{Db, normalize_project_id, now_ms};
use vectocode_core::evidence::{self, GitEvidence};
use vectocode_core::extensions::{
    create_skill, delete_skill, get_mcp_config, get_project_memory, list_rules, save_rule,
    scan_skills, set_project_memory,
};
use vectocode_core::git::{
    Checkpoints, GitError, create_worktree, default_branch_for, execution_dir, get_diff,
    list_files, list_worktrees, read_file_content, remove_worktree, resolve_worktree_path,
    revert_hunk, run_hook_command, stage_hunk,
};
use vectocode_core::orchestrator::{
    HeavyBuildLimiter, HiveRunParams, HiveWorkerSpec, OrchError, RunHandoff, RunRegistry,
    RunUserMessage, ThreadRunParams, acquire_lease, apply_pending_desktop_triage_action,
    apply_pending_triage_action, cancel_thread_run, create_hive_post, infer_provider_for_model,
    list_hive_posts, list_leases, list_thread_runs, release_lease, reviewable_triage_items,
    spawn_thread_run, start_hive_run,
};
use vectocode_core::passwords::{self, PasswordError, PasswordInput};
use vectocode_core::plugins::{self, PluginError};
use vectocode_core::pty::PtySession;
use vectocode_core::quota::{fetch_quota_snapshot, refresh_all_quotas};
use vectocode_core::review::{
    BrowserSession, CreateBrowserSessionInput, CreateReviewCommentInput, DecisionTarget,
    PatchReviewCommentInput, RAW_ARTIFACT_CSP, ReviewCommentFilter, ReviewError,
    create_review_comment, delete_review_comment, detect_media_mime_and_kind, extract_local_media,
    inspect_local_media, is_text_mime, launch_browser_session, list_persisted_browser_sessions,
    list_review_comments, parse_byte_range, patch_review_comment, record_artifact_decision,
    render_raw_artifact, send_review_batch, validate_preview_url,
};
use vectocode_core::routing::{self, Decision, RouteRequest};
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
    VoiceError, pcm16_to_wav, transcribe_wav,
};
use vectocode_core::{computer, connectors, github, keys, mcp_builtin};

pub type DesktopConsent = Arc<dyn Fn(String, tokio::sync::oneshot::Sender<bool>) + Send + Sync>;
#[derive(Clone)]
pub struct AppState {
    pub computer_consent: Arc<std::sync::OnceLock<DesktopConsent>>,
    computer_prompt: Arc<tokio::sync::Mutex<()>>,
    fleet: Arc<vectocode_core::fleet::Manager>,
    schedule_sessions: schedule_sessions::Sessions,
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
        let run_registry = RunRegistry::open(&db).map_err(|error| error.to_string())?;
        let keep_awake = KeepAwakeController::new();
        let resolved = settings.resolve(None, None);
        if resolved.effective["keepAwake"].as_bool().unwrap_or(false) {
            let _ = keep_awake.set_enabled(true);
        }
        let (events_tx, _) = broadcast::channel(256);
        let voice = VoiceEngine::with_runs(run_registry.clone(), events_tx.clone());
        let (desktop_focus_tx, _) = broadcast::channel(16);
        Ok(Self {
            computer_consent: Default::default(),
            computer_prompt: Default::default(),
            fleet: Default::default(),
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
            schedule_sessions: schedule_sessions::Sessions::default(),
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
                    .query_row("SELECT path FROM projects WHERE id = ?1", [pid], |r| {
                        r.get(0)
                    })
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
            ReviewError::Conflict(m) => Self::conflict("review_changed", m),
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
        .merge(fleet::router())
        .merge(verification::router())
        .merge(review_board::router())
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
        .route(
            "/api/projects/{id}/github/reviews",
            get(project_checks::inbox),
        )
        .route(
            "/api/projects/{id}/checks",
            get(project_checks::list)
                .post(project_checks::run)
                .patch(project_checks::decide),
        )
        .route(
            "/api/project-checks/repositories",
            get(project_checks::repositories),
        )
        .route(
            "/api/projects/{id}/checks/fix",
            post(project_checks::fix::start),
        )
        .route("/api/projects/{id}/rules", get(project_checks::rules))
        .route(
            "/api/project-checks/guard",
            get(project_checks::guard::show).post(project_checks::guard::configure),
        )
        .route("/api/projects/{id}/diff", get(project_diff))
        .route(
            "/api/projects/{id}/diff/stage-hunk",
            post(project_stage_hunk),
        )
        .route(
            "/api/projects/{id}/diff/unstage-hunk",
            post(project_unstage_hunk),
        )
        .route(
            "/api/projects/{id}/diff/revert-hunk",
            post(project_revert_hunk),
        )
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
        .route(
            "/api/threads/{id}",
            patch(patch_thread).delete(delete_thread),
        )
        .route(
            "/api/threads/{id}/messages",
            get(get_thread_messages).post(post_thread_message),
        )
        .route(
            "/api/threads/{id}/messages/{message_id}",
            patch(patch_chat_message),
        )
        .route(
            "/api/threads/{id}/runs",
            get(get_thread_runs).post(post_thread_run),
        )
        .route(
            "/api/threads/{id}/media-capability",
            get(frame_input::inspect),
        )
        .route("/api/threads/{id}/route", post(preview_thread_route))
        .route(
            "/api/threads/{id}/runs/{run_id}/evidence",
            get(get_run_evidence),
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
        .route(
            "/api/hive/leases",
            get(get_hive_leases).post(post_hive_lease),
        )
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
        .route(
            "/api/vault/secrets",
            get(get_vault_secrets).post(post_vault_secret),
        )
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
        .route(
            "/api/providers/detect-local",
            post(post_detect_local_providers),
        )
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
        .route(
            "/api/projects/{id}/github/push",
            post(post_project_github_push),
        )
        .route(
            "/api/projects/{id}/github/latest",
            post(post_project_github_latest),
        )
        .route("/api/projects/{id}/github/pr", post(post_project_github_pr))
        // 9. Extensions, Hooks, Schedules & Artifacts
        .route("/api/extensions/mcp", get(get_ext_mcp).put(put_ext_mcp))
        .route(
            "/api/extensions/plugins",
            get(get_plugins).post(post_plugins),
        )
        .route(
            "/api/extensions/access",
            get(connector_access::get_access).put(connector_access::put_access),
        )
        .route(
            "/api/extensions/access/custom",
            post(connector_access::add_server).delete(connector_access::remove_server),
        )
        .route(
            "/api/extensions/skills",
            get(get_ext_skills).post(post_ext_skill),
        )
        .route(
            "/api/extensions/skills/{scope}/{slug}",
            delete(delete_ext_skill),
        )
        .route(
            "/api/extensions/rules",
            get(get_ext_rules).put(put_ext_rules),
        )
        .route(
            "/api/extensions/memory",
            get(get_ext_memory).put(put_ext_memory),
        )
        .route("/api/hooks", get(get_hooks).put(put_hooks))
        .route("/api/hooks/test", post(post_hooks_test))
        .route("/api/hooks/review", post(post_hooks_review))
        .route("/api/schedules", get(get_schedules).post(post_schedule))
        .route(
            "/api/schedules/{id}/action",
            post(schedule_sessions::handle),
        )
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
        .route("/api/artifacts/{id}/decision", post(post_artifact_decision))
        .route("/api/artifacts/{id}/raw", get(get_artifact_raw))
        .route("/api/preview/validate-url", post(post_preview_validate_url))
        .route("/api/media/inspect", post(post_media_inspect))
        .route("/api/media/extract", post(post_media_extract))
        .route("/api/media/stream", get(get_media_stream))
        .route("/api/browser/session", post(post_browser_session))
        .route("/api/browser/sessions", get(get_browser_sessions))
        // 11b. Live Chromium Browser (CDP screencast & computer-use)
        .route("/api/browser/live/status", get(get_browser_live_status))
        .route("/api/browser/live/tabs", post(post_browser_tab))
        .route("/api/browser/live/start", post(post_browser_live_start))
        .route("/api/browser/live/stop", post(post_browser_live_stop))
        .route(
            "/api/browser/live/navigate",
            post(post_browser_live_navigate),
        )
        .route("/api/browser/live/action", post(post_browser_live_action))
        .route("/api/browser/live/snapshot", get(get_browser_live_snapshot))
        .route(
            "/api/browser/live/screenshot",
            get(get_browser_live_screenshot),
        )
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
        .route(
            "/api/voice/packs",
            get(voice_packs::status).post(voice_packs::manage),
        )
        .route("/api/voice/prepare", post(voice_packs::prepare))
        .route("/api/voice/synthesize", post(post_voice_synthesize))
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
        .route("/api/voice/workspace", post(post_voice_workspace))
        .route("/api/review/revise", post(post_voice_revision))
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
        let serve = ServeDir::new(&state.ui_dist_dir).not_found_service(ServeFile::new(index_html));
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
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        Html(html),
    )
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

async fn doctor_handler(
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
        return Err(ApiError::not_found(
            "project_not_found",
            "Project not found.",
        ));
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
    vectocode_core::git::ensure_checkout_idle(&state.db, &id, &wt_dir)?;
    stage_hunk(&wt_dir, &req.path, &req.patch)?;
    Ok(Json(json!({ "ok": true })))
}

async fn project_unstage_hunk(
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

async fn project_revert_hunk(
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

async fn list_project_checkpoints(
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
    let store = Checkpoints::open(&state.db, &id, &root, req.worktree.as_deref())?;
    let checkpoint = store.save(req.thread_id.as_deref(), req.message.as_deref())?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "checkpoint": checkpoint })),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RewindReq {
    worktree: Option<String>,
    checkpoint_id: String,
    #[serde(default)]
    confirmed: bool,
}

async fn project_rewind(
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
    let context_model = r
        .get::<_, Option<String>>(17)?
        .unwrap_or_else(|| model.clone());
    let context_provider = r
        .get::<_, Option<String>>(18)?
        .unwrap_or(r.get::<_, String>(16)?);
    let budget = vectocode_core::adapters::model_budget_for(&context_provider, &context_model);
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
        "tokenBudget": budget.tokens,
        "contextModel": context_model,
        "contextProvider": context_provider,
        "usageSource": "estimated",
        "budgetSource": budget.source,
        "providerContextWindow": budget.provider_window,
        "planChecklist": plan,
        "createdAt": ts_to_iso(r.get::<_, i64>(14)?),
        "updatedAt": ts_to_iso(r.get::<_, i64>(15)?),
        "provider": r.get::<_, String>(16)?
    }))
}

fn load_thread_json(db: &Db, thread_id: &str) -> Result<Option<Value>, ApiError> {
    db.with(|c| {
        Ok(c.query_row(
            "SELECT id, project_id, worktree_path, title, mode, model, effort, shield_mode, pinned, archived, status, tokens_used, plan_checklist_json, context_window, created_at, updated_at, provider, context_model, context_provider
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
    let pid = q
        .get("project_id")
        .map(String::as_str)
        .filter(|s| !s.is_empty());
    let archived_filter = q.get("archived").map(String::as_str);

    let threads = state
        .db
        .with(|c| {
            let mut stmt = c.prepare(
                "SELECT id, project_id, worktree_path, title, mode, model, effort, shield_mode, pinned, archived, status, tokens_used, plan_checklist_json, context_window, created_at, updated_at, provider, context_model, context_provider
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
    let clean_pid = if pid == "default" {
        None
    } else {
        Some(pid.as_str())
    };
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
    if req.archived == Some(true) && state.voice.desktop_call_active() {
        return Err(ApiError::conflict(
            "active_call",
            "End the voice call before archiving a chat.",
        ));
    }
    let now = now_ms();
    let safe = state.db.with(|c| {
            if req.archived == Some(true) && c.query_row("SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id=?1 AND status='running')", [&id], |row| row.get::<_,bool>(0))? {
                return Ok(false);
            }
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
                let provider = infer_provider_for_model(v, None);
                c.execute(
                    "UPDATE threads SET model = ?1, context_window = ?2, updated_at = ?3,
                         context_model = NULL, context_provider = NULL,
                         cli_session_id = CASE WHEN provider = ?5 AND model = ?1 THEN cli_session_id ELSE '' END,
                         provider = ?5 WHERE id = ?4",
                    rusqlite::params![v, ctx_win, now, id, provider],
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
                    "UPDATE threads SET worktree_path = ?1, branch = ?1, updated_at = ?2,
                        cli_session_id = CASE WHEN worktree_path = ?1 THEN cli_session_id ELSE '' END WHERE id = ?3",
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
            Ok(true)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?;
    if !safe {
        return Err(ApiError::conflict(
            "active_run",
            "Wait for the run to finish before archiving this chat.",
        ));
    }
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
    if state.voice.desktop_call_active() {
        return Err(ApiError::conflict(
            "active_call",
            "End the voice call before deleting a chat.",
        ));
    }
    let deleted = state.db.with(|c| {
        let tx = c.unchecked_transaction()?;
        if tx.execute("DELETE FROM threads WHERE id=?1 AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id=?1 AND status='running')", [&id])? == 0 {
            return Ok(false);
        }
        tx.execute("DELETE FROM messages WHERE thread_id = ?1", [&id])?;
        tx.execute("DELETE FROM steering_queue WHERE thread_id = ?1", [&id])?;
        tx.commit()?;
        Ok(true)
    }).map_err(|e| ApiError::internal(e.to_string()))?;
    if !deleted {
        return Err(ApiError::conflict(
            "delete_chat",
            "This chat is running or no longer available. Refresh and try again.",
        ));
    }
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));
    Ok(Json(json!({ "ok": true, "id": id })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct MessageChange {
    project_id: String,
    worktree: String,
    action: String,
    expected_content: String,
    expected_reaction: String,
    expected_pinned: bool,
    reaction: String,
}

// Keep the original row for Restore, existing run provenance and checkpoints.
// Deleted messages are ineligible for new replies and chat compaction.
async fn patch_chat_message(
    State(state): State<Arc<AppState>>,
    UrlPath((tid, mid)): UrlPath<(String, String)>,
    Json(req): Json<MessageChange>,
) -> ApiResult {
    let invalid = || ApiError::bad_request("message_action", "Choose a supported message action.");
    if !req.reaction.is_empty() {
        let groups: Vec<[String; 3]> =
            serde_json::from_str(include_str!("../../../ui/src/message-emoji.json"))
                .expect("emoji catalog");
        if req.action != "react"
            || !groups.iter().any(|group| {
                group[2].split('|').any(|entry| {
                    entry
                        .split_once(' ')
                        .is_some_and(|(glyph, _)| glyph == req.reaction)
                })
            })
        {
            return Err(invalid());
        }
    }
    if !matches!(
        req.action.as_str(),
        "delete" | "restore" | "react" | "pin" | "unpin"
    ) {
        return Err(invalid());
    }
    let changed = state.db.with(|c| Ok(c.execute(
        "UPDATE messages SET
            kind = CASE ?5 WHEN 'delete' THEN 'deleted_' || kind
                          WHEN 'restore' THEN substr(kind,9) ELSE kind END,
            metadata_json = CASE WHEN ?5 = 'pin' THEN json_set(metadata_json,'$.pinned',json('true'))
                            WHEN ?5 = 'unpin' THEN json_remove(metadata_json,'$.pinned')
                            WHEN ?5 != 'react' THEN metadata_json
                            WHEN ?6 = '' THEN json_remove(metadata_json,'$.reaction')
                            ELSE json_set(metadata_json,'$.reaction',?6) END
         WHERE thread_id=?1 AND id=?2 AND role IN ('user','assistant')
           AND EXISTS(SELECT 1 FROM threads t WHERE t.id=?1 AND t.project_id=?3 AND t.archived=0
             AND COALESCE(NULLIF(t.worktree_path,''),'main')=?4
             AND (t.project_id='default' OR EXISTS(SELECT 1 FROM projects p WHERE p.id=t.project_id AND p.archived=0)))
           AND ((?5='restore' AND kind IN ('deleted_chat','deleted_plan'))
             OR (?5!='restore' AND kind IN ('chat','plan') AND content=?7
               AND COALESCE(json_extract(metadata_json,'$.reaction'),'')=?8
               AND COALESCE(json_extract(metadata_json,'$.pinned'),0)=?9))",
        rusqlite::params![tid,mid,req.project_id,req.worktree,req.action,req.reaction,req.expected_content,req.expected_reaction,req.expected_pinned],
    )?)).map_err(|_| ApiError::internal("Could not save this message change."))?;
    if changed != 1 {
        return Err(ApiError::conflict(
            "stale_message",
            "The message or conversation changed. Reopen it and try again.",
        ));
    }
    Ok(Json(json!({"ok":true})))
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
                    if matches!(
                        r.get::<_, String>(3)?.as_str(),
                        "deleted_chat" | "deleted_plan"
                    ) {
                        return Ok(json!({"id":r.get::<_,String>(0)?, "threadId":id,
                            "role":r.get::<_,String>(2)?, "kind":"deleted", "content":"",
                            "createdAt":ts_to_iso(r.get::<_,i64>(6)?)}));
                    }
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
    Ok(Json(
        json!({ "messages": messages, "queuedSteers": queued }),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostMessageReq {
    #[serde(default)]
    stream: bool,
    #[serde(flatten)]
    run: PostRunReq,
}

async fn post_thread_message(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<PostMessageReq>,
) -> ApiResult<Response> {
    let PostMessageReq { stream, run: req } = req;
    let content = req.content.trim();
    if stream || !(content.starts_with('/') || content.starts_with('!') || content == "?") {
        return legacy_chat::submit(state, id, req, stream).await;
    }
    if !req.documents.is_empty()
        || req.media_frames.is_some()
        || req.media_approval.is_some()
        || req.reply_to.is_some()
        || req.director.is_some()
        || req.independent_review
        || req.require_plan_approval
        || req.handoff.is_some()
        || req.routing.is_some()
    {
        return Err(ApiError::bad_request(
            "command_options",
            "Send this command separately from a run or attachment.",
        ));
    }
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    if thread["archived"] == true {
        return Err(ApiError::conflict(
            "archived_thread",
            "Restore the conversation first.",
        ));
    }
    let pid = thread["projectId"].as_str().unwrap_or("default");
    let wt = thread["worktree"].as_str().unwrap_or("main");
    let model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["model"].as_str().unwrap_or("claude-sonnet-4-6"));
    let root = state.project_root(Some(pid));
    execution_dir(&state.db.data_dir, Some(pid), root.as_deref(), Some(wt))
        .map_err(|err| ApiError::conflict("workspace_unavailable", err.to_string()))?;
    let clean_pid = if pid == "default" { None } else { Some(pid) };
    let resolved = state.settings.resolve(clean_pid, root.as_deref());
    let masker = state.vault.masker();
    let masked_user_content = masker.mask(content);

    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let user_meta = json!({ "mentions": req.mentions });
    let provider = infer_provider_for_model(model, req.provider.as_deref());
    let token_budget = vectocode_core::adapters::model_budget_for(&provider, model).tokens;
    let key: Option<String> = None;

    state
        .db
        .with(|c| {
            c.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at, context_key)
                 VALUES (?1, ?2, 'user', 'user', ?3, 'chat', ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    user_msg_id,
                    id,
                    masked_user_content,
                    user_meta.to_string(),
                    context::estimate(&masked_user_content),
                    now,
                    key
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
    let (assistant_text, assistant_kind, assistant_meta, delta_tokens) = {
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
            Err(err) => (masker.mask(&err), "chat", json!({ "error": true }), 16),
        }
    };

    let asst_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let asst_now = now_ms();
    let simulated = if is_test_adapter_mode() {
        req.simulate_tokens.clamp(0, 10_000_000)
    } else {
        0
    };
    let added =
        context::estimate(&masked_user_content) + context::estimate(&assistant_text) + simulated;
    let new_total_tokens: i64 = state.db.with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at, context_key)
                 VALUES (?1, ?2, 'assistant', 'assistant', ?3, ?4, ?5, ?6, ?7, ?8)",
                rusqlite::params![
                    asst_msg_id,
                    id,
                    assistant_text,
                    assistant_kind,
                    assistant_meta.to_string(),
                    delta_tokens,
                    asst_now,
                    key
                ],
            )?;
            let count = tx.query_row(
                "UPDATE threads SET tokens_used = tokens_used + ?1, last_prompt_at = ?2, updated_at = ?2
                 WHERE id = ?3 RETURNING tokens_used",
                rusqlite::params![added, asst_now, id], |r| r.get(0)
            )?;
            tx.commit()?;
            Ok(count)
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

    let checkpoint = context::maybe_compact(
        &state.db,
        &id,
        Some(pid),
        root.as_deref(),
        wt,
        &resolved.effective,
        new_total_tokens,
        token_budget,
        &state.events_tx,
        &masker,
    );
    let compaction_error = checkpoint.as_ref().err();
    let compaction = checkpoint.as_ref().ok().and_then(|value| value.as_ref());

    let updated_thread = load_thread_json(&state.db, &id)?
        .ok_or_else(|| ApiError::not_found("thread_not_found", "Thread not found."))?;
    state.broadcast(json!({ "type": "thread.updated", "threadId": id }));

    Ok(Json(json!({
        "userMessage": user_message,
        "assistantMessage": assistant_message,
        "autoCompacted": compaction.is_some(),
        "compaction": compaction,
        "compactionError": compaction_error,
        "thread": updated_thread
    }))
    .into_response())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PostRunReq {
    goal_id: Option<String>,
    director: Option<vectocode_core::orchestrator::DirectorApproval>,
    #[serde(default)]
    documents: Vec<documents::Document>,
    reply_to: Option<reply::Source>,
    media_frames: Option<Vec<vectocode_core::adapters::images::SelectedFrame>>,
    media_approval: Option<vectocode_core::adapters::images::Approval>,
    #[serde(default)]
    independent_review: bool,
    reviewer: Option<routing::Target>,
    #[serde(default)]
    require_plan_approval: bool,
    content: String,
    #[serde(default)]
    mentions: Vec<String>,
    gear: Option<String>,
    model: Option<String>,
    provider: Option<String>,
    #[serde(default)]
    simulate_tokens: i64,
    handoff: Option<RunHandoffReq>,
    routing: Option<RouteRequest>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RunHandoffReq {
    source_run_id: String,
    request_id: String,
    #[serde(default)]
    resume_interrupted: bool,
    #[serde(default)]
    previous_process_stopped: bool,
}

async fn choose_route(state: &AppState, request: &RouteRequest) -> ApiResult<Decision> {
    let providers = tokio::task::spawn_blocking(list_providers)
        .await
        .map_err(|_| ApiError::internal("Provider discovery was interrupted."))?;
    routing::choose(&state.db, request, &providers)
        .map_err(|message| ApiError::conflict("no_eligible_route", message))
}

async fn preview_thread_route(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(request): Json<RouteRequest>,
) -> ApiResult {
    if load_thread_json(&state.db, &id)?.is_none() {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    }
    Ok(Json(
        json!({"routing": choose_route(&state, &request).await?}),
    ))
}

async fn start_streaming_thread_run(
    state: Arc<AppState>,
    id: String,
    req: PostRunReq,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let Some(thread) = load_thread_json(&state.db, &id)? else {
        return Err(ApiError::not_found("thread_not_found", "Thread not found."));
    };
    run_in_thread(state, id, thread, req).await
}

// Review handoffs pass the exact thread snapshot checked against the saved report.
async fn run_in_thread(
    state: Arc<AppState>,
    id: String,
    thread: Value,
    mut req: PostRunReq,
) -> ApiResult<(StatusCode, Json<Value>)> {
    if !req.documents.is_empty()
        && (req.handoff.is_some() || req.media_frames.is_some() || req.media_approval.is_some())
    {
        return Err(ApiError::bad_request(
            "documents_scope",
            "Send documents separately from images or a handoff.",
        ));
    }
    if req.director.is_some()
        && (req.gear.as_deref() != Some("Orchestrator")
            || req.handoff.is_some()
            || req.routing.is_some()
            || req.require_plan_approval
            || req.media_frames.is_some()
            || req.media_approval.is_some()
            || req.reply_to.is_some()
            || !req.documents.is_empty()
            || !req.mentions.is_empty()
            || req.model.is_none()
            || req.provider.is_none())
    {
        return Err(ApiError::bad_request(
            "director_scope",
            "Send the Director task separately, with the approved lead and no attachments.",
        ));
    }
    let frames = frame_input::prepare(&state, &thread, &mut req).await?;
    let content = req.content.trim();
    if content.is_empty() {
        return Err(ApiError::bad_request(
            "empty_message",
            "Prompt content cannot be empty.",
        ));
    }

    let pid = thread["projectId"]
        .as_str()
        .unwrap_or("default")
        .to_string();
    let wt = thread["worktree"].as_str().unwrap_or("main").to_string();
    let mut gear = req
        .gear
        .as_deref()
        .unwrap_or_else(|| thread["gear"].as_str().unwrap_or("Quick"))
        .to_string();
    match gear.as_str() {
        "Quick" | "VectoFlow" | "Orchestrator" => {}
        "VectoHive" if req.handoff.is_some() && req.gear.is_none() => {}
        "VectoHive" => {
            return Err(ApiError::bad_request(
                "team_approval_required",
                "Review and approve the Fleet assignments before starting a team. For one model, choose Spark.",
            ));
        }
        _ => {
            return Err(ApiError::bad_request(
                "unsupported_gear",
                "Select a supported work mode.",
            ));
        }
    }
    let mut model = req
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| thread["model"].as_str().unwrap_or("claude-sonnet-4-6"))
        .to_string();
    let mut provider = infer_provider_for_model(&model, req.provider.as_deref());
    let routing = if let Some(mut routing) = req.routing {
        if req.handoff.is_some()
            || gear == "VectoHive"
            || (routing.planner.is_some() && gear != "VectoFlow")
        {
            return Err(ApiError::bad_request(
                "incompatible_route",
                "Start a separate run for automatic assignment. A separate planner requires VectoFlow.",
            ));
        }
        // A normal explicit model/provider choice remains binding even with a list of alternatives.
        if req.provider.is_some() || req.model.is_some() {
            if routing
                .candidates
                .first()
                .is_none_or(|first| first.model != model || first.provider != provider)
            {
                return Err(ApiError::bad_request(
                    "route_conflicts_with_pin",
                    "The first candidate must match the explicitly selected provider and model.",
                ));
            }
            routing.pinned = true;
        }
        let decision = choose_route(&state, &routing).await?;
        provider = decision.selected.target.provider.clone();
        model = decision.selected.target.model.clone();
        Some(decision)
    } else {
        None
    };
    let effort = thread["effort"].as_str().unwrap_or("medium").to_string();
    let shield = thread["shieldMode"]
        .as_str()
        .unwrap_or("Balanced")
        .to_string();
    let token_budget = vectocode_core::adapters::model_budget_for(&provider, &model).tokens;
    let root = state.project_root(Some(&pid));
    let masker = state.vault.masker();
    let masked_user_content = masker.mask(content);
    let handoff = if let Some(handoff) = req.handoff {
        let request_id = uuid::Uuid::parse_str(&handoff.request_id).map_err(|_| {
            ApiError::bad_request("invalid_handoff", "The handoff needs a valid request ID.")
        })?;
        if req
            .model
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
            || req.provider.is_none()
        {
            return Err(ApiError::bad_request(
                "invalid_handoff",
                "Choose a model from another connected provider.",
            ));
        }
        let Some(prior) = PriorRun::load(&state.db, &pid, &id, &handoff.source_run_id)
            .map_err(|e| ApiError::internal(e.to_string()))?
        else {
            return Err(ApiError::not_found(
                "handoff_source_not_found",
                "The source run is not in this conversation.",
            ));
        };
        if prior.worktree.as_deref() != Some(wt.as_str()) {
            return Err(ApiError::conflict(
                "handoff_worktree_changed",
                "Return to the earlier run's worktree before continuing with its result.",
            ));
        }
        let checkpoint = if handoff.resume_interrupted {
            if prior.status != "interrupted"
                || prior.stage.is_none()
                || prior.request.is_none()
                || prior.checkout_key.is_none()
            {
                return Err(ApiError::conflict(
                    "checkpoint_unavailable",
                    "This run has no recoverable interruption in the selected worktree.",
                ));
            }
            if !handoff.previous_process_stopped || prior.process_active() {
                return Err(ApiError::conflict(
                    "provider_may_be_active",
                    "Confirm the interrupted provider and its tools have stopped before continuing.",
                ));
            }
            Some(prior.checkpoint(&masker))
        } else {
            if prior.status != "completed" || prior.output.trim().is_empty() {
                return Err(ApiError::conflict(
                    "handoff_source_unavailable",
                    "Wait until the earlier run has a completed result.",
                ));
            }
            None
        };
        let prior_provider = if prior.provider == "antigravity" {
            "agy"
        } else {
            &prior.provider
        };
        if (checkpoint.is_none() && prior_provider == provider)
            || !list_providers().providers.iter().any(|p| {
                p.id == provider && p.installed && p.authenticated && p.models.contains(&model)
            })
        {
            return Err(ApiError::bad_request(
                "invalid_handoff_provider",
                "Choose a connected model. A completed result needs a different provider for the next step.",
            ));
        }
        gear = "Quick".to_string();
        Some(RunHandoff {
            source_id: handoff.source_run_id,
            request_id: request_id.to_string(),
            source_provider: prior.provider,
            source_excerpt: masker.mask(&prior.output).chars().take(6_000).collect(),
            source_check: prior.check,
            source_checkout: prior.checkout_key,
            source_base: prior.base_commit,
            checkpoint,
        })
    } else {
        None
    };
    let user_msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let mut user_meta = json!({ "mentions": req.mentions, "handoffSourceId": handoff.as_ref().map(|prior| &prior.source_id) });
    if let Some(id) = req.goal_id {
        if req.reply_to.is_some()
            || frames.is_some()
            || !req.documents.is_empty()
            || handoff.is_some()
            || routing.is_some()
            || !req.mentions.is_empty()
        {
            return Err(ApiError::bad_request(
                "goal_scope",
                "Send a goal on its own.",
            ));
        }
        user_meta["goalId"] = json!(id);
    }
    if let Some(images) = &frames {
        user_meta["mediaFrames"] = images.metadata();
    }
    if let Some(reply) = &req.reply_to {
        if handoff.is_some() || gear == "VectoHive" {
            return Err(ApiError::bad_request(
                "reply_scope",
                "Send a quoted reply in the original conversation.",
            ));
        }
        user_meta["replyTo"] = reply.check(&state.db, &thread, content, &masker)?;
    }

    let prompt = documents::attach(content, &req.documents, &masker, &mut user_meta)?;
    if !req.documents.is_empty()
        && matches!(provider.as_str(), "agy" | "antigravity")
        && prompt.len() > 16000
    {
        return Err(ApiError::bad_request(
            "documents_provider",
            "This CLI needs a smaller input. Split the document or choose another model.",
        ));
    }
    let user_message = json!({
        "id": user_msg_id,
        "threadId": id,
        "role": "user",
        "kind": "chat",
        "content": masked_user_content,
        "meta": user_meta,
        "createdAt": ts_to_iso(now)
    });

    let launch = if req.require_plan_approval {
        vectocode_core::orchestrator::spawn_path_run
    } else {
        spawn_thread_run
    };
    let params = ThreadRunParams {
        director: req.director,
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
        prompt,
        token_budget,
        simulate_tokens: req.simulate_tokens,
        user_message: Some(RunUserMessage {
            id: user_msg_id,
            content: masked_user_content,
            metadata: user_meta,
        }),
        handoff,
        routing,
    };
    let run = if let Some(frames) = frames {
        vectocode_core::orchestrator::spawn_frame_run(params, frames)?
    } else {
        launch(params)?
    };

    if req.independent_review
        && run["reused"] != true
        && let Some(run_id) = run["id"].as_str()
    {
        vectocode_core::verification::request_review(&state.db, run_id, req.reviewer.as_ref())
            .map_err(ApiError::internal)?;
    }
    let user_message = if run["reused"] == true {
        Value::Null
    } else {
        user_message
    };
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

async fn get_run_evidence(
    State(state): State<Arc<AppState>>,
    UrlPath((id, run_id)): UrlPath<(String, String)>,
) -> ApiResult {
    let record = state.db.with(|c| {
        Ok(c.query_row(
            "SELECT r.project_id, r.worktree_label, r.git_evidence_json, r.status, r.checkout_key,
                    CASE WHEN r.provider = 'multi' THEN r.worker_events_json END
             FROM runs r JOIN threads t ON r.thread_id = t.id AND r.project_id = t.project_id
             WHERE r.id = ?1 AND r.thread_id = ?2",
            rusqlite::params![run_id, id], |row| Ok((
                row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?, row.get::<_, String>(3)?, row.get::<_, Option<String>>(4)?,
                row.get::<_, Option<String>>(5)?,
            )),
        ).optional()?)
    }).map_err(|e| ApiError::internal(e.to_string()))?;
    let Some((pid, worktree, raw, status, checkout, worker_json)) = record else {
        return Err(ApiError::not_found(
            "run_not_found",
            "This task has no such run.",
        ));
    };
    let check: Option<GitEvidence> = raw.and_then(|raw| serde_json::from_str(&raw).ok());
    let root = state
        .project_root(Some(&pid))
        .or_else(|| (pid == "default").then(|| state.db.data_dir.join("general")));
    let mut workers = Vec::new();
    if let Some(raw) = worker_json {
        let rows: Vec<vectocode_core::orchestrator::WorkerTraceEvent> = serde_json::from_str(&raw)
            .map_err(|_| ApiError::internal("Cannot load team evidence."))?;
        for worker in rows {
            let dir = root
                .as_deref()
                .and_then(|path| resolve_worktree_path(path, Some(&worker.worktree)).ok());
            let freshness = evidence::freshness(dir, worker.git_evidence.as_ref()).await;
            workers.push(json!({
                "worker": worker.worker, "worktree": worker.worktree, "status": worker.status,
                "gitEvidence": worker.git_evidence, "freshness": freshness,
            }));
        }
    }
    let cwd = root
        .zip(worktree.as_deref())
        .and_then(|(root, wt)| resolve_worktree_path(&root, Some(wt)).ok());
    let freshness =
        if checkout.is_some() && cwd.as_deref().and_then(evidence::checkout_key) != checkout {
            evidence::Freshness::Unavailable
        } else {
            evidence::freshness(cwd, check.as_ref()).await
        };
    Ok(Json(json!({
        "runId": run_id, "threadId": id, "projectId": pid, "worktree": worktree,
        "status": status, "gitEvidence": check, "freshness": freshness, "workers": workers,
    })))
}

async fn post_thread_run_cancel(
    State(state): State<Arc<AppState>>,
    UrlPath((id, run_id)): UrlPath<(String, String)>,
) -> ApiResult {
    let run = cancel_thread_run(
        &state.db,
        &state.run_registry,
        &state.events_tx,
        &id,
        &run_id,
    )?;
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
    let masked = state.vault.masker().mask(&req.content);
    let queued = queue_steer_message(&state.db, &id, &masked)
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
    .map_err(|error| ApiError::conflict("checkpoint_unavailable", masker.mask(&error)))?;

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
    let mut data = context::metrics(&state.db, &id, &resolved)
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let rules = list_rules(&state.db.data_dir, root.as_deref());
    let rules_tokens: i64 = rules.iter().map(|r| (r.content.len() / 4) as i64).sum();
    let memory_pid = pid.filter(|p| !p.trim().is_empty()).unwrap_or("default");
    let memory = get_project_memory(&state.db, memory_pid)
        .ok()
        .unwrap_or_default();
    let memory_tokens = (memory.len() / 4) as i64;
    let env_vars: Vec<Value> = state
        .settings
        .env_with_provenance(root.as_deref())
        .into_iter()
        .map(|(k, _, layer)| json!({ "key": k, "value": "***", "layer": layer }))
        .collect();

    data["breakdown"] = json!({
        "rulesTokens": rules_tokens, "memoryTokens": memory_tokens,
        "filesTokens": null, "toolsTokens": null, "chatTokens": data["tokenCount"]
    });
    data["ruleEstimates"] = json!(
        rules
            .iter()
            .map(|r| json!({"name":r.source,"tokens":r.content.len()/4}))
            .collect::<Vec<_>>()
    );
    data["availableSkills"] = json!(
        vectocode_core::extensions::scan_skills(&state.db.data_dir, root.as_deref())
            .into_iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
    );
    data["loadedRules"] = json!(rules.into_iter().map(|r| r.source).collect::<Vec<_>>());
    data["envVars"] = json!(env_vars);
    data["shieldMode"] = thread["shieldMode"].clone();
    data["activeWorktree"] = json!(wt);
    Ok(Json(data))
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
    let posts =
        list_hive_posts(&state.db, &pid, since).map_err(|e| ApiError::internal(e.to_string()))?;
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
    let lease = acquire_lease(&state.db, &pid, &req.owner, &req.path_prefix, wt)?;
    Ok((StatusCode::CREATED, Json(json!({ "lease": lease }))))
}

async fn delete_hive_lease(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    if !release_lease(&state.db, &id)? {
        return Err(ApiError::not_found(
            "lease_not_found",
            "This folder is no longer reserved.",
        ));
    }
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
    let tid = req
        .thread_id
        .as_deref()
        .map(str::trim)
        .unwrap_or("")
        .to_string();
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
    let items = reviewable_triage_items(&state.db, pid)
        .await
        .map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "items": items })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TriageActionReq {
    review_token: Option<String>,
    action: String,
    #[serde(default)]
    note: String,
}

fn answer_pending_request(
    state: &AppState,
    id: &str,
    action: &str,
    note: &str,
    desktop: bool,
    review_token: Option<&str>,
) -> Result<vectocode_core::orchestrator::TriageItem, ApiError> {
    use rusqlite::OptionalExtension;
    let changed = || {
        ApiError::conflict(
            "request_changed",
            "This request is no longer pending in its original chat and working copy. Refresh to continue.",
        )
    };
    let (project, thread, copy) = state
        .db
        .with(|c| {
            Ok(c.query_row(
                "SELECT project_id, thread_id, worktree_path FROM triage_items
             WHERE id = ?1 AND decision IN ('', 'pending')",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?)
        })
        .map_err(|e| ApiError::internal(e.to_string()))?
        .ok_or_else(changed)?;
    // The guarded update checks the same owner, working copy and pending state
    // under the database write lock. A late retry must never undo a decision.
    let note = state.vault.masker().mask(note);
    let result = if desktop {
        apply_pending_desktop_triage_action(
            &state.db,
            id,
            action,
            &note,
            (&project, &thread, &copy),
            review_token,
        )
    } else {
        apply_pending_triage_action(
            &state.db,
            id,
            action,
            &note,
            &project,
            &thread,
            review_token,
        )
    };
    result.map_err(|e| match e {
        OrchError::Invalid(ref text) if text.ends_with("not found.") => changed(),
        OrchError::Conflict(reason) => ApiError::conflict("review_changed", reason),
        _ => e.into(),
    })
}

async fn post_triage_action(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
    Json(req): Json<TriageActionReq>,
) -> ApiResult {
    let item = answer_pending_request(
        &state,
        &id,
        &req.action,
        &req.note,
        true,
        req.review_token.as_deref(),
    )?;
    state.broadcast(json!({ "type": "triage.updated", "projectId": item.project_id }));
    Ok(Json(json!({ "item": item })))
}

// =========================================================================
// 5. Slash Commands & Mentions
// =========================================================================

fn plugin_error(error: PluginError) -> ApiError {
    match error {
        PluginError::Changed => ApiError::conflict("plugin_changed", error.to_string()),
        PluginError::Invalid(message) => ApiError::bad_request("invalid_plugin", message),
        PluginError::Storage(_) => ApiError::internal(error.to_string()),
    }
}

async fn get_plugins(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = normalize_project_id(q.get("project_id").map(String::as_str));
    let plugins = plugins::list(&state.db, &pid).map_err(plugin_error)?;
    Ok(Json(json!({ "plugins": plugins })))
}

async fn post_plugins(State(state): State<Arc<AppState>>, Json(body): Json<Value>) -> ApiResult {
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

async fn get_commands(
    State(state): State<Arc<AppState>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let pid = q.get("project_id").map(String::as_str);
    let root = state.project_root(pid);
    let mut cmds = list_commands(&state.db.data_dir, root.as_deref());
    plugins::append_commands(&state.db, &normalize_project_id(pid), &mut cmds)
        .map_err(plugin_error)?;
    cmds.retain(|c| c.source != "compat");
    Ok(Json(json!({ "commands": cmds })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExecuteCommandReq {
    input: String,
    #[serde(default)]
    shell_confirmed: bool,
    composer_shield: Option<String>,
    project_id: Option<String>,
    thread_id: Option<String>,
    worktree: Option<String>,
}

async fn post_execute_command(
    State(state): State<Arc<AppState>>,
    Json(req): Json<ExecuteCommandReq>,
) -> ApiResult {
    if let Some((name, args)) = req.input.trim().split_once(char::is_whitespace)
        && name.eq_ignore_ascii_case("/agents")
    {
        return agent_commands::execute(state, &req, args.trim()).await;
    }
    let root = state.project_root(req.project_id.as_deref());
    if normalize_project_id(req.project_id.as_deref()) != "default" && root.is_none() {
        return Err(ApiError::conflict(
            "scope_changed",
            "Reopen this project before running a command.",
        ));
    }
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
    let result = vectocode_core::commands::execute_command_with_shell_consent(
        &ctx,
        &req.input,
        req.shell_confirmed,
        req.composer_shield.as_deref(),
    )
    .await
    .map_err(|e| ApiError::bad_request("command_error", e))?;
    if result.kind == "pause_goal"
        && let (Some(tid), Some(id)) = (req.thread_id.as_deref(), result.data["runId"].as_str())
    {
        vectocode_core::orchestrator::cancel_thread_run(
            &state.db,
            &state.run_registry,
            &state.events_tx,
            tid,
            id,
        )?;
    }
    if result.kind == "schedule_paused"
        && let Some(id) = result.data["id"].as_str()
    {
        state.schedule_sessions.stop(id).await;
    }
    if result.kind == "review_requested" {
        state.broadcast(json!({ "type": "triage.updated", "projectId": req.project_id }));
    }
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
    vectocode_core::connector_grants::record_choice(
        &state.db,
        &scope,
        req.project_id.as_deref(),
        &req.values,
    )
    .map_err(ApiError::internal)?;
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

async fn put_ext_mcp(State(state): State<Arc<AppState>>, Json(req): Json<PutMcpReq>) -> ApiResult {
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
    save_rule(
        &state.db.data_dir,
        root.as_deref(),
        &req.source,
        &req.content,
    )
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

async fn put_hooks(State(state): State<Arc<AppState>>, Json(req): Json<PutHooksReq>) -> ApiResult {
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

async fn get_schedules(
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
    state.schedule_sessions.stop(&id).await;
    let schedule = update_schedule(&state.db, &id, req)?;
    Ok(Json(json!({ "schedule": schedule })))
}

async fn delete_schedule_handler(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    state.schedule_sessions.stop(&id).await;
    let _ = delete_schedule(&state.db, &id).map_err(|e| ApiError::internal(e.to_string()))?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn get_artifacts(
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
    #[serde(default)]
    expected_version: i64,
    expected_status: Option<String>,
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

async fn get_artifact_raw(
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
struct ValidatePreviewUrlReq {
    project_id: Option<String>,
    url: String,
}

async fn post_preview_validate_url(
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
    #[serde(flatten)]
    options: vectocode_core::review::MediaExtractOptions,
}

async fn post_media_extract(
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
    session_id: Option<String>,
}

async fn post_voice_session_stop(
    State(state): State<Arc<AppState>>,
    body: Option<Json<VoiceStopReq>>,
) -> ApiResult {
    let req = body.map(|Json(v)| v).unwrap_or_default();
    let tid = req.thread_id;
    let status = state
        .voice
        .stop_session_if_current(
            &state.db,
            &state.vault,
            tid.as_deref(),
            req.session_id.as_deref(),
        )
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
    let status = state.voice.barge_in_async(&state.db, &state.vault).await?;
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

async fn post_voice_revision(
    State(state): State<Arc<AppState>>,
    Json(input): Json<vectocode_core::review::board::RevisionInput>,
) -> ApiResult {
    let result = state
        .voice
        .revise_wireframe(&state.db, &state.settings, &state.vault, input)
        .await?;
    state.broadcast(
        json!({"type":"artifact.updated","artifactId":result["artifact"]["id"],"status":"pending"}),
    );
    Ok(Json(result))
}

async fn post_voice_workspace(
    State(state): State<Arc<AppState>>,
    Json(req): Json<vectocode_core::voice::WorkspaceVoiceControl>,
) -> ApiResult {
    let result = state
        .voice
        .control_workspace(&state.db, &state.settings, &state.vault, req)?;
    Ok(Json(result))
}

async fn ws_voice(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
    ws.on_upgrade(move |socket| handle_voice_ws(socket, state))
}

/// Every local reply, including typed commands and summaries, has one
/// synthesis path. A barge-in invalidates late audio and fallback speech.
fn queue_local_voice_reply(
    state: Arc<AppState>,
    tx: tokio::sync::mpsc::Sender<WsMessage>,
    generation: Arc<std::sync::atomic::AtomicU64>,
    session: String,
    text: String,
) {
    let original = generation.load(std::sync::atomic::Ordering::SeqCst);
    tokio::spawn(async move {
        let cfg = state.voice.load_config(&state.db);
        if !state.voice.accepts_audio(&session)
            || !cfg.enabled
            || cfg.provider != "local_whisper_piper"
        {
            return;
        }
        let pcm = cfg.speak_local(&state.db.data_dir, &text).await;
        if !state.voice.accepts_audio(&session)
            || generation.load(std::sync::atomic::Ordering::SeqCst) != original
        {
            return;
        }
        let message = match pcm {
            Ok(pcm) => WsMessage::Binary(pcm.into()),
            Err(_) => WsMessage::Text(json!({
                "type":"voice.error", "message":"Local speech is unavailable. Read the reply in your transcript."
            }).to_string().into()),
        };
        let _ = tx.send(message).await;
    });
}

// An older PCM client can omit "target". Snapshot its original call now,
// never the chat that happens to be current when transcription finishes.
fn socket_request(state: &AppState, session: &str, frame: &Value) -> Option<VoiceDispatchRequest> {
    if !state.voice.owns_session(session) {
        return None;
    }
    let mut req = vectocode_core::voice::session_request(&state.db, session, "").ok()??;
    let pid = frame["projectId"].as_str();
    let tid = frame["threadId"].as_str().filter(|s| !s.is_empty());
    if pid.is_some() && pid != req.project_id.as_deref()
        || tid.is_some() && tid != req.thread_id.as_deref()
        || frame["gear"]
            .as_str()
            .zip(req.gear.as_deref())
            .is_some_and(|(a, b)| a != b)
    {
        return None;
    }
    if let Some(value) = frame.get("target") {
        let target: vectocode_core::voice::VoiceTurnTarget =
            serde_json::from_value(value.clone()).ok()?;
        if target.session_id != session {
            return None;
        }
        req.target = Some(target);
    }
    if let Some(id) = frame["triageItemId"].as_str() {
        // Decisions always need an explicit current chat selected in the UI.
        if pid.is_none() || tid.is_none() {
            return None;
        }
        req.triage_item_id = Some(id.into());
        req.review_token = frame["reviewToken"].as_str().map(str::to_string);
    }
    if req.gear.is_none() {
        req.gear = frame["gear"].as_str().map(str::to_string);
    }
    Some(req)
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
                "sessionId": initial.state.session_id,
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

    let Some(session) = initial
        .state
        .session_id
        .clone()
        .filter(|sid| state.voice.owns_session(sid))
    else {
        let _ = sender.send(WsMessage::Close(None)).await;
        return;
    };
    let (direct_tx, mut direct_rx) = tokio::sync::mpsc::channel::<WsMessage>(64);

    // Attempt to connect real outbound cloud Realtime WS bridge when configured
    let (up_tx, mut up_rx) = tokio::sync::mpsc::channel::<UpstreamVoiceOut>(64);
    let mut cfg_now = state.voice.load_config(&state.db);
    if !cfg_now.enabled
        || cfg_now.provider != initial.config.provider
        || !state.voice.owns_session(&session)
    {
        return;
    }
    if let Some(speaker) = initial.state.active_speaker {
        // Reconnecting a socket must not cut an existing realtime call over to
        // the saved speaker for the next call.
        cfg_now.speaker = speaker;
    }
    let mut upstream: Option<RealtimeUpstreamBridge> =
        if state.voice.accepts_audio(&session) && cfg_now.provider != "local_whisper_piper" {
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

    let desktop = voice_coordinator::Desktop::default();
    let (tool_tx, tool_rx) = tokio::sync::mpsc::channel(8);
    let coordinator = cfg_now.workspace_coordinator;
    let tool_task = upstream.clone().filter(|_| coordinator).map(|bridge| {
        tokio::spawn(voice_coordinator::serve(
            state.clone(),
            session.clone(),
            bridge,
            direct_tx.clone(),
            desktop.clone(),
            tool_rx,
        ))
    });
    let state_up = state.clone();
    let upstream_session = session.clone();
    let direct_up_tx = direct_tx.clone();
    let up_forward_task = tokio::spawn(async move {
        while let Some(ev) = up_rx.recv().await {
            if !state_up.voice.accepts_audio(&upstream_session) {
                break;
            }
            match ev {
                UpstreamVoiceOut::Tools(calls) => {
                    if coordinator && tool_tx.try_send(calls).is_err() {
                        let _=direct_up_tx.send(WsMessage::Text(json!({"type":"voice.error","message":"Too many workspace requests. Check progress before retrying."}).to_string().into())).await;
                    }
                }
                UpstreamVoiceOut::AudioPcm(pcm) => {
                    let _ = direct_up_tx.send(WsMessage::Binary(pcm.into())).await;
                }
                UpstreamVoiceOut::Transcript(text) => {
                    let action = if coordinator {
                        Ok(None)
                    } else {
                        vectocode_core::voice::realtime_request(
                            &state_up.db,
                            &upstream_session,
                            &text,
                        )
                    };
                    let mut payload = match action {
                        Ok(Some(req)) => match state_up
                            .voice
                            .dispatch_intent(&state_up.db, &state_up.settings, &state_up.vault, req)
                            .await
                        {
                            Ok(rep) => {
                                let mut value = json!(rep);
                                value["type"] = json!("voice.dispatch");
                                value
                            }
                            Err(error) => {
                                json!({"type":"voice.error", "message":state_up.vault.masker().mask(&error.to_string())})
                            }
                        },
                        Ok(None) => {
                            let Some((id, at)) = state_up.voice.record_realtime_turn(
                                &state_up.db,
                                &state_up.vault,
                                "user",
                                &text,
                                &upstream_session,
                            ) else {
                                continue;
                            };
                            json!({"type":"voice.transcript", "text":text, "turnId":id, "createdAt":at})
                        }
                        Err(_) => {
                            json!({"type":"voice.error","message":"Could not validate the workspace target."})
                        }
                    };
                    payload["sessionId"] = json!(upstream_session);
                    let _ = direct_up_tx
                        .send(WsMessage::Text(payload.to_string().into()))
                        .await;
                }
                UpstreamVoiceOut::ReplyText(text) => {
                    let Some((id, at)) = state_up.voice.record_realtime_turn(
                        &state_up.db,
                        &state_up.vault,
                        "assistant",
                        &text,
                        &upstream_session,
                    ) else {
                        continue;
                    };
                    let _ = direct_up_tx.send(WsMessage::Text(json!({
                        "type":"voice.reply", "action":"realtime_reply", "text":text,
                        "sessionId":upstream_session, "threadId":null,"turnId":id,"createdAt":at,
                    }).to_string().into())).await;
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

    let tts_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let voice_gen = tts_gen.clone();
    let voice_server = state.clone();
    let browser_tx = direct_tx.clone();
    let local_audio = initial.config.provider == "local_whisper_piper" && initial.state.active;
    let send_session = session.clone();
    let mut send_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(v) => {
                        if !voice_server.voice.owns_session(&send_session) {
                            let _=sender.send(WsMessage::Close(None)).await;
                            break;
                        }
                        if v["sessionId"].as_str().is_some_and(|sid|sid!=send_session){continue;}
                        if !voice_server.voice.accepts_audio(&send_session){continue;}
                        if v["type"]=="voice.state" && v["sessionState"]=="interrupted" {
                            voice_gen.fetch_add(1,std::sync::atomic::Ordering::SeqCst);
                        }
                        if v["type"] == "voice.tts_audio" && local_audio {
                            if v["sessionId"].as_str() == Some(&send_session)
                                && let Some(text) = v["text"].as_str()
                            {
                                queue_local_voice_reply(voice_server.clone(), browser_tx.clone(), voice_gen.clone(),send_session.clone(), text.into());
                            }
                            continue;
                        }
                        if sender.send(WsMessage::Text(v.to_string().into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
                direct = direct_rx.recv() => match direct {
                    Some(msg) => {
                        if !voice_server.voice.owns_session(&send_session){break;}
                        if !voice_server.voice.accepts_audio(&send_session) && !matches!(&msg,WsMessage::Text(s) if s.contains("\"voice.review_note\"")) {continue;}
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
    loop {
        let Some(Ok(msg)) = tokio::select!(
            frame=receiver.next()=>frame,
            _=&mut send_task=>None,
        ) else {
            break;
        };
        if !state.voice.owns_session(&session) {
            break;
        }
        match msg {
            WsMessage::Binary(bin) => {
                if !state.voice.accepts_audio(&session) {
                    continue;
                }
                if let Some(ref up) = upstream {
                    up.append_pcm(bin.to_vec(), pcm_sample_rate).await;
                } else if local_audio && pcm_buf.len() + bin.len() <= 4 * 1024 * 1024 {
                    pcm_buf.extend_from_slice(&bin);
                } else if local_audio {
                    let _=direct_tx.send(WsMessage::Text(json!({"type":"voice.error","message":"That recording is too long. Try a shorter request."}).to_string().into())).await;
                    break;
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
                    Some(
                        action @ ("review_note_start" | "review_note_end" | "review_note_cancel"),
                    ) => {
                        let id = v["requestId"].as_str().unwrap_or_default();
                        let phase = if v["sessionId"] == session {
                            state
                                .voice
                                .review_note(&session, id, action)
                                .unwrap_or("error")
                        } else {
                            "error"
                        };
                        if phase == "ready" {
                            pcm_buf.clear();
                            tts_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                            // A provider can deliver a delayed transcript after interruption.
                            // End the old bridge and create a fresh one only on reconnection.
                            if let Some(handle) = &tool_task {
                                handle.abort();
                            }
                            up_forward_task.abort();
                            if let Some(up) = upstream.take() {
                                up.close().await;
                            }
                        }
                        let _=direct_tx.send(WsMessage::Text(json!({"type":"voice.review_note",
                            "sessionId":session,"requestId":id.chars().take(96).collect::<String>(),"phase":phase})
                            .to_string().into())).await;
                    }
                    _ if !state.voice.accepts_audio(&session) => continue,
                    Some("workspace_result") if coordinator && v["sessionId"] == session => {
                        if let Some(id) = v["requestId"].as_str() {
                            desktop.deliver(id, v["result"].clone());
                        }
                    }
                    Some("ping") => {
                        let _ = direct_tx
                            .send(WsMessage::Text(
                                json!({ "type": "pong" }).to_string().into(),
                            ))
                            .await;
                    }
                    Some("audio_pcm") => {
                        if let Some(sr) = v["sampleRate"].as_u64() {
                            pcm_sample_rate = (sr as u32).clamp(8_000, 48_000);
                        }
                        if let Some(b64) = v["dataBase64"].as_str()
                            && let Ok(bytes) = B64.decode(b64.trim())
                        {
                            if let Some(ref up) = upstream {
                                up.append_pcm(bytes, pcm_sample_rate).await;
                            } else if local_audio && pcm_buf.len() + bytes.len() <= 4 * 1024 * 1024
                            {
                                pcm_buf.extend_from_slice(&bytes);
                            } else if local_audio {
                                let _=direct_tx.send(WsMessage::Text(json!({"type":"voice.error","message":"That recording is too long. Try a shorter request."}).to_string().into())).await;
                                break;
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
                            let Some(mut req) = socket_request(&state, &session, &v) else {
                                let _=direct_tx.send(WsMessage::Text(json!({"type":"voice.error","message":"The voice destination changed. Return to its original chat."}).to_string().into())).await;
                                continue;
                            };
                            let session_c = session.clone();
                            tokio::spawn(async move {
                                let cfg = state_c.voice.load_config(&state_c.db);
                                let masker = state_c.vault.masker();
                                if !state_c.voice.accepts_audio(&session_c)
                                    || cfg.provider != "local_whisper_piper"
                                    || !cfg.enabled
                                {
                                    return;
                                }
                                match cfg
                                    .transcribe_local(&state_c.db.data_dir, wav, &masker)
                                    .await
                                {
                                    Ok(transcript) if !transcript.trim().is_empty() => {
                                        if !state_c.voice.accepts_audio(&session_c)
                                            || gen_c.load(std::sync::atomic::Ordering::SeqCst)
                                                != my_gen
                                        {
                                            return;
                                        }
                                        req.transcript = transcript;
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
                        if local_audio {
                            queue_local_voice_reply(
                                state.clone(),
                                direct_tx.clone(),
                                tts_gen.clone(),
                                session.clone(),
                                snap.spoken_summary,
                            );
                        } else {
                            let _ = direct_tx.send(WsMessage::Text(json!({
                                "type":"voice.tts_audio", "mode":"browser", "text":snap.spoken_summary,
                                "mime":"audio/wav", "audioBase64":null
                            }).to_string().into())).await;
                        }
                    }
                    Some("audio_transcript") => {
                        if v["interim"] == true || v["final"] == false {
                            continue;
                        }
                        let Some(mut req) = socket_request(&state, &session, &v) else {
                            let _=direct_tx.send(WsMessage::Text(json!({"type":"voice.error","message":"The voice destination changed. Return to its original chat."}).to_string().into())).await;
                            continue;
                        };
                        req.transcript = v["text"].as_str().unwrap_or_default().into();
                        let state_c = state.clone();
                        let tx_c = direct_tx.clone();
                        tokio::spawn(async move {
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
    tts_gen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Some(up) = upstream {
        up.close().await;
    }
    if let Some(handle) = tool_task {
        handle.abort();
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TranscribeReq {
    wav_base64: String,
    #[serde(default)]
    local_only: bool,
    #[serde(default)]
    allow_cloud: bool,
    #[serde(default)]
    built_in: bool,
}

#[derive(Deserialize)]
struct VoiceSource {
    engine: Option<String>,
}

async fn post_voice_transcribe(
    State(state): State<Arc<AppState>>,
    Query(source): Query<VoiceSource>,
    Json(req): Json<TranscribeReq>,
) -> ApiResult {
    let bytes = B64
        .decode(req.wav_base64.trim())
        .map_err(|_| ApiError::bad_request("invalid_audio", "Invalid audio recording."))?;
    if bytes.len() <= 44 || bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(ApiError::bad_request(
            "invalid_audio",
            "Record a valid WAV clip before transcribing.",
        ));
    }
    let mut cfg = state.voice.load_config(&state.db);
    let explicit = source.engine.is_some() || req.built_in;
    match source.engine.as_deref() {
        Some("whisper" | "built_in") => cfg.local_voice_source = "built_in".into(),
        Some("http" | "local") if !req.built_in => cfg.local_voice_source = "http".into(),
        None if req.built_in => cfg.local_voice_source = "built_in".into(),
        None => {}
        _ => {
            return Err(ApiError::bad_request(
                "speech_source",
                "Choose one speech engine.",
            ));
        }
    }
    let text = if explicit
        || req.local_only
        || !req.allow_cloud
        || cfg.local_only_dictation
        || cfg.provider == "local_whisper_piper"
    {
        cfg.transcribe_local(&state.db.data_dir, bytes, &state.vault.masker())
            .await
    } else {
        transcribe_wav(&state.db, &state.vault, bytes).await
    }
    .map_err(|msg| {
        ApiError::service_unavailable("stt_unavailable", state.vault.masker().mask(&msg))
    })?;
    Ok(Json(json!({ "text": text })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SynthesizeReq {
    text: String,
    engine: Option<String>,
    #[serde(default)]
    built_in: bool,
}

async fn post_voice_synthesize(
    State(state): State<Arc<AppState>>,
    Json(req): Json<SynthesizeReq>,
) -> ApiResult {
    let mut cfg = state.voice.load_config(&state.db);
    match req.engine.as_deref() {
        Some("built_in") => cfg.local_voice_source = "built_in".into(),
        Some("http") if !req.built_in => cfg.local_voice_source = "http".into(),
        None if req.built_in => cfg.local_voice_source = "built_in".into(),
        None => {}
        _ => {
            return Err(ApiError::bad_request(
                "speech_source",
                "Choose one local speaker.",
            ));
        }
    }
    let text = state.vault.masker().mask(req.text.trim());
    if text.is_empty() || text.chars().count() > 1200 {
        return Err(ApiError::bad_request(
            "speech_text",
            "Use between one and 1,200 characters for local playback.",
        ));
    }
    let pcm = cfg
        .speak_local(&state.db.data_dir, &text)
        .await
        .map_err(|msg| {
            ApiError::service_unavailable("local_speaker", state.vault.masker().mask(&msg))
        })?;
    Ok(Json(json!({
        "engine": cfg.local_tts_engine,
        "speaker": cfg.local_speaker(),
        "wavBase64": B64.encode(pcm16_to_wav(&pcm, 24_000))
    })))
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

fn require_companion_auth(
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

async fn get_companion_overview(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> ApiResult {
    require_companion_auth(&state, &headers, true)?;
    let overview = build_companion_overview(&state.db, &state.vault).await?;
    Ok(Json(serde_json::to_value(overview).unwrap_or_default()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompanionTriageActionReq {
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

async fn post_companion_triage_action(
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
struct CompanionSteerReq {
    thread_id: String,
    content: String,
}

async fn post_companion_steer(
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
    let cwd = match execution_dir(
        &state.db.data_dir,
        project_id.as_deref(),
        root.as_deref(),
        worktree.as_deref(),
    ) {
        Ok(dir) => dir,
        Err(error) => {
            let _ = socket
                .send(WsMessage::Text(
                    json!({ "type": "error", "message": error.to_string() })
                        .to_string()
                        .into(),
                ))
                .await;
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
            let _ = socket
                .send(WsMessage::Text(
                    json!({ "type": "error", "message": err })
                        .to_string()
                        .into(),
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

async fn ws_events(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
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
                Value::String(format!(
                    "{origin}/api/github/launch?state={}",
                    pct_enc_query(&st)
                )),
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
        Err(why) => {
            Redirect::to(&format!("/?github=error&why={}", pct_enc_query(&why))).into_response()
        }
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
    github::disconnect(&state.db, &state.vault).map_err(ApiError::internal)?;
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

async fn get_project_github(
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
struct CreateGithubRepoReq {
    name: Option<String>,
    worktree: Option<String>,
    branch: Option<String>,
}

async fn post_project_github_create_repo(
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
struct GithubCheckout {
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

async fn post_project_github_push(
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

async fn post_project_github_latest(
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

async fn post_project_github_pr(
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
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}

// =========================================================================
// 11b. Live Chromium Browser (CDP Screencast & Computer Use)
// =========================================================================

async fn get_browser_live_status(State(state): State<Arc<AppState>>) -> Json<Value> {
    let st = state.live_browser.status().await;
    Json(serde_json::to_value(st).unwrap_or_else(|_| json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct BrowserTabReq {
    action: String,
    id: String,
    active_tab: String,
}
async fn post_browser_tab(
    State(state): State<Arc<AppState>>,
    Json(req): Json<BrowserTabReq>,
) -> ApiResult {
    let result = state
        .live_browser
        .change_tab(&req.action, &req.id, &req.active_tab)
        .await?;
    Ok(Json(json!(result)))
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
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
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
    Ok(Json(
        serde_json::to_value(res).unwrap_or_else(|_| json!({})),
    ))
}

async fn ws_browser(ws: WebSocketUpgrade, State(state): State<Arc<AppState>>) -> Response {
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
    if id == "mcp_builtin" {
        vectocode_core::connector_grants::forget(&state.db, "global", None, "vectocode-tools")
            .map_err(ApiError::internal)?;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn spawn_test_server() -> (PathBuf, Arc<AppState>, String, tokio::task::JoinHandle<()>) {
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
    async fn connector_access_roundtrip_respects_chat_model_plan_and_fingerprint() {
        let (dir, _state, base, server_handle) = spawn_test_server().await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let access = format!("{base}/api/extensions/access");
        let custom = format!("{access}/custom");
        let body = json!({
            "name":"Blender", "scope":"global",
            "config":{"command":"fixture-inert","args":["never-run"]}
        });
        let created: Value = client
            .post(&custom)
            .json(&body)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(created["id"], "global:Blender");
        assert_eq!(
            client
                .post(&custom)
                .json(&body)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let target = format!("{access}?model=codex:fixture");
        let first: Value = client
            .get(&target)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let entry = &first["entries"][0];
        assert_eq!(entry["state"], "blocked");
        assert!(!first.to_string().contains("never-run"));
        let change = json!({
            "id":created["id"], "scope":"global", "mode":"selected",
            "models":["codex:fixture"], "fingerprint":entry["fingerprint"]
        });
        client
            .put(&access)
            .json(&change)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let preview: Value = client
            .get(&target)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(preview["entries"][0]["state"], "allowed");
        for (shield, expected) in [("Balanced", "allowed"), ("Plan", "blocked")] {
            let thread: Value = client
                .post(format!("{base}/api/threads"))
                .json(&json!({"model":"codex:fixture","shieldMode":shield}))
                .send()
                .await
                .unwrap()
                .error_for_status()
                .unwrap()
                .json()
                .await
                .unwrap();
            let id = thread["thread"]["id"].as_str().unwrap();
            let url = format!("{access}?thread_id={id}&model=agy:another&provider=agy");
            let result: Value = client.get(&url).send().await.unwrap().json().await.unwrap();
            assert_eq!(result["provider"], "codex");
            assert_eq!(result["entries"][0]["state"], expected);
            assert_eq!(
                client
                    .get(format!("{url}&project_id=mismatch"))
                    .send()
                    .await
                    .unwrap()
                    .status(),
                StatusCode::BAD_REQUEST
            );
        }
        let remove = format!("{custom}?id=global:Blender&fingerprint=");
        assert_eq!(
            client
                .delete(format!("{remove}stale"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::BAD_REQUEST
        );
        let fingerprint = entry["fingerprint"].as_str().unwrap();
        client
            .delete(format!("{remove}{fingerprint}"))
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap();
        let empty: Value = client
            .get(&target)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(empty["entries"], json!([]));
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
        std::fs::write(
            ui_dir.join("index.html"),
            "<!doctype html><title>VectoCode</title>",
        )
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
        let index_res = client.get(format!("{base}/")).send().await.expect("GET /");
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
