mod agent_commands;
mod connector_access;
mod documents;
mod fleet;
mod frame_input;
mod legacy_chat;
mod project_checks;
mod reply;
mod review_board;
mod routes;
mod schedule_sessions;
mod verification;
mod voice_coordinator;
mod voice_packs;

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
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
use vectocode_core::adapters::{
    detect_local_endpoints, is_test_adapter_mode, list_providers, model_context_window, run_doctor,
};
use vectocode_core::browser::{
    BrowserActionReq, BrowserError, BrowserWsEvent, LiveBrowserManager, StartBrowserReq,
};
use vectocode_core::commands::{
    CommandContext, context, delete_queued_steer, execute_command, list_commands,
    list_queued_steers, queue_steer_message, queue_steer_message_with_mode, resolve_mentions,
    run_compaction,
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
    HeavyBuildLimiter, HiveRunParams, HiveWorkerSpec, OrchError, PreviewServerManager, RunHandoff,
    RunRegistry, RunUserMessage, SteerClaimGuard, ThreadRunParams, acquire_lease,
    apply_pending_desktop_triage_action, apply_pending_triage_action, cancel_thread_run,
    claim_queued_steer, create_hive_post, infer_provider_for_model, list_hive_posts, list_leases,
    list_thread_runs, release_lease, reviewable_triage_items, spawn_thread_run, start_hive_run,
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

pub use routes::static_ui::resolve_ui_dist_dir;
use routes::{
    companion::*, extensions::*, preview::*, projects::*, settings::*, static_ui::*, steer::*,
    threads::*, triage::*, voice::*,
};

pub type DesktopConsent = Arc<dyn Fn(String, tokio::sync::oneshot::Sender<bool>) + Send + Sync>;

#[derive(Clone)]
pub struct AppState {
    pub computer_consent: Arc<std::sync::OnceLock<DesktopConsent>>,
    pub(crate) computer_prompt: Arc<tokio::sync::Mutex<()>>,
    pub(crate) fleet: Arc<vectocode_core::fleet::Manager>,
    pub(crate) schedule_sessions: schedule_sessions::Sessions,
    pub db: Db,
    pub settings: SettingsStore,
    pub vault: SecretVault,
    pub limiter: HeavyBuildLimiter,
    pub run_registry: RunRegistry,
    pub voice: VoiceEngine,
    pub keep_awake: KeepAwakeController,
    pub live_browser: Arc<LiveBrowserManager>,
    pub preview_servers: Arc<PreviewServerManager>,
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
        if let Err(err) = passwords::sync_masker(&vault, &data_dir) {
            tracing::warn!(error = %err, "failed to sync password vault secrets into masker");
        }
        let live_browser = Arc::new(LiveBrowserManager::new(data_dir));
        let preview_servers = Arc::new(PreviewServerManager::new());
        let limiter = HeavyBuildLimiter::new();
        let run_registry = RunRegistry::open(&db).map_err(|error| error.to_string())?;
        let keep_awake = KeepAwakeController::new();
        let resolved = settings.resolve(None, None);
        if resolved.effective["keepAwake"].as_bool().unwrap_or(false) {
            let _ka = keep_awake.set_enabled(true);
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
            preview_servers,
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

    pub fn shutdown(&self) {
        self.preview_servers.stop_all();
        vectocode_core::voice::shutdown_readers();
        let _ka = self.keep_awake.set_enabled(false);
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
    pub(crate) status: StatusCode,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl ApiError {
    pub(crate) fn bad_request(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: msg.into(),
        }
    }

    pub(crate) fn forbidden(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code,
            message: msg.into(),
        }
    }

    pub(crate) fn not_found(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: msg.into(),
        }
    }

    pub(crate) fn conflict(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: msg.into(),
        }
    }

    pub(crate) fn service_unavailable(code: &'static str, msg: impl Into<String>) -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            code,
            message: msg.into(),
        }
    }

    pub(crate) fn internal(msg: impl Into<String>) -> Self {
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

pub(crate) type ApiResult<T = Json<Value>> = Result<T, ApiError>;

pub(crate) fn ts_to_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

pub fn build_router(state: Arc<AppState>) -> Router {
    #[cfg(not(test))]
    vectocode_core::quota::spawn_startup_quota_probe(state.db.clone(), state.events_tx.clone());

    let api = Router::new()
        .merge(fleet::router())
        .merge(verification::router())
        .merge(review_board::router())
        .merge(routes::preview::preview_servers_router())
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
        .route(
            "/api/threads/{id}/steer/{steer_id}",
            delete(delete_thread_steer),
        )
        .route("/api/threads/{id}/compact", post(post_thread_compact))
        .route("/api/threads/{id}/context", get(get_thread_context))
        .route("/api/threads/{id}/fork", post(post_fork_thread))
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
        .route("/api/browser/live/resize", post(post_browser_live_resize))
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
        .route("/api/system/reveal-folder", post(post_system_reveal_folder))
        .route("/api/ssh/hosts", get(get_ssh_hosts))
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

    attach_ui_fallback(api, &state.ui_dist_dir)
}
