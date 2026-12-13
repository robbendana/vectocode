mod coordinator;
pub use coordinator::WorkspaceCall;
mod local;
pub mod packs;
mod wireframe;
mod workspace;
pub use workspace::{WorkspaceVoiceControl, realtime_request, session_request};

use crate::adapters::{
    is_safe_local_endpoint_url, is_test_adapter_mode, kill_process_tree_by_pid_async,
};
use crate::db::{Db, now_ms};
use crate::orchestrator::{
    RunRegistry, TriageItem, apply_pending_triage_action, cancel_thread_run, create_triage_item,
    infer_provider_for_model, list_triage_items,
};
use crate::quota::{PlanQuota, QuotaSnapshot, fetch_quota_snapshot};
use crate::settings::SettingsStore;
use crate::vault::{SecretMasker, SecretVault};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use chrono::{DateTime, Utc};
use futures_util::{SinkExt, StreamExt};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message as TungMsg;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[derive(Debug, Error)]
pub enum VoiceError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    SsrfBlocked(String),
    #[error("db error: {0}")]
    Db(#[from] crate::db::DbError),
}

pub type VoiceResult<T> = Result<T, VoiceError>;

async fn is_loopback_tcp_listening(raw_url: &str) -> bool {
    let Ok(u) = url::Url::parse(raw_url) else {
        return false;
    };
    if !local::valid_url(raw_url) {
        return false;
    }
    let Some(port) = u.port_or_known_default() else {
        return false;
    };
    let ips = match u.host_str() {
        Some("localhost") => vec![
            std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            std::net::IpAddr::V6(std::net::Ipv6Addr::LOCALHOST),
        ],
        Some(h) => match h.trim_matches(['[', ']']).parse::<std::net::IpAddr>() {
            Ok(ip) if ip.is_loopback() => vec![ip],
            _ => return false,
        },
        None => return false,
    };
    for ip in ips {
        let addr = std::net::SocketAddr::new(ip, port);
        if matches!(
            tokio::time::timeout(
                Duration::from_millis(35),
                tokio::net::TcpStream::connect(addr)
            )
            .await,
            Ok(Ok(_))
        ) {
            return true;
        }
    }
    false
}

fn ts_to_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeychainVoiceFlags {
    pub gemini_live: bool,
    pub openai_realtime: bool,
    pub xai_realtime: bool,
    pub local_whisper_piper: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PersistedVoiceConfig {
    pub enabled: bool,
    pub provider: String,
    pub duplex: bool,
    pub workspace_coordinator: bool,
    pub speaker: String,
    pub speed: f64,
    pub local_whisper_url: String,
    pub local_piper_url: String,
    pub local_voice_source: String,
    pub local_tts_engine: String,
    pub local_kokoro_url: String,
    pub local_pack_speaker: String,
    pub local_kokoro_speaker: String,
    pub local_piper_speaker: String,
    pub local_only_dictation: bool,
    pub read_replies_after_dictation: bool,
}

impl Default for PersistedVoiceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "local_whisper_piper".to_string(),
            duplex: true,
            workspace_coordinator: false,
            speaker: "af_heart".to_string(),
            speed: 1.0,
            local_whisper_url: "http://127.0.0.1:8178".to_string(),
            local_piper_url: "http://127.0.0.1:5000".to_string(),
            local_voice_source: "built_in".into(),
            local_tts_engine: "kokoro".into(),
            local_kokoro_url: "http://127.0.0.1:8880".into(),
            local_pack_speaker: "af_heart".into(),
            local_kokoro_speaker: "af_heart".into(),
            local_piper_speaker: "en_US-lessac-medium".into(),
            local_only_dictation: true,
            read_replies_after_dictation: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceConfigView {
    pub enabled: bool,
    pub provider: String,
    pub duplex: bool,
    pub workspace_coordinator: bool,
    pub speaker: String,
    pub speed: f64,
    pub local_whisper_url: String,
    pub local_piper_url: String,
    pub local_voice_source: String,
    pub local_tts_engine: String,
    pub local_kokoro_url: String,
    pub local_pack_speaker: String,
    pub local_kokoro_speaker: String,
    pub local_piper_speaker: String,
    pub local_only_dictation: bool,
    pub read_replies_after_dictation: bool,
    pub local_whisper_ready: bool,
    pub local_piper_ready: bool,
    pub local_kokoro_ready: bool,
    pub local_kitten_ready: bool,
    pub keychain_configured: KeychainVoiceFlags,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceRuntimeState {
    #[serde(skip)]
    note_request: Option<String>,
    // Only this turn may resume playback and update the live session.
    #[serde(skip)]
    pending_reply: Option<String>,
    pub active: bool,
    /// Current provider voice. A new realtime speaker is saved for the next call.
    #[serde(default)]
    pub active_speaker: Option<String>,
    pub session_id: Option<String>,
    pub session_state: String,
    pub active_project_id: Option<String>,
    pub last_transcript: String,
    pub last_reply: String,
    pub barge_in_count: u64,
    pub updated_at: String,
}

impl Default for VoiceRuntimeState {
    fn default() -> Self {
        Self {
            active: false,
            active_speaker: None,
            note_request: None,
            pending_reply: None,
            session_id: None,
            session_state: "idle".to_string(),
            active_project_id: None,
            last_transcript: String::new(),
            last_reply: String::new(),
            barge_in_count: 0,
            updated_at: Utc::now().to_rfc3339(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceBridgeInfo {
    pub transport: String,
    pub ready: bool,
    pub sample_rate: u32,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceOption {
    pub id: String,
    pub name: String,
    pub gender: String,
    pub language_code: String,
    pub accent: String,
    pub style: String,
    pub classic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceCatalogResponse {
    pub provider: String,
    pub model: String,
    pub source: String,
    pub voices: Vec<VoiceOption>,
    pub languages: Vec<String>,
}

const GEMINI_CLASSIC_VOICES: &[(&str, &str, &str)] = &[
    ("Achernar", "female", "Soft, calm, soothing"),
    ("Achird", "male", "Friendly, approachable, warm"),
    ("Algenib", "male", "Gravelly, grounded"),
    ("Algieba", "male", "Smooth, relaxed, polished"),
    ("Alnilam", "male", "Firm, direct, commanding"),
    ("Aoede", "female", "Breezy, light, relaxed"),
    ("Autonoe", "female", "Bright, positive, enthusiastic"),
    ("Callirrhoe", "female", "Easy-going, relaxed, casual"),
    ("Charon", "male", "Informative, steady"),
    ("Despina", "female", "Smooth, mellow, polished"),
    ("Enceladus", "male", "Breathy, intimate, soft-spoken"),
    ("Erinome", "female", "Clear, articulate, precise"),
    ("Fenrir", "male", "Excitable, high-energy"),
    ("Gacrux", "female", "Mature, authoritative"),
    ("Iapetus", "male", "Clear, crisp, articulate"),
    ("Kore", "female", "Firm, direct, authoritative"),
    ("Laomedeia", "female", "Upbeat, energetic, positive"),
    ("Leda", "female", "Youthful, vibrant, energetic"),
    ("Orus", "male", "Firm, serious, no-nonsense"),
    ("Puck", "male", "Upbeat, energetic, cheerful"),
    ("Pulcherrima", "neutral", "Forward, confident, direct"),
    ("Rasalgethi", "male", "Informative, measured"),
    ("Sadachbia", "male", "Lively, animated, engaging"),
    ("Sadaltager", "male", "Knowledgeable, steady"),
    ("Schedar", "male", "Even, balanced, steady"),
    ("Sulafat", "female", "Warm, inviting, comforting"),
    ("Umbriel", "male", "Easy-going, laid-back, casual"),
    ("Vindemiatrix", "female", "Gentle, mild, calming"),
    ("Zephyr", "female", "Bright, positive, forward-looking"),
    ("Zubenelgenubi", "male", "Casual, conversational, laid-back"),
];

const OPENAI_REALTIME_VOICES: &[(&str, &str, &str)] = &[
    ("alloy", "neutral", "Balanced, natural"),
    ("ash", "male", "Warm, grounded"),
    ("ballad", "male", "Expressive, storytelling"),
    ("coral", "female", "Warm, conversational"),
    ("echo", "male", "Smooth, articulate"),
    ("sage", "female", "Calm, thoughtful"),
    ("shimmer", "female", "Bright, clear"),
    ("verse", "male", "Dynamic, versatile"),
    ("marin", "female", "Warm, friendly"),
    ("cedar", "male", "Steady, clear"),
];

const XAI_REALTIME_VOICES: &[(&str, &str, &str)] = &[
    ("eve", "female", "Natural, expressive"),
    ("ara", "female", "Warm, bright"),
    ("rex", "male", "Clear, confident"),
    ("sal", "neutral", "Smooth, even"),
    ("leo", "male", "Direct, conversational"),
];

const LOCAL_PIPER_VOICES: &[(&str, &str, &str, &str)] = &[
    ("en_US-amy-medium", "Amy (English US)", "female", "en-US"),
    ("en_US-ryan-medium", "Ryan (English US)", "male", "en-US"),
    (
        "es_ES-davefx-medium",
        "Davefx (Spanish Spain)",
        "male",
        "es-ES",
    ),
    (
        "es_MX-claude-high",
        "Claude (Spanish Mexico)",
        "female",
        "es-MX",
    ),
];

pub fn gemini_live_model() -> String {
    std::env::var("VECTOCODE_GEMINI_LIVE_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "models/gemini-4-live".to_string())
}

pub fn gemini_thinking_config(model: &str) -> Value {
    if model.to_ascii_lowercase().contains("gemini-2.5") {
        json!({ "thinkingBudget": 0 })
    } else {
        json!({ "thinkingLevel": "MINIMAL" })
    }
}

fn builtin_gemini_classic_voices() -> Vec<VoiceOption> {
    GEMINI_CLASSIC_VOICES
        .iter()
        .map(|(name, gender, style)| VoiceOption {
            id: (*name).to_string(),
            name: (*name).to_string(),
            gender: (*gender).to_string(),
            language_code: "en-US".to_string(),
            accent: "General American".to_string(),
            style: (*style).to_string(),
            classic: true,
        })
        .collect()
}

fn summarize_voice_style(description: &str, persona: &str) -> String {
    let desc = description.trim();
    let short_desc = if let Some(idx) = desc.find(". Recommended") {
        desc[..idx].trim()
    } else if let Some(idx) = desc.find(". ") {
        desc[..idx].trim()
    } else {
        desc.trim_end_matches('.')
    };
    let clean = if short_desc.is_empty() {
        persona.trim()
    } else {
        short_desc
    };
    if clean.chars().count() > 64 {
        let truncated: String = clean.chars().take(61).collect();
        format!("{}...", truncated.trim_end())
    } else {
        clean.to_string()
    }
}

fn language_sort_key(code: &str) -> (u8, String) {
    let rank = match code {
        "en-US" => 0,
        "es-419" => 1,
        "es-MX" => 2,
        "es-ES" => 3,
        "en-GB" => 4,
        "en-AU" => 5,
        "en-CA" => 6,
        _ if code.starts_with("es") => 7,
        _ if code.starts_with("en") => 8,
        _ => 9,
    };
    (rank, code.to_ascii_lowercase())
}

fn collect_voice_languages(voices: &[VoiceOption]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut langs = Vec::new();
    for v in voices {
        let code = v.language_code.trim();
        if !code.is_empty() && seen.insert(code.to_string()) {
            langs.push(code.to_string());
        }
    }
    langs.sort_by_key(|c| language_sort_key(c));
    langs
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTurn {
    #[serde(default)]
    pub turn_id: Option<String>,
    pub role: String,
    pub text: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTranscriptCard {
    pub session_id: String,
    pub started_at: String,
    pub ended_at: String,
    pub duration_sec: i64,
    pub summary_title: String,
    pub bullets: Vec<String>,
    pub turns: Vec<VoiceTurn>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatusResponse {
    pub config: VoiceConfigView,
    pub state: VoiceRuntimeState,
    pub bridge: VoiceBridgeInfo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transcript_card: Option<VoiceTranscriptCard>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatchVoiceConfig {
    pub session_id: Option<String>,
    pub expected_provider: Option<String>,
    pub enabled: Option<bool>,
    pub provider: Option<String>,
    pub duplex: Option<bool>,
    pub workspace_coordinator: Option<bool>,
    pub speaker: Option<String>,
    pub speed: Option<f64>,
    pub local_whisper_url: Option<String>,
    pub local_piper_url: Option<String>,
    pub local_voice_source: Option<String>,
    pub local_tts_engine: Option<String>,
    pub local_kokoro_url: Option<String>,
    pub local_pack_speaker: Option<String>,
    pub local_kokoro_speaker: Option<String>,
    pub local_piper_speaker: Option<String>,
    pub local_only_dictation: Option<bool>,
    pub read_replies_after_dictation: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectVoiceSummary {
    pub id: String,
    pub name: String,
    pub active_threads: usize,
    pub needs_ok_count: usize,
    pub active_workers_count: usize,
    pub ready_to_ship_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSnapshot {
    pub projects: Vec<ProjectVoiceSummary>,
    pub needs_ok_count: usize,
    pub active_workers_count: usize,
    pub ready_to_ship_count: usize,
    pub quotas: QuotaSnapshot,
    pub spoken_summary: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceTurnTarget {
    pub session_id: String,
    pub worktree: String,
    pub model: String,
    pub effort: String,
    pub shield_mode: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDispatchRequest {
    /// Present on every turn from the live workbench. Legacy direct text
    /// dispatch has no session and still needs explicit scoped approval IDs.
    pub target: Option<VoiceTurnTarget>,
    pub review_token: Option<String>,
    pub triage_item_id: Option<String>,
    pub project_id: Option<String>,
    pub thread_id: Option<String>,
    pub transcript: String,
    pub gear: Option<String>,
    #[serde(default = "default_true_flag")]
    pub require_confirm_on_external: bool,
}

fn default_true_flag() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDispatchResponse {
    #[serde(default)]
    pub transcript: String,
    #[serde(default)]
    pub user_turn_id: String,
    #[serde(default)]
    pub user_created_at: String,
    #[serde(default)]
    pub reply_turn_id: String,
    #[serde(default)]
    pub reply_created_at: String,
    pub action: String,
    pub spoken_response: String,
    pub thread_id: Option<String>,
    pub triage_item: Option<TriageItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_action: Option<Value>,
    #[serde(default)]
    pub steered: bool,
}

type CatalogCache = Arc<Mutex<Option<(std::time::Instant, Vec<VoiceOption>)>>>;
type StoredTranscript = (String, i64, Option<i64>, i64, String, String, String);

#[derive(Clone)]
pub struct VoiceEngine {
    workspace: Arc<Mutex<workspace::Desk>>,
    run_registry: RunRegistry,
    run_events: broadcast::Sender<Value>,
    state: Arc<Mutex<VoiceRuntimeState>>,
    ws_tx: broadcast::Sender<Value>,
    gemini_voices_cache: CatalogCache,
}

impl Default for VoiceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine {
    pub fn new() -> Self {
        Self::with_runs(RunRegistry::new(), broadcast::channel(16).0)
    }

    pub fn with_runs(run_registry: RunRegistry, run_events: broadcast::Sender<Value>) -> Self {
        let (ws_tx, _) = broadcast::channel(256);
        Self {
            workspace: Arc::new(Mutex::new(workspace::Desk::default())),
            run_registry,
            run_events,
            state: Arc::new(Mutex::new(VoiceRuntimeState::default())),
            ws_tx,
            gemini_voices_cache: Arc::new(Mutex::new(None)),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.ws_tx.subscribe()
    }

    pub fn emit(&self, event: Value) {
        let _ = self.ws_tx.send(event);
    }

    pub fn load_config(&self, db: &Db) -> PersistedVoiceConfig {
        db.with(|c| {
            let raw: Option<String> = c
                .query_row(
                    "SELECT config_json FROM voice_config WHERE id = 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(raw
                .and_then(|s| PersistedVoiceConfig::decode(&s))
                .unwrap_or_default())
        })
        .unwrap_or_default()
    }

    fn save_config(
        &self,
        db: &Db,
        cfg: &PersistedVoiceConfig,
        session: Option<&str>,
    ) -> VoiceResult<()> {
        let raw = serde_json::to_string(cfg).unwrap_or_else(|_| "{}".into());
        let now = now_ms();
        db.with(|c| {
            let tx = c.unchecked_transaction()?;
            tx.execute(
                "INSERT INTO voice_config (id, config_json, updated_at) VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET config_json = ?1, updated_at = ?2",
                params![raw, now],
            )?;
            if let Some(sid) = session {
                tx.execute(
                    "UPDATE voice_sessions SET speed = ?1, duplex = ?2,
                     speaker = CASE WHEN provider = 'local_whisper_piper' THEN ?3 ELSE speaker END
                     WHERE id = ?4 AND provider = ?5 AND ended_at IS NULL",
                    params![cfg.speed, cfg.duplex, cfg.speaker, sid, cfg.provider],
                )?;
            }
            tx.commit()?;
            Ok(())
        })?;
        Ok(())
    }

    pub fn keychain_flags(&self, vault: &SecretVault) -> KeychainVoiceFlags {
        KeychainVoiceFlags {
            gemini_live: lookup_voice_key(
                vault,
                &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"],
            )
            .is_some(),
            openai_realtime: lookup_voice_key(vault, &["OPENAI_API_KEY"]).is_some(),
            xai_realtime: lookup_voice_key(vault, &["XAI_API_KEY"]).is_some(),
            local_whisper_piper: false,
        }
    }

    pub async fn status_async(&self, db: &Db, vault: &SecretVault) -> VoiceStatusResponse {
        let cfg = self.load_config(db);
        let ready = local::readiness(&cfg, &db.data_dir).await;
        let local_ready = ready.available(&cfg);
        let flags = KeychainVoiceFlags {
            gemini_live: lookup_voice_key(
                vault,
                &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"],
            )
            .is_some(),
            openai_realtime: lookup_voice_key(vault, &["OPENAI_API_KEY"]).is_some(),
            xai_realtime: lookup_voice_key(vault, &["XAI_API_KEY"]).is_some(),
            local_whisper_piper: local_ready,
        };
        let bridge = self.bridge_info(&cfg, &flags);
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        VoiceStatusResponse {
            config: cfg.view(flags, ready),
            state: st,
            bridge,
            transcript_card: None,
        }
    }

    pub fn bridge_info(
        &self,
        cfg: &PersistedVoiceConfig,
        flags: &KeychainVoiceFlags,
    ) -> VoiceBridgeInfo {
        let test_mode = is_test_adapter_mode();
        let has_override = test_mode
            && std::env::var("VECTOCODE_VOICE_UPSTREAM_URL")
                .ok()
                .is_some_and(|u| is_safe_ws_localhost_url(&u));
        match cfg.provider.as_str() {
            "gemini_live" => {
                let ready = flags.gemini_live || has_override || test_mode;
                VoiceBridgeInfo {
                    transport: if ready {
                        "gemini_live_ws"
                    } else {
                        "browser_fallback"
                    }
                    .into(),
                    ready,
                    sample_rate: 24_000,
                    detail: if flags.gemini_live || has_override {
                        "Ready for 24 kHz PCM duplex streaming via Gemini 4 Live".into()
                    } else if test_mode {
                        "Gemini 4 Live WebSocket ready (test adapter mode)".into()
                    } else {
                        "Add GEMINI_API_KEY in Keychain Vault for Gemini 4 Live or select local speech".into()
                    },
                }
            }
            "openai_realtime" => {
                let ready = flags.openai_realtime || has_override || test_mode;
                VoiceBridgeInfo {
                    transport: if ready {
                        "openai_realtime_ws"
                    } else {
                        "browser_fallback"
                    }
                    .into(),
                    ready,
                    sample_rate: 24_000,
                    detail: if flags.openai_realtime || has_override {
                        "Ready for 24 kHz PCM duplex streaming via OpenAI Realtime WebSocket".into()
                    } else if test_mode {
                        "OpenAI Realtime WebSocket ready (test adapter mode)".into()
                    } else {
                        "Add OPENAI_API_KEY in Keychain Vault for OpenAI Realtime WS or select local speech".into()
                    },
                }
            }
            "xai_realtime" => {
                let ready = flags.xai_realtime || has_override || test_mode;
                VoiceBridgeInfo {
                    transport: if ready {
                        "xai_realtime_ws"
                    } else {
                        "browser_fallback"
                    }
                    .into(),
                    ready,
                    sample_rate: 24_000,
                    detail: if flags.xai_realtime || has_override {
                        "Ready for 24 kHz PCM duplex streaming via xAI Realtime WebSocket".into()
                    } else if test_mode {
                        "xAI Realtime WebSocket ready (test adapter mode)".into()
                    } else {
                        "Add XAI_API_KEY in Keychain Vault for xAI Realtime WS or select local speech".into()
                    },
                }
            }
            "local_whisper_piper" => {
                let transport = if cfg.built_in() {
                    match cfg.local_tts_engine.as_str() {
                        "kitten" => "local_whisper_kitten_pack",
                        "piper" => "local_whisper_piper_pack",
                        _ => "local_whisper_kokoro_pack",
                    }
                } else if cfg.kokoro() {
                    "local_whisper_kokoro_http"
                } else {
                    "local_whisper_piper_http"
                };
                VoiceBridgeInfo {
                    transport: transport.into(),
                    ready: flags.local_whisper_piper,
                    sample_rate: 24_000,
                    detail: if flags.local_whisper_piper {
                        format!("Local Whisper and {} selected.", cfg.engine_label())
                    } else {
                        "Local speech is unavailable. Check the selected input and output in Voice settings.".into()
                    },
                }
            }
            _ => VoiceBridgeInfo {
                transport: "unavailable".into(),
                ready: false,
                sample_rate: 24_000,
                detail: "Choose a supported speech provider.".into(),
            },
        }
    }

    /// Desktop exit must not probe credentials or voice endpoints.
    pub fn desktop_call_active(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).active
    }

    /// Every socket, pending utterance and local reply is scoped to a single
    /// nonempty active session. A newly opened call cannot inherit old audio.
    pub fn owns_session(&self, sid: &str) -> bool {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active && !sid.is_empty() && st.session_id.as_deref() == Some(sid)
    }

    /// A review note is captured by a separate, local-only dictation path.
    /// No normal socket input can produce a command while the note is armed.
    pub fn accepts_audio(&self, sid: &str) -> bool {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active && st.session_id.as_deref() == Some(sid) && st.note_request.is_none()
    }

    pub fn review_note(&self, sid: &str, id: &str, action: &str) -> VoiceResult<&'static str> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.active
            || st.session_id.as_deref() != Some(sid)
            || id.is_empty()
            || id.len() > 96
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(VoiceError::Invalid(
                "The note or call is no longer active.".into(),
            ));
        }
        match action {
            "review_note_start" if st.note_request.as_deref().is_none_or(|v| v == id) => {
                st.note_request = Some(id.into());
                // A review may finish before an old async answer arrives.
                // Releasing the pause must never re-arm that answer.
                if st.pending_reply.take().is_some() {
                    st.session_state = "listening".into();
                }
                Ok("ready")
            }
            "review_note_end" | "review_note_cancel" if st.note_request.as_deref() == Some(id) => {
                st.note_request = None;
                Ok(if action == "review_note_end" {
                    "ended"
                } else {
                    "canceled"
                })
            }
            _ => Err(VoiceError::Invalid(
                "Finish the current note before starting another.".into(),
            )),
        }
    }

    pub fn end_desktop_call(&self, db: &Db, vault: &SecretVault) -> VoiceResult<()> {
        if self.desktop_call_active() {
            self.stop_session_inner(db, vault, None, None)?;
        }
        Ok(())
    }

    pub fn status(&self, db: &Db, vault: &SecretVault) -> VoiceStatusResponse {
        let cfg = self.load_config(db);
        let mut flags = self.keychain_flags(vault);
        let ready = local::ready_sync(&cfg, &db.data_dir);
        flags.local_whisper_piper = ready.available(&cfg);
        let bridge = self.bridge_info(&cfg, &flags);
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        VoiceStatusResponse {
            config: cfg.view(flags, ready),
            state: st,
            bridge,
            transcript_card: None,
        }
    }

    pub async fn list_voices(
        &self,
        db: &Db,
        vault: &SecretVault,
        provider_override: Option<&str>,
    ) -> VoiceCatalogResponse {
        let provider = provider_override
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| {
                matches!(
                    s.as_str(),
                    "gemini_live" | "openai_realtime" | "xai_realtime" | "local_whisper_piper"
                )
            })
            .unwrap_or_else(|| self.load_config(db).provider);

        match provider.as_str() {
            "gemini_live" => {
                let model = gemini_live_model();
                let key = if is_test_adapter_mode() {
                    None
                } else {
                    lookup_voice_key(
                        vault,
                        &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"],
                    )
                };
                if let Some(api_key) = key {
                    if let Some((fetched_at, cached)) = self
                        .gemini_voices_cache
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        && fetched_at.elapsed() < Duration::from_secs(15 * 60)
                    {
                        let languages = collect_voice_languages(&cached);
                        return VoiceCatalogResponse {
                            provider,
                            model,
                            source: "live_api".into(),
                            voices: cached,
                            languages,
                        };
                    }
                    if let Ok(live_voices) = fetch_gemini_api_voices(&api_key).await
                        && !live_voices.is_empty()
                    {
                        *self
                            .gemini_voices_cache
                            .lock()
                            .unwrap_or_else(|e| e.into_inner()) =
                            Some((std::time::Instant::now(), live_voices.clone()));
                        let languages = collect_voice_languages(&live_voices);
                        return VoiceCatalogResponse {
                            provider,
                            model,
                            source: "live_api".into(),
                            voices: live_voices,
                            languages,
                        };
                    }
                }
                let fallback = builtin_gemini_classic_voices();
                let languages = collect_voice_languages(&fallback);
                VoiceCatalogResponse {
                    provider,
                    model,
                    source: "builtin".into(),
                    voices: fallback,
                    languages,
                }
            }
            "openai_realtime" => {
                let voices: Vec<VoiceOption> = OPENAI_REALTIME_VOICES
                    .iter()
                    .map(|(id, gender, style)| VoiceOption {
                        id: (*id).to_string(),
                        name: (*id).to_string(),
                        gender: (*gender).to_string(),
                        language_code: "en-US".to_string(),
                        accent: "Multilingual".to_string(),
                        style: (*style).to_string(),
                        classic: true,
                    })
                    .collect();
                VoiceCatalogResponse {
                    provider,
                    model: "gpt-realtime".into(),
                    source: "builtin".into(),
                    voices,
                    languages: vec!["en-US".into()],
                }
            }
            "xai_realtime" => {
                let voices: Vec<VoiceOption> = XAI_REALTIME_VOICES
                    .iter()
                    .map(|(id, gender, style)| VoiceOption {
                        id: (*id).to_string(),
                        name: (*id).to_string(),
                        gender: (*gender).to_string(),
                        language_code: "en-US".to_string(),
                        accent: "Multilingual".to_string(),
                        style: (*style).to_string(),
                        classic: true,
                    })
                    .collect();
                VoiceCatalogResponse {
                    provider,
                    model: "grok-realtime".into(),
                    source: "builtin".into(),
                    voices,
                    languages: vec!["en-US".into()],
                }
            }
            _ if self.load_config(db).built_in() || self.load_config(db).kokoro() => {
                local::catalog(&self.load_config(db), provider)
            }
            _ => {
                let installed = std::env::var("PIPER_VOICE_MODEL")
                    .ok()
                    .filter(|_| std::env::var("PIPER_BIN").is_ok_and(|v| !v.trim().is_empty()))
                    .map(|name| PathBuf::from(name.trim()))
                    .filter(|model| model.is_file());
                let mut voices: Vec<VoiceOption> = LOCAL_PIPER_VOICES
                    .iter()
                    .filter(|v| {
                        installed
                            .as_ref()
                            .is_none_or(|model| piper_model_for_speaker(model, v.0).is_some())
                    })
                    .map(|(id, name, gender, lang)| VoiceOption {
                        id: (*id).to_string(),
                        name: (*name).to_string(),
                        gender: (*gender).to_string(),
                        language_code: (*lang).to_string(),
                        accent: "Local offline".to_string(),
                        style: "On-device Piper voice".to_string(),
                        classic: true,
                    })
                    .collect();
                if let Some(id) = installed
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .and_then(|v| v.to_str())
                    && !voices.iter().any(|v| v.id == id)
                {
                    voices.push(VoiceOption {
                        id: id.into(),
                        name: id.into(),
                        gender: String::new(),
                        language_code: String::new(),
                        accent: "Local offline".into(),
                        style: "Configured Piper model".into(),
                        classic: true,
                    });
                }
                let languages = collect_voice_languages(&voices);
                VoiceCatalogResponse {
                    provider,
                    model: "local-whisper-piper".into(),
                    source: "builtin".into(),
                    voices,
                    languages,
                }
            }
        }
    }

    fn patch_config(&self, db: &Db, patch: PatchVoiceConfig) -> VoiceResult<()> {
        // Serialize the whole read/modify/write with call start and end. An old
        // picker must never change the voice of a later call.
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.load_config(db);

        if patch
            .session_id
            .as_deref()
            .is_some_and(|sid| !st.active || st.session_id.as_deref() != Some(sid))
            || patch
                .expected_provider
                .as_deref()
                .is_some_and(|p| p != cfg.provider)
        {
            return Err(VoiceError::Invalid(
                "The voice call or provider changed. Reopen Voice and speed.".into(),
            ));
        }
        let same_provider = patch
            .provider
            .as_deref()
            .is_none_or(|p| p.trim().eq_ignore_ascii_case(&cfg.provider));
        if st.active && (!same_provider || patch.enabled == Some(false)) {
            return Err(VoiceError::Invalid(
                "End this call before changing or disabling its voice provider.".into(),
            ));
        }
        if let Some(enabled) = patch.enabled {
            cfg.enabled = enabled;
        }
        if let Some(ref provider) = patch.provider {
            let norm = provider.trim().to_ascii_lowercase();
            if !matches!(
                norm.as_str(),
                "gemini_live" | "openai_realtime" | "xai_realtime" | "local_whisper_piper"
            ) {
                return Err(VoiceError::Invalid(format!(
                    "Unknown voice provider '{provider}'. Expected gemini_live, openai_realtime, xai_realtime, or local_whisper_piper."
                )));
            }
            cfg.select_provider(norm);
        }
        if let Some(allow) = patch.workspace_coordinator {
            if st.active
                || allow
                    && (cfg.provider == "local_whisper_piper"
                        || patch.expected_provider.as_ref() != Some(&cfg.provider)
                        || !same_provider)
            {
                return Err(VoiceError::Invalid(
                    "End the call and confirm the selected live provider first.".into(),
                ));
            }
            cfg.workspace_coordinator = allow;
        }
        if let Some(duplex) = patch.duplex {
            cfg.duplex = duplex;
        }
        if let Some(ref speaker) = patch.speaker {
            let trimmed = speaker.trim();
            if trimmed.is_empty() || trimmed.len() > 128 || trimmed.chars().any(char::is_control) {
                return Err(VoiceError::Invalid(
                    "Speaker name must be between 1 and 128 characters.".into(),
                ));
            }
            cfg.speaker = trimmed.to_string();
        }
        if let Some(speed) = patch.speed {
            if !speed.is_finite() {
                return Err(VoiceError::Invalid(
                    "Voice speed must be a finite number.".into(),
                ));
            }
            cfg.speed = (speed.clamp(0.75, 1.75) * 100.0).round() / 100.0;
        }
        if let Some(ref url) = patch.local_whisper_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() && !local::valid_url(trimmed) {
                return Err(VoiceError::SsrfBlocked(
                    "localWhisperUrl must point to localhost / 127.0.0.1 / [::1] only.".into(),
                ));
            }
            if !trimmed.is_empty() {
                cfg.local_whisper_url = trimmed.to_string();
            }
        }
        if let Some(ref url) = patch.local_piper_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() && !local::valid_url(trimmed) {
                return Err(VoiceError::SsrfBlocked(
                    "localPiperUrl must point to localhost / 127.0.0.1 / [::1] only.".into(),
                ));
            }
            if !trimmed.is_empty() {
                cfg.local_piper_url = trimmed.to_string();
            }
        }

        cfg.apply_local(&patch)?;
        if st.active && same_provider && cfg.provider == "local_whisper_piper" {
            let prior = self.load_config(db);
            if cfg.local_voice_source != prior.local_voice_source
                || cfg.local_tts_engine != prior.local_tts_engine
                || cfg.local_whisper_url != prior.local_whisper_url
                || cfg.local_piper_url != prior.local_piper_url
                || cfg.local_kokoro_url != prior.local_kokoro_url
            {
                return Err(VoiceError::Invalid(
                    "End the current voice call before changing its local engine.".into(),
                ));
            }
        }
        self.save_config(db, &cfg, st.session_id.as_deref())?;
        if same_provider && st.active && cfg.provider == "local_whisper_piper" {
            st.active_speaker = Some(cfg.speaker);
        }
        Ok(())
    }

    pub fn update_config(
        &self,
        db: &Db,
        vault: &SecretVault,
        patch: PatchVoiceConfig,
    ) -> VoiceResult<VoiceStatusResponse> {
        self.patch_config(db, patch)?;
        Ok(self.status(db, vault))
    }

    pub async fn update_config_async(
        &self,
        db: &Db,
        vault: &SecretVault,
        patch: PatchVoiceConfig,
    ) -> VoiceResult<VoiceStatusResponse> {
        self.patch_config(db, patch)?;
        Ok(self.status_async(db, vault).await)
    }

    pub(crate) fn is_active(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).active
    }

    pub async fn start_session_async(
        &self,
        db: &Db,
        vault: &SecretVault,
        project_id: Option<&str>,
        thread_id: Option<&str>,
        provider_override: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        let mut resp =
            self.start_session_inner(db, vault, project_id, thread_id, provider_override)?;
        let fresh = self.status_async(db, vault).await;
        resp.config = fresh.config;
        resp.bridge = fresh.bridge;
        Ok(resp)
    }

    pub fn start_session(
        &self,
        db: &Db,
        vault: &SecretVault,
        project_id: Option<&str>,
        thread_id: Option<&str>,
        provider_override: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        let mut resp =
            self.start_session_inner(db, vault, project_id, thread_id, provider_override)?;
        let fresh = self.status(db, vault);
        resp.config = fresh.config;
        resp.bridge = fresh.bridge;
        Ok(resp)
    }

    fn start_session_inner(
        &self,
        db: &Db,
        vault: &SecretVault,
        project_id: Option<&str>,
        thread_id: Option<&str>,
        provider_override: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.load_config(db);
        if st.active {
            return Err(VoiceError::Invalid(
                "An active call is already open. Return to it or end it first.".into(),
            ));
        }
        if let Some(p) = provider_override.map(str::trim).filter(|s| !s.is_empty()) {
            let norm = p.to_ascii_lowercase();
            if !matches!(
                norm.as_str(),
                "gemini_live" | "openai_realtime" | "xai_realtime" | "local_whisper_piper"
            ) {
                return Err(VoiceError::Invalid(format!(
                    "Unknown voice provider '{p}'."
                )));
            }
            cfg.select_provider(norm);
        }

        if cfg.provider == "local_whisper_piper" {
            cfg.speaker = cfg.local_speaker().into();
            if !local::ready_sync(&cfg, &db.data_dir).available(&cfg) {
                return Err(VoiceError::Invalid("Local voice requires both Whisper and the selected local speaker. Check Voice settings.".into()));
            }
        }
        let flags = self.keychain_flags(vault);
        let test_mode = is_test_adapter_mode();
        if !test_mode && cfg.provider != "local_whisper_piper" {
            let key_present = match cfg.provider.as_str() {
                "gemini_live" => flags.gemini_live,
                "openai_realtime" => flags.openai_realtime,
                "xai_realtime" => flags.xai_realtime,
                _ => false,
            };
            if !key_present {
                let needed_key = match cfg.provider.as_str() {
                    "gemini_live" => "GEMINI_API_KEY",
                    "openai_realtime" => "OPENAI_API_KEY",
                    "xai_realtime" => "XAI_API_KEY",
                    _ => "API key",
                };
                return Err(VoiceError::Invalid(format!(
                    "Add {needed_key} to the OS Keychain Secrets Vault first, or switch Voice Provider to Local Whisper + Piper ($0)."
                )));
            }
        }

        if let Some(tid) = thread_id.map(str::trim).filter(|s| !s.is_empty()) {
            let pid = crate::db::normalize_project_id(project_id);
            let available = db.with(|c| Ok(c.query_row(
                "SELECT EXISTS(SELECT 1 FROM threads WHERE id = ?1 AND project_id = ?2 AND archived = 0)",
                params![tid,pid], |r| r.get::<_,bool>(0),
            )?))?;
            if !available {
                return Err(VoiceError::Invalid(
                    "Open the voice conversation in its current project.".into(),
                ));
            }
        }
        cfg.enabled = true;
        self.save_config(db, &cfg, None)?;

        let session_id = format!("vs_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let now = now_ms();
        let pid = project_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let tid_clean = thread_id.map(str::trim).unwrap_or("");
        // Both local engines share the legacy provider ID. Speaker names can
        // overlap and change mid-call, so record the engine at the source.
        let mut started = json!({ "provider": cfg.provider, "duplex": cfg.duplex });
        if cfg.provider == "local_whisper_piper" {
            started["localVoiceSource"] = json!(cfg.local_voice_source);
            started["localTtsEngine"] = json!(cfg.local_tts_engine);
        }
        db.with(|c| {
            c.execute(
                "INSERT INTO voice_sessions (id, project_id, provider, speaker, speed, duplex, status, barge_in_count, started_at, thread_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'listening', 0, ?7, ?8)",
                params![
                    session_id,
                    pid.as_deref().unwrap_or(""),
                    cfg.provider,
                    cfg.speaker,
                    cfg.speed,
                    if cfg.duplex { 1 } else { 0 },
                    now,
                    tid_clean
                ],
            )?;
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, ?2, 'session_started', ?3, ?4)",
                params![
                    session_id,
                    pid.as_deref().unwrap_or(""),
                    started.to_string(),
                    now
                ],
            )?;
            if !tid_clean.is_empty() {
                let exists: bool = c
                    .query_row("SELECT 1 FROM threads WHERE id = ?1", params![tid_clean], |_| {
                        Ok(true)
                    })
                    .optional()?
                    .unwrap_or(false);
                if exists {
                    let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                    let started_iso = ts_to_iso(now);
                    let meta = json!({
                        "event": "start",
                        "sessionId": session_id,
                        "startedAt": started_iso
                    });
                    c.execute(
                        "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                         VALUES (?1, ?2, 'system', 'voice', 'Started voice chat', 'voice_divider', ?3, 4, ?4)",
                        params![msg_id, tid_clean, meta.to_string(), now],
                    )?;
                    c.execute(
                        "UPDATE threads SET updated_at = ?1 WHERE id = ?2",
                        params![now, tid_clean],
                    )?;
                }
            }
            Ok(())
        })?;

        let barge_count = {
            st.active = true;
            st.barge_in_count = 0;
            st.pending_reply = None;
            st.note_request = None;
            *self.workspace.lock().unwrap_or_else(|e| e.into_inner()) = workspace::Desk::default();
            st.active_speaker = Some(cfg.speaker.clone());
            st.session_id = Some(session_id.clone());
            st.last_transcript.clear();
            st.last_reply.clear();
            st.session_state = "listening".to_string();
            st.active_project_id = pid;
            st.updated_at = ts_to_iso(now);
            st.barge_in_count
        };

        self.emit(json!({
            "type": "voice.state",
            "sessionState": "listening",
            "active": true,
            "sessionId": session_id,
            "bargeInCount": barge_count
        }));

        let fresh_st = st.clone();
        drop(st);
        Ok(VoiceStatusResponse {
            config: cfg.view(flags, local::Ready::default()),
            state: fresh_st,
            bridge: VoiceBridgeInfo {
                transport: "pending".into(),
                ready: false,
                sample_rate: 24_000,
                detail: String::new(),
            },
            transcript_card: None,
        })
    }

    pub async fn stop_session_async(
        &self,
        db: &Db,
        vault: &SecretVault,
        thread_id: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        self.stop_session_if_current(db, vault, thread_id, None)
            .await
    }

    pub async fn stop_session_if_current(
        &self,
        db: &Db,
        vault: &SecretVault,
        thread_id: Option<&str>,
        session_id: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        let card = self.stop_session_inner(db, vault, thread_id, session_id)?;
        let mut resp = self.status_async(db, vault).await;
        resp.transcript_card = card;
        Ok(resp)
    }

    pub fn stop_session(
        &self,
        db: &Db,
        vault: &SecretVault,
        thread_id: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        let card = self.stop_session_inner(db, vault, thread_id, None)?;
        let mut resp = self.status(db, vault);
        resp.transcript_card = card;
        Ok(resp)
    }

    fn stop_session_inner(
        &self,
        db: &Db,
        vault: &SecretVault,
        _thread_id: Option<&str>,
        expected: Option<&str>,
    ) -> VoiceResult<Option<VoiceTranscriptCard>> {
        let now = now_ms();
        let masker = vault.masker();

        let (old_sid, barge_count, last_tr, last_rep) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(id) = expected
                && st.session_id.as_deref() != Some(id)
            {
                if !st.active {
                    return Ok(None);
                }
                return Err(VoiceError::Invalid(
                    "The active call changed. Check Live Voice.".into(),
                ));
            }
            let mut cfg = self.load_config(db);
            cfg.enabled = false;
            self.save_config(db, &cfg, None)?;
            let prev = st.session_id.take();
            let lt = st.last_transcript.clone();
            let lr = st.last_reply.clone();
            st.active = false;
            *self.workspace.lock().unwrap_or_else(|e| e.into_inner()) = workspace::Desk::default();
            st.active_speaker = None;
            st.pending_reply = None;
            st.note_request = None;
            st.session_state = "idle".to_string();
            st.updated_at = ts_to_iso(now);
            (prev, st.barge_in_count, lt, lr)
        };

        // Ending an idle call is idempotent. A real transcript stays in the
        // chat where the call started even if the user navigated elsewhere.
        let Some(sid) = old_sid else { return Ok(None) };
        let (started_ms, provider_name, tid_clean): (i64, String, String) = db.with(|c| {
            Ok(c.query_row(
                "SELECT started_at, provider, COALESCE(thread_id, '') FROM voice_sessions WHERE id = ?1",
                params![sid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?)
        })?;

        // Older sessions have no engine snapshot. Never infer one from the
        // user's current defaults when naming their transcript.
        let mut local_label = "Local Whisper";
        let mut turns: Vec<VoiceTurn> = Vec::new();
        let events: Vec<(String, String, i64)> = db
            .with(|c| {
                let mut stmt = c.prepare(
                    "SELECT kind, payload_json, created_at FROM voice_events
                     WHERE session_id = ?1 AND kind IN ('session_started', 'dispatch') ORDER BY id ASC",
                )?;
                let rows = stmt
                    .query_map(params![sid], |r| {
                        Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .unwrap_or_default();

        for (kind, payload_str, ts) in events {
            if let Ok(v) = serde_json::from_str::<Value>(&payload_str) {
                if kind == "session_started" {
                    if v["provider"] == "local_whisper_piper" {
                        local_label =
                            match (v["localVoiceSource"].as_str(), v["localTtsEngine"].as_str()) {
                                (Some("built_in" | "http"), Some("kokoro")) => {
                                    "Local Whisper + Kokoro"
                                }
                                (Some("http" | "built_in"), Some("piper")) => {
                                    "Local Whisper + Piper"
                                }
                                (Some("built_in"), Some("kitten")) => "Local Whisper + Kitten",
                                _ => "Local Whisper",
                            };
                    }
                    continue;
                }
                let iso = ts_to_iso(ts);
                if let Some(u) = v["transcript"].as_str().filter(|s| !s.trim().is_empty()) {
                    turns.push(VoiceTurn {
                        turn_id: v["userTurnId"].as_str().map(str::to_owned),
                        role: "user".to_string(),
                        text: masker.mask(u.trim()),
                        timestamp: v["userCreatedAt"].as_str().unwrap_or(&iso).to_string(),
                    });
                }
                if let Some(a) = v["spokenResponse"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                {
                    turns.push(VoiceTurn {
                        turn_id: v["replyTurnId"].as_str().map(str::to_owned),
                        role: "assistant".to_string(),
                        text: masker.mask(a.trim()),
                        timestamp: iso,
                    });
                }
            }
        }
        if turns.is_empty() && (!last_tr.trim().is_empty() || !last_rep.trim().is_empty()) {
            let iso = ts_to_iso(now);
            if !last_tr.trim().is_empty() {
                turns.push(VoiceTurn {
                    turn_id: None,
                    role: "user".to_string(),
                    text: masker.mask(last_tr.trim()),
                    timestamp: iso.clone(),
                });
            }
            if !last_rep.trim().is_empty() {
                turns.push(VoiceTurn {
                    turn_id: None,
                    role: "assistant".to_string(),
                    text: masker.mask(last_rep.trim()),
                    timestamp: iso,
                });
            }
        }

        let duration_sec = ((now - started_ms).max(0)) / 1000;
        let provider_label = match provider_name.as_str() {
            "gemini_live" => "Gemini Live",
            "openai_realtime" => "OpenAI Realtime",
            "xai_realtime" => "xAI Realtime",
            "local_whisper_piper" => local_label,
            _ => "Voice",
        };
        let summary_title = format!("Voice check-in · {provider_label}");

        let mut bullets: Vec<String> = turns
            .iter()
            .filter(|t| t.role == "user")
            .take(3)
            .map(|t| t.text.chars().take(120).collect::<String>())
            .collect();
        if let Some(last_ai) = turns.iter().rev().find(|t| t.role == "assistant")
            && bullets.len() < 4
        {
            bullets.push(last_ai.text.chars().take(120).collect());
        }
        if bullets.is_empty() {
            bullets.push("Voice session started and ended cleanly.".to_string());
            bullets.push(format!("Provider: {provider_label}"));
        }

        let card = VoiceTranscriptCard {
            session_id: sid.clone(),
            started_at: ts_to_iso(started_ms),
            ended_at: ts_to_iso(now),
            duration_sec,
            summary_title: summary_title.clone(),
            bullets: bullets.clone(),
            turns: turns.clone(),
        };

        let bullets_json = serde_json::to_string(&bullets).unwrap_or_else(|_| "[]".into());
        let turns_json = serde_json::to_string(&turns).unwrap_or_else(|_| "[]".into());
        db.with(|c| {
            c.execute(
                "UPDATE voice_sessions
                 SET status = 'idle', ended_at = ?1, duration_sec = ?2, summary_title = ?3,
                     bullets_json = ?4, turns_json = ?5
                 WHERE id = ?6",
                params![now, duration_sec, summary_title, bullets_json, turns_json, sid],
            )?;
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, '', 'session_stopped', ?2, ?3)",
                params![sid, json!({ "durationSec": duration_sec, "turns": turns.len() }).to_string(), now],
            )?;

            if !tid_clean.is_empty() {
                let exists: bool = c
                    .query_row("SELECT 1 FROM threads WHERE id = ?1", params![tid_clean], |_| {
                        Ok(true)
                    })
                    .optional()?
                    .unwrap_or(false);
                if exists {
                    let div_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                    let div_meta = json!({
                        "event": "stop",
                        "sessionId": sid,
                        "durationSec": duration_sec,
                        "endedAt": card.ended_at
                    });
                    c.execute(
                        "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                         VALUES (?1, ?2, 'system', 'voice', 'Stopped voice chat', 'voice_divider', ?3, 4, ?4)",
                        params![div_id, tid_clean, div_meta.to_string(), now],
                    )?;
                    let msg_id = format!("msg_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
                    let content = format!(
                        "{} ({}s): {}",
                        card.summary_title,
                        card.duration_sec,
                        card.bullets.join(" • ")
                    );
                    let meta = json!({ "transcriptCard": card });
                    c.execute(
                        "INSERT INTO messages (id, thread_id, role, author, content, kind, metadata_json, tokens, created_at)
                         VALUES (?1, ?2, 'system', 'voice', ?3, 'voice_transcript', ?4, 24, ?5)",
                        params![msg_id, tid_clean, content, meta.to_string(), now + 1],
                    )?;
                    c.execute(
                        "UPDATE threads SET updated_at = ?1 WHERE id = ?2",
                        params![now + 1, tid_clean],
                    )?;
                }
            }
            Ok(())
        })?;

        self.emit(json!({
            "type": "voice.state",
            "sessionState": "idle",
            "active": false,
            "sessionId": sid,
            "bargeInCount": barge_count
        }));

        Ok(Some(card))
    }

    pub fn get_session_transcript(
        &self,
        db: &Db,
        vault: &SecretVault,
        session_id: &str,
    ) -> VoiceResult<VoiceTranscriptCard> {
        let masker = vault.masker();
        let row: Option<StoredTranscript> = db.with(|c| {
            c.query_row(
                "SELECT id, started_at, ended_at, duration_sec, summary_title, bullets_json, turns_json
                 FROM voice_sessions WHERE id = ?1",
                params![session_id],
                |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                    ))
                },
            )
            .optional()
            .map_err(Into::into)
        })?;

        let Some((id, started_ms, ended_ms, dur, title, bullets_raw, turns_raw)) = row else {
            return Err(VoiceError::NotFound(format!(
                "Voice session '{session_id}' not found."
            )));
        };

        let bullets: Vec<String> = serde_json::from_str::<Vec<String>>(&bullets_raw)
            .unwrap_or_default()
            .into_iter()
            .map(|b| masker.mask(&b))
            .collect();
        let turns: Vec<VoiceTurn> = serde_json::from_str::<Vec<VoiceTurn>>(&turns_raw)
            .unwrap_or_default()
            .into_iter()
            .map(|mut t| {
                t.text = masker.mask(&t.text);
                t
            })
            .collect();

        Ok(VoiceTranscriptCard {
            session_id: id,
            started_at: ts_to_iso(started_ms),
            ended_at: ts_to_iso(ended_ms.unwrap_or(started_ms)),
            duration_sec: dur,
            summary_title: if title.is_empty() {
                "Voice check-in".to_string()
            } else {
                masker.mask(&title)
            },
            bullets,
            turns,
        })
    }

    pub async fn barge_in_async(
        &self,
        db: &Db,
        vault: &SecretVault,
    ) -> VoiceResult<VoiceStatusResponse> {
        self.barge_in_inner(db)?;
        Ok(self.status_async(db, vault).await)
    }

    pub fn barge_in(&self, db: &Db, vault: &SecretVault) -> VoiceResult<VoiceStatusResponse> {
        self.barge_in_inner(db)?;
        Ok(self.status(db, vault))
    }

    fn barge_in_inner(&self, db: &Db) -> VoiceResult<()> {
        let now = now_ms();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !st.active || st.session_id.is_none() {
            return Err(VoiceError::Invalid("This voice call has ended.".into()));
        }
        st.pending_reply = None;
        st.barge_in_count += 1;
        st.session_state = "listening".into();
        st.updated_at = ts_to_iso(now);
        let sid = st.session_id.as_deref().unwrap_or_default();
        let active = st.active;
        let barge_count = st.barge_in_count;
        let _ = db.with(|c| {
            c.execute(
                "UPDATE voice_sessions SET barge_in_count = ?1, status = 'listening' WHERE id = ?2",
                params![barge_count as i64, sid],
            )?;
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, '', 'barge_in', ?2, ?3)",
                params![sid, json!({ "bargeInCount": barge_count }).to_string(), now],
            )?;
            Ok(())
        });

        self.emit(json!({
            "type": "voice.state",
            "sessionState": "interrupted",
            "active": active,
            "sessionId": sid,
            "bargeInCount": barge_count
        }));
        self.emit(json!({
            "type": "voice.state",
            "sessionState": "listening",
            "active": active,
            "sessionId": sid,
            "bargeInCount": barge_count
        }));

        Ok(())
    }

    pub async fn build_snapshot(&self, db: &Db, vault: &SecretVault) -> VoiceSnapshot {
        let masker = vault.masker();
        let raw_projects: Vec<(String, String)> = db
            .with(|c| {
                let mut stmt = c.prepare(
                    "SELECT id, name FROM projects WHERE archived = 0 ORDER BY pinned DESC, updated_at DESC",
                )?;
                let rows = stmt
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .unwrap_or_default();

        let all_triage = list_triage_items(db, None).unwrap_or_default();
        let mut projects = Vec::new();
        for (pid, name) in raw_projects {
            let active_threads: usize = db
                .with(|c| {
                    let cnt: i64 = c
                        .query_row(
                            "SELECT COUNT(*) FROM threads WHERE project_id = ?1 AND archived = 0",
                            params![pid],
                            |r| r.get(0),
                        )
                        .unwrap_or(0);
                    Ok(cnt.max(0) as usize)
                })
                .unwrap_or(0);
            let p_items: Vec<&TriageItem> =
                all_triage.iter().filter(|i| i.project_id == pid).collect();
            let needs_ok = p_items
                .iter()
                .filter(|i| i.bucket == "Needs OK" && i.status == "pending")
                .count();
            let active_workers = p_items.iter().filter(|i| i.bucket == "Active").count();
            let ready = p_items
                .iter()
                .filter(|i| i.bucket == "Ready to Ship")
                .count();
            projects.push(ProjectVoiceSummary {
                id: pid,
                name,
                active_threads,
                needs_ok_count: needs_ok,
                active_workers_count: active_workers,
                ready_to_ship_count: ready,
            });
        }

        let needs_ok_total = all_triage
            .iter()
            .filter(|i| i.bucket == "Needs OK" && i.status == "pending")
            .count();
        let active_workers_total = all_triage.iter().filter(|i| i.bucket == "Active").count();
        let ready_total = all_triage
            .iter()
            .filter(|i| i.bucket == "Ready to Ship")
            .count();
        let quotas = fetch_quota_snapshot(db).await;
        let quota_bit = format_spoken_quota_briefing(db, &quotas);

        let spoken_summary = masker.mask(&format!(
            "You have {} open {}, {} Needs OK {} waiting for your decision, {} active, {} Ready to Ship. {}",
            projects.len(),
            if projects.len() == 1 { "project" } else { "projects" },
            needs_ok_total,
            if needs_ok_total == 1 { "item" } else { "items" },
            active_workers_total,
            ready_total,
            quota_bit
        ));

        VoiceSnapshot {
            projects,
            needs_ok_count: needs_ok_total,
            active_workers_count: active_workers_total,
            ready_to_ship_count: ready_total,
            quotas,
            spoken_summary,
        }
    }

    pub async fn dispatch_intent(
        &self,
        db: &Db,
        settings: &SettingsStore,
        vault: &SecretVault,
        req: VoiceDispatchRequest,
    ) -> VoiceResult<VoiceDispatchResponse> {
        let masker = vault.masker();
        let raw_trimmed = req.transcript.trim();
        if raw_trimmed.is_empty() {
            return Err(VoiceError::Invalid(
                "Voice transcript cannot be empty.".into(),
            ));
        }
        let transcript = masker.mask(raw_trimmed);
        let norm = normalize_voice_text(&transcript);

        let now = now_ms();
        let (sid, active, user_turn_id) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.note_request.is_some() {
                return Err(VoiceError::Invalid(
                    "Finish or cancel the review note before sending a voice command.".into(),
                ));
            }
            if let Some(target) = &req.target {
                let project = crate::db::normalize_project_id(req.project_id.as_deref());
                let thread = req.thread_id.as_deref().unwrap_or("");
                let bound = st.active
                    && st.session_id.as_deref() == Some(&target.session_id)
                    && db.with(|c| {
                        Ok(c.query_row(
                            "SELECT EXISTS(SELECT 1 FROM voice_sessions s
                         WHERE s.id = ?1 AND COALESCE(NULLIF(s.project_id,''),'default') = ?2
                         AND COALESCE(s.thread_id,'') = ?3 AND s.ended_at IS NULL
                         AND (?3 = '' OR EXISTS (SELECT 1 FROM threads t WHERE t.id = ?3
                              AND t.project_id = ?2 AND t.archived = 0
                              AND COALESCE(NULLIF(t.worktree_path,''),'main') = ?4
                              AND t.model = ?5 AND t.effort = ?6 AND t.shield_mode = ?7
                              AND (?8 IS NULL OR t.mode = ?8))))",
                            params![
                                target.session_id,
                                project,
                                thread,
                                target.worktree,
                                target.model,
                                target.effort,
                                target.shield_mode,
                                req.gear
                            ],
                            |r| r.get::<_, bool>(0),
                        )?)
                    })?;
                if !bound {
                    return Err(VoiceError::Invalid("The call or its target changed. Return to the original chat and try again.".into()));
                }
            }
            self.begin_dispatch(&mut st, &transcript, now)
        };

        let pid = req
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let project_root: Option<PathBuf> = pid.as_deref().and_then(|p| {
            db.with(|c| {
                Ok(
                    c.query_row("SELECT path FROM projects WHERE id = ?1", params![p], |r| {
                        r.get::<_, String>(0)
                    })
                    .ok()
                    .map(PathBuf::from),
                )
            })
            .ok()
            .flatten()
        });

        let resolved = settings.resolve(pid.as_deref(), project_root.as_deref());
        let project = crate::db::normalize_project_id(pid.as_deref());
        let thread = req
            .thread_id
            .as_deref()
            .map(str::trim)
            .filter(|tid| !tid.is_empty());
        let scoped = match thread {
            Some(tid) => db.with(|c| Ok(c.query_row(
                "SELECT shield_mode, COALESCE(NULLIF(worktree_path, ''), 'main'), provider
                 FROM threads WHERE id = ?1 AND project_id = ?2 AND archived = 0
                 AND (?2 = 'default' OR EXISTS (SELECT 1 FROM projects WHERE id = ?2 AND archived = 0))",
                params![tid, project],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)),
            ).optional()?))?,
            None => None,
        };
        let shield_mode = scoped
            .as_ref()
            .map(|(shield, _, _)| shield.as_str())
            .or_else(|| {
                req.target
                    .as_ref()
                    .map(|t| t.shield_mode.as_str())
                    .filter(|s| matches!(*s, "Plan" | "Guarded" | "Balanced" | "Full Auto"))
            })
            .or_else(|| resolved.effective["shieldMode"].as_str())
            .unwrap_or("Balanced");

        let is_external_or_risky = [
            "push",
            "deploy",
            "publish",
            "merge to main",
            "merge into main",
            "share the ",
            "share this",
            "send this to",
            "send it to",
            "email ",
            "upload ",
            "force push",
            "rm -rf",
            "delete repo",
            "delete branch",
            "send live",
            "production",
        ]
        .iter()
        .any(|kw| norm.contains(kw));

        let is_status_query = !is_external_or_risky
            && [
                "status",
                "what's waiting",
                "whats waiting",
                "what is waiting",
                "waiting on",
                "needs ok",
                "quota",
                "limit",
                "limits",
                "usage",
                "budget",
                "summary",
                "progress",
                "pacing",
                "pace",
                "how many project",
                "readout",
                "report",
                "estado",
                "resumen",
                "progreso",
                "cuota",
                "limites",
                "pendientes",
                "que esta esperando",
            ]
            .iter()
            .any(|kw| norm.contains(kw));

        let decision = detect_triage_decision(&norm);
        let mut response = if wireframe::recognized(&transcript)
            && !is_external_or_risky
            && req.triage_item_id.is_none()
            && shield_mode != "Guarded"
        {
            wireframe::creation(
                db,
                &req,
                &user_turn_id,
                &transcript,
                project_root.as_deref(),
            )?
        } else if workspace::recognized(&transcript) {
            let result = if active && req.target.is_some() {
                self.workspace_turn(db, settings, vault, &sid, &user_turn_id, &transcript)
            } else {
                Err(VoiceError::Invalid(
                    "Start Live Voice and use a bound call to direct the workspace.".into(),
                ))
            };
            match result {
                Ok((spoken, action)) => VoiceDispatchResponse {
                    action: "workspace".into(),
                    spoken_response: spoken,
                    client_action: Some(action),
                    ..Default::default()
                },
                Err(error) => VoiceDispatchResponse {
                    action: "workspace_unavailable".into(),
                    spoken_response: masker.mask(&error.to_string()),
                    ..Default::default()
                },
            }
        } else if decision.is_some() || req.triage_item_id.is_some() {
            let target = req
                .triage_item_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let tid = req
                .thread_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let item = match (decision, target, pid.as_deref(), tid) {
                (Some(action), Some(id), Some(project), Some(thread)) => {
                    apply_pending_triage_action(
                        db,
                        id,
                        action,
                        "",
                        project,
                        thread,
                        req.review_token.as_deref(),
                    )
                    .ok()
                }
                _ => None,
            };
            if let Some(item) = item {
                let approved = item.status == "approved";
                let verb = if approved { "Approved" } else { "Rejected" };
                VoiceDispatchResponse {
                    action: if approved {
                        "triage_approved"
                    } else {
                        "triage_rejected"
                    }
                    .into(),
                    spoken_response: masker.mask(&format!("{verb} {}.", item.title)),
                    thread_id: Some(item.thread_id.clone()),
                    triage_item: Some(item),
                    client_action: None,
                    steered: false,
                    ..Default::default()
                }
            } else {
                VoiceDispatchResponse {
                    action: "triage_selection_required".into(),
                    spoken_response: "I could not confirm a pending request in this chat. Select the exact request in Needs attention.".into(),
                    thread_id: req.thread_id.clone(),
                    triage_item: None,
                    client_action: None,
                    steered: false,
                    ..Default::default()
                }
            }
        } else if thread.is_some() && scoped.is_none() {
            return Err(VoiceError::Invalid(
                "Reopen the voice conversation in its current project.".into(),
            ));
        } else if detect_stop_run_intent(&norm) {
            let run = active_voice_run(db, thread, &project)?;
            if let (Some(tid), Some(run)) = (thread, run) {
                cancel_thread_run(db, &self.run_registry, &self.run_events, tid, &run)
                    .map_err(|error| VoiceError::Invalid(error.to_string()))?;
                VoiceDispatchResponse {
                    action: "run_canceled".into(),
                    spoken_response: "Stopped the active run.".into(),
                    thread_id: Some(tid.to_string()),
                    triage_item: None,
                    client_action: Some(json!({ "type": "stop_run", "threadId": tid })),
                    steered: false,
                    ..Default::default()
                }
            } else {
                VoiceDispatchResponse {
                    action: "no_active_run".into(),
                    spoken_response: "There is no active run in this chat.".into(),
                    thread_id: req.thread_id.clone(),
                    triage_item: None,
                    client_action: None,
                    steered: false,
                    ..Default::default()
                }
            }
        } else if let Some(gear) = detect_gear_switch(&norm) {
            if let Some(tid) = req
                .thread_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let wrote=db.with(|c| Ok(c.execute(
                    "UPDATE threads SET mode=?1,updated_at=?2 WHERE id=?3 AND project_id=?4 AND archived=0
                     AND NOT EXISTS(SELECT 1 FROM runs r WHERE r.thread_id=?3 AND r.status='running')",
                    params![gear,now_ms(),tid,project],
                )?))?;
                if wrote != 1 {
                    return Err(VoiceError::Invalid(
                        "Return to the idle conversation before switching modes.".into(),
                    ));
                }
            }
            VoiceDispatchResponse {
                action: "gear_changed".to_string(),
                spoken_response: match gear {
                    "Quick" => "Switched to VectoSpark.",
                    "VectoHive" => "Switched to VectoFleet. Review assignments before starting.",
                    "VectoFlow" => "Switched to VectoDirector, Follow my plan.",
                    _ => "Switched to VectoDirector, Adapt as needed.",
                }
                .into(),
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(json!({ "type": "set_gear", "gear": gear })),
                steered: false,
                ..Default::default()
            }
        } else if let Some((client_action, spoken)) =
            detect_client_control_intent(&transcript, &norm)
        {
            VoiceDispatchResponse {
                action: "client_action".to_string(),
                spoken_response: spoken,
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(client_action),
                steered: false,
                ..Default::default()
            }
        } else if let Some((proj_id, proj_name)) = detect_project_switch(db, &norm) {
            {
                let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
                st.active_project_id = Some(proj_id.clone());
            }
            VoiceDispatchResponse {
                action: "project_switched".to_string(),
                spoken_response: masker.mask(&format!("Switched to project {proj_name}.")),
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(json!({ "type": "select_project", "projectId": proj_id })),
                steered: false,
                ..Default::default()
            }
        } else if is_status_query {
            let snap = self.build_snapshot(db, vault).await;
            VoiceDispatchResponse {
                action: "status_reply".to_string(),
                spoken_response: snap.spoken_summary,
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: None,
                steered: false,
                ..Default::default()
            }
        } else if (is_external_or_risky && req.require_confirm_on_external)
            || shield_mode == "Guarded"
        {
            let target_pid = pid.clone().unwrap_or_else(|| "default".to_string());
            let target_tid = req.thread_id.clone().unwrap_or_default();
            let item = create_triage_item(
                db,
                &target_pid,
                &target_tid,
                "voice-coordinator",
                scoped
                    .as_ref()
                    .map(|(_, _, provider)| provider.as_str())
                    .unwrap_or(""),
                scoped
                    .as_ref()
                    .map(|(_, wt, _)| wt.as_str())
                    .unwrap_or("main"),
                "Voice request needs approval",
                &transcript,
                "Needs OK",
            )?;
            let spoken = masker.mask(&format!(
                "Paused for your OK under {shield_mode} safety rules: I created a Needs OK card before running that action."
            ));
            self.emit(json!({ "type": "voice.triage_alert", "triageItem": item }));
            VoiceDispatchResponse {
                action: "needs_ok_gated".to_string(),
                spoken_response: spoken,
                thread_id: req.thread_id.clone(),
                triage_item: Some(item),
                client_action: None,
                steered: false,
                ..Default::default()
            }
        } else {
            // Check whether the active thread currently has a live running job -> mid-run steer
            let target_pid = pid.clone().unwrap_or_else(|| "default".to_string());
            if let Some(active_tid) = thread
                && active_voice_run(db, thread, &target_pid)?.is_some()
            {
                crate::commands::queue_steer_message(db, active_tid, &transcript)
                    .map_err(VoiceError::Invalid)?;
                VoiceDispatchResponse {
                    action: "run_steered".to_string(),
                    spoken_response: "I queued that update for the next step in this conversation."
                        .to_string(),
                    thread_id: Some(active_tid.to_string()),
                    triage_item: None,
                    client_action: None,
                    steered: true,
                    ..Default::default()
                }
            } else {
                // Idle thread -> route cleanly to target thread (or create one) + emit run_thread
                // without synchronously pre-executing so the UI/runner executes once with full streaming.
                let saved_thread_gear = req
                    .thread_id
                    .as_deref()
                    .and_then(|tid| load_thread_gear(db, tid));
                let gear = req
                    .gear
                    .as_deref()
                    .filter(|g| matches!(*g, "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive"))
                    .or(saved_thread_gear.as_deref())
                    .unwrap_or("Quick");
                let target = req.target.as_ref();
                let model = target
                    .map(|t| t.model.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| resolved.effective["model"].as_str())
                    .unwrap_or("claude-sonnet-4-6");
                let effort = target
                    .map(|t| t.effort.as_str())
                    .filter(|s| !s.is_empty())
                    .or_else(|| resolved.effective["effort"].as_str())
                    .unwrap_or("medium");
                if thread.is_none()
                    && let Some(target) = target
                {
                    crate::git::execution_dir(
                        &db.data_dir,
                        Some(&target_pid),
                        project_root.as_deref(),
                        Some(&target.worktree),
                    )
                    .map_err(|e| VoiceError::Invalid(e.to_string()))?;
                }
                let tid = resolve_or_create_voice_thread(
                    db,
                    req.thread_id.as_deref(),
                    &target_pid,
                    gear,
                    model,
                    effort,
                    shield_mode,
                    target,
                )?;

                let label = match gear {
                    "Quick" => "VectoSpark",
                    "VectoHive" => "VectoFleet",
                    _ => "VectoDirector",
                };
                let spoken = masker.mask(&format!("Prepared a {label} request for this chat."));
                VoiceDispatchResponse {
                    action: "thread_dispatched".to_string(),
                    spoken_response: spoken,
                    thread_id: Some(tid.clone()),
                    triage_item: None,
                    client_action: Some(json!({
                        "type": "run_thread",
                        "threadId": tid,
                        "prompt": transcript
                    })),
                    steered: false,
                    ..Default::default()
                }
            }
        };

        let finish_ms = now_ms();
        response.transcript = transcript;
        response.user_turn_id = user_turn_id;
        response.user_created_at = ts_to_iso(now);
        response.reply_turn_id = uuid::Uuid::new_v4().to_string();
        response.reply_created_at = ts_to_iso(finish_ms);
        self.finish_dispatch(db, &sid, active, pid.as_deref(), response, finish_ms)
    }

    fn begin_dispatch(
        &self,
        st: &mut VoiceRuntimeState,
        transcript: &str,
        now: i64,
    ) -> (String, bool, String) {
        let user_turn_id = uuid::Uuid::new_v4().to_string();
        let sid = st.session_id.clone().unwrap_or_default();
        st.last_transcript = transcript.to_string();
        st.updated_at = ts_to_iso(now);
        self.emit(json!({
            "type": "voice.transcript", "text": transcript, "sessionId": sid,
            "turnId": user_turn_id, "createdAt": st.updated_at
        }));
        if st.active {
            st.pending_reply = Some(user_turn_id.clone());
            st.session_state = "thinking".into();
            self.emit(json!({
                "type": "voice.state", "sessionState": "thinking", "active": true,
                "sessionId": sid, "bargeInCount": st.barge_in_count
            }));
        }
        (sid, st.active, user_turn_id)
    }

    fn finish_dispatch(
        &self,
        db: &Db,
        sid: &str,
        active: bool,
        pid: Option<&str>,
        response: VoiceDispatchResponse,
        finish_ms: i64,
    ) -> VoiceResult<VoiceDispatchResponse> {
        // Serialize the final check and publication with interruption, review,
        // session changes and the beginning of another turn. No await here.
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.active != active || st.session_id.as_deref().unwrap_or_default() != sid {
            return Err(VoiceError::Invalid(
                "The call changed before the reply arrived. Check the original task.".into(),
            ));
        }
        let current = !active
            || (st.note_request.is_none()
                && st.pending_reply.as_deref() == Some(response.user_turn_id.as_str()));
        if current {
            st.pending_reply = None;
            st.last_reply = response.spoken_response.clone();
            if st.active {
                st.session_state = "listening".into();
            }
            st.updated_at = ts_to_iso(finish_ms);
        }

        let _ = db.with(|c| {
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, ?2, 'dispatch', ?3, ?4)",
                params![
                    sid,
                    pid.unwrap_or(""),
                    json!({
                        "action": response.action,
                        "userTurnId":response.user_turn_id,
                        "replyTurnId":response.reply_turn_id,
                        "userCreatedAt":response.user_created_at,
                        "transcript": response.transcript,
                        "spokenResponse": response.spoken_response,
                        "steered": response.steered
                    })
                    .to_string(),
                    finish_ms
                ],
            )?;
            Ok(())
        });

        let mut reply_ev = json!({
            "type": "voice.reply",
            "turnId":response.reply_turn_id,
            "createdAt":response.reply_created_at,
            "sessionId":sid,
            "action": response.action,
            "text": response.spoken_response,
            "threadId": response.thread_id,
            "steered": response.steered
        });
        if current
            && !matches!(response.action.as_str(), "workspace" | "review_create")
            && let Some(ref ca) = response.client_action
        {
            reply_ev["clientAction"] = ca.clone();
        }
        self.emit(reply_ev);
        // Keep both sides in the transcript. An interrupted reply may no
        // longer speak, restart a listening indicator or replace a newer turn.
        if !current {
            return Ok(response);
        }
        self.emit(json!({
            "type": "voice.tts_audio",
            "sessionId": sid,
            "workspace": response.action.starts_with("workspace"),
            "mode": "browser",
            "text": response.spoken_response,
            "mime": "audio/wav",
            "audioBase64": null
        }));
        if active {
            self.emit(json!({
                "type": "voice.state",
                "sessionState": "listening",
                "active": true,
                "sessionId": sid,
                "bargeInCount": st.barge_in_count
            }));
        }

        Ok(response)
    }

    pub fn record_realtime_turn(
        &self,
        db: &Db,
        vault: &SecretVault,
        speaker: &str,
        text: &str,
        session: &str,
    ) -> Option<(String, String)> {
        let id = uuid::Uuid::new_v4().to_string();
        let masker = vault.masker();
        let cleaned = masker.mask(text.trim());
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return None;
        }
        let now = now_ms();
        let (sid, pid) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let sid = st.session_id.clone()?;
            if sid != session || !st.active || st.note_request.is_some() {
                return None;
            }
            if speaker == "user" {
                st.last_transcript = trimmed.to_string();
            } else {
                st.last_reply = trimmed.to_string();
            }
            st.updated_at = ts_to_iso(now);
            (sid, st.active_project_id.clone().unwrap_or_default())
        };
        let payload = if speaker == "user" {
            json!({ "action": "realtime_turn", "transcript": trimmed,"userTurnId":id })
        } else {
            json!({ "action": "realtime_reply", "spokenResponse": trimmed,"replyTurnId":id })
        };
        let _ = db.with(|c| {
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, ?2, 'dispatch', ?3, ?4)",
                params![sid, pid, payload.to_string(), now],
            )?;
            Ok(())
        });
        Some((id, ts_to_iso(now)))
    }
}

fn normalize_voice_text(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            other => other,
        })
        .collect()
}

fn clean_spoken_pace_note(note: &str) -> String {
    let cleaned = note
        .replace("5h window", "five-hour window")
        .replace('~', "about ")
        .replace(" (before reset)", " before reset")
        .replace(['*', '`', '#'], "");
    // Turn "45m" into "45 minutes" for smooth speech
    let mut out_words = Vec::new();
    for w in cleaned.split_whitespace() {
        let stripped = w.trim_end_matches(['.', ',']);
        if let Some(num) = stripped.strip_suffix('m')
            && !num.is_empty()
            && num.chars().all(|c| c.is_ascii_digit())
        {
            let suffix = if w.ends_with('.') {
                "."
            } else if w.ends_with(',') {
                ","
            } else {
                ""
            };
            out_words.push(format!("{num} minutes{suffix}"));
        } else {
            out_words.push(w.to_string());
        }
    }
    out_words.join(" ")
}

fn load_cached_pace_note(db: &Db, provider: &str) -> Option<String> {
    db.with(|c| {
        let raw: Option<String> = c
            .query_row(
                "SELECT raw_json FROM quota_readings WHERE provider = ?1 AND status = 'ok'",
                params![provider],
                |r| r.get(0),
            )
            .optional()?;
        Ok(raw
            .and_then(|s| serde_json::from_str::<PlanQuota>(&s).ok())
            .and_then(|p| p.pace_note))
    })
    .ok()
    .flatten()
}

pub fn format_spoken_quota_briefing(db: &Db, quotas: &QuotaSnapshot) -> String {
    let mut parts = Vec::new();
    for p in &quotas.plans {
        if p.status != "ok" {
            continue;
        }
        let mut usage_bits = Vec::new();
        if let Some(h5) = p.five_hour_used_pct {
            usage_bits.push(format!("{h5:.0}% of its five-hour limit"));
        }
        if let Some(wk) = p.weekly_used_pct {
            usage_bits.push(format!("{wk:.0}% of its weekly limit"));
        }
        if usage_bits.is_empty() {
            continue;
        }
        let mut sentence = format!("{} is at {}", p.label, usage_bits.join(" and "));
        let pace = p
            .pace_note
            .clone()
            .or_else(|| load_cached_pace_note(db, &p.provider));
        if let Some(note) = pace.filter(|s| !s.trim().is_empty()) {
            sentence.push_str(&format!(". {}", clean_spoken_pace_note(&note)));
        }
        parts.push(sentence);
    }
    if parts.is_empty() {
        "Live quota meters are standing by.".to_string()
    } else {
        format!("{}.", parts.join(". "))
    }
}

fn detect_stop_run_intent(norm: &str) -> bool {
    [
        "stop the current run",
        "stop current run",
        "stop the run",
        "cancel the current run",
        "cancel current run",
        "cancel the run",
        "abort the run",
        "halt the run",
        "stop running",
        "cancel run",
        "stop run",
        "deten la ejecucion",
        "detener la ejecucion",
        "cancela la ejecucion",
        "cancelar la ejecucion",
        "para la ejecucion",
        "deten el proceso",
        "cancela la tarea",
    ]
    .contains(&norm.trim().trim_end_matches(['.', '!']))
}

fn active_voice_run(db: &Db, thread: Option<&str>, project: &str) -> VoiceResult<Option<String>> {
    let Some(tid) = thread else { return Ok(None) };
    let runs = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT r.id, r.worktree_label, COALESCE(NULLIF(t.worktree_path, ''), 'main')
             FROM runs r JOIN threads t ON t.id = r.thread_id AND t.project_id = r.project_id
             WHERE r.thread_id = ?1 AND r.project_id = ?2 AND r.status = 'running' AND t.archived = 0 LIMIT 2"
        )?;
        Ok(stmt.query_map(params![tid, project], |r| Ok((
            r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?
        )))?.collect::<Result<Vec<_>, _>>()?)
    })?;
    match runs.as_slice() {
        [] => Ok(None),
        [(id, wt, current)] if wt.as_ref().is_none_or(|wt| wt == current) => Ok(Some(id.clone())),
        _ => Err(VoiceError::Invalid(
            "Select the exact active run in its original checkout.".into(),
        )),
    }
}

fn detect_gear_switch(norm: &str) -> Option<&'static str> {
    // Only an explicit mode change may alter a saved choice. A quotation,
    // a negative instruction and a task that merely mentions a mode are text.
    let norm = norm.trim().trim_end_matches(['.', '!']).trim();
    let norm = norm.strip_prefix("please ").unwrap_or(norm);
    let action = ["switch to ", "use ", "activate ", "cambiar a ", "usar "]
        .iter()
        .find_map(|p| norm.strip_prefix(p));
    if action.is_none() && !norm.starts_with("modo ") && !norm.ends_with(" mode") {
        return None;
    }
    let requested = action.unwrap_or(norm);
    let requested = requested.strip_prefix("modo ").unwrap_or(requested);
    let requested = requested.strip_suffix(" mode").unwrap_or(requested);
    let requested = requested.strip_prefix("vecto").unwrap_or(requested).trim();
    match requested {
        "quick" | "spark" | "rapido" => Some("Quick"),
        "director" | "conduct" | "conductor" | "orchestrator" | "orquestador" => {
            Some("Orchestrator")
        }
        "flow" | "path" | "flujo" => Some("VectoFlow"),
        "hive" | "fleet" | "swarm" | "colmena" => Some("VectoHive"),
        _ => None,
    }
}

fn extract_browser_url(transcript: &str) -> String {
    for raw_tok in transcript.split_whitespace() {
        let tok = raw_tok.trim_matches(|c: char| {
            matches!(c, ',' | ';' | '!' | '?' | '"' | '\'' | '(' | ')' | '.')
        });
        if tok.is_empty() {
            continue;
        }
        let low = tok.to_ascii_lowercase();
        if low.starts_with("http://") || low.starts_with("https://") {
            return tok.to_string();
        }
        if low.starts_with("localhost") || low.starts_with("127.0.0.1") {
            return format!("http://{tok}");
        }
        if tok.contains('.') && !tok.contains(' ') {
            let host_part = tok.split('/').next().unwrap_or("");
            let parts: Vec<&str> = host_part.split('.').collect();
            if parts.len() >= 2
                && parts.iter().all(|p| {
                    !p.is_empty()
                        && p.chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':')
                })
                && parts
                    .last()
                    .is_some_and(|tld| tld.split(':').next().unwrap_or("").len() >= 2)
            {
                return format!("https://{tok}");
            }
        }
    }
    String::new()
}

fn detect_client_control_intent(transcript: &str, norm: &str) -> Option<(Value, String)> {
    // 1. Inspect screen / Computer Use
    if [
        "inspect my screen",
        "look at my screen",
        "take a screenshot",
        "capture my screen",
        "check my screen",
        "see my screen",
        "mira mi pantalla",
        "inspecciona mi pantalla",
        "toma una captura",
        "captura de pantalla",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "inspect_screen" }),
            "Choose Inspect PC screen in Browser to capture your screen.".to_string(),
        ));
    }

    // 2. Restore / collapse split view (check before "full view" so "exit full view" restores!)
    if [
        "restore split view",
        "exit full view",
        "collapse right panel",
        "collapse panel",
        "split view",
        "restaurar vista",
        "salir de vista completa",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "expand_panel", "expanded": false }),
            "Restored split view.".to_string(),
        ));
    }

    // 3. Expand right panel / full view
    if [
        "expand right panel",
        "expand the right panel",
        "expand panel",
        "full view",
        "maximize right panel",
        "expandir panel",
        "vista completa",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "expand_panel", "expanded": true }),
            "Expanded the right panel to full view.".to_string(),
        ));
    }

    // 4. Open browser (with optional URL/domain)
    if [
        "in browser",
        "in the browser",
        "en el navegador",
        "open browser",
        "open the browser",
        "abrir navegador",
        "abrir el navegador",
        "browse to ",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        let url = extract_browser_url(transcript);
        let spoken = if url.is_empty() {
            "Opened the built-in browser.".to_string()
        } else {
            "Review the address and choose Go to open it.".to_string()
        };
        return Some((json!({ "type": "open_browser", "url": url }), spoken));
    }

    // 5. Open Settings / GitHub / Connectors / Password Vault
    if [
        "open password vault",
        "open vault",
        "abrir boveda",
        "abrir contrasenas",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "open_settings", "section": "vault" }),
            "Opened Password Vault.".to_string(),
        ));
    }
    if ["open connectors", "open integrations", "abrir conectores"]
        .iter()
        .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "open_settings", "section": "connectors" }),
            "Opened Connectors.".to_string(),
        ));
    }
    if ["open github", "abrir github"]
        .iter()
        .any(|kw| norm.contains(kw))
    {
        return Some((
            json!({ "type": "open_settings", "section": "github" }),
            "Opened GitHub settings.".to_string(),
        ));
    }
    if [
        "open settings",
        "open preferences",
        "open shield settings",
        "open voice settings",
        "open browser settings",
        "abrir configuracion",
        "abrir ajustes",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        let section = if norm.contains("shield") {
            "shield"
        } else if norm.contains("voice") {
            "voice"
        } else if norm.contains("browser") {
            "browser"
        } else {
            "general"
        };
        return Some((
            json!({ "type": "open_settings", "section": section }),
            format!("Opened {section} settings."),
        ));
    }

    None
}

fn detect_triage_decision(norm: &str) -> Option<&'static str> {
    // Only direct instructions qualify. A negation, question or quoted
    // instruction must never be interpreted as consent.
    match norm.trim().trim_end_matches(['.', '!']) {
        "approve"
        | "yes approve"
        | "approve it"
        | "approve that"
        | "approve this request"
        | "approve that request"
        | "approve the request"
        | "approve pending"
        | "approve the pending"
        | "approve needs ok"
        | "aprueba"
        | "aprobar"
        | "si aprueba"
        | "dale ok"
        | "aprueba el pendiente"
        | "aprobar pendiente" => Some("approve"),
        "reject"
        | "no reject"
        | "reject it"
        | "reject that"
        | "reject this request"
        | "reject that request"
        | "reject the request"
        | "reject pending"
        | "reject the pending"
        | "reject needs ok"
        | "rechaza"
        | "rechazar"
        | "rechaza el pendiente"
        | "rechazar pendiente" => Some("reject"),
        _ => None,
    }
}

fn detect_project_switch(db: &Db, norm: &str) -> Option<(String, String)> {
    let prefixes = [
        "switch to project ",
        "switch project to ",
        "open project ",
        "cambiar al proyecto ",
        "cambiar proyecto a ",
        "abrir proyecto ",
    ];
    let target = prefixes
        .iter()
        .find_map(|p| norm.find(p).map(|idx| norm[idx + p.len()..].trim()))?
        .trim_matches(|c: char| !c.is_alphanumeric() && c != '-' && c != '_' && c != ' ');
    if target.is_empty() {
        return None;
    }
    let rows: Vec<(String, String)> = db
        .with(|c| {
            let mut stmt = c.prepare("SELECT id, name FROM projects WHERE archived = 0")?;
            let list = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(list)
        })
        .unwrap_or_default();
    rows.into_iter().find(|(_, name)| {
        let nl = normalize_voice_text(name);
        nl == target || nl.contains(target) || target.contains(&nl)
    })
}

fn load_thread_gear(db: &Db, thread_id: &str) -> Option<String> {
    db.with(|c| {
        c.query_row(
            "SELECT mode FROM threads WHERE id = ?1",
            params![thread_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(Into::into)
    })
    .ok()
    .flatten()
    .filter(|g| {
        matches!(
            g.as_str(),
            "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive"
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn resolve_or_create_voice_thread(
    db: &Db,
    requested_tid: Option<&str>,
    project_id: &str,
    gear: &str,
    model: &str,
    effort: &str,
    shield: &str,
    target: Option<&VoiceTurnTarget>,
) -> VoiceResult<String> {
    if let Some(tid) = requested_tid.map(str::trim).filter(|s| !s.is_empty()) {
        let exists: bool = db.with(|c| {
            Ok(c.query_row(
                "SELECT 1 FROM threads WHERE id = ?1 AND project_id = ?2 AND archived = 0",
                params![tid, project_id],
                |_| Ok(true),
            )
            .optional()?
            .unwrap_or(false))
        })?;
        if exists {
            return Ok(tid.to_string());
        }
        return Err(VoiceError::Invalid(
            "The original voice conversation is unavailable.".into(),
        ));
    }
    // A call with no conversation starts a fresh chat, never an implicit
    // selection of the most recently used conversation.
    let new_id = format!("thr_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let provider = infer_provider_for_model(model, None);
    let worktree = target.map(|t| t.worktree.as_str()).unwrap_or("main");
    db.with(|c| {
        let tx = c.unchecked_transaction()?;
        if let Some(target) = target {
            let bound = tx.execute(
                "UPDATE voice_sessions SET thread_id = ?1 WHERE id = ?2 AND COALESCE(thread_id,'') = ''
                   AND COALESCE(NULLIF(project_id,''),'default') = ?3 AND ended_at IS NULL",
                params![new_id, target.session_id, project_id],
            )?;
            if bound != 1 {
                return Err(crate::db::DbError::Other("The voice conversation changed. Reopen it and retry.".into()));
            }
        }
        tx.execute(
            "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
             VALUES (?1, ?2, 'Voice Coordinator', ?3, ?4, ?5, ?6, ?9, ?9, 'idle', 'Active', ?8, ?7, ?7)",
            params![new_id, project_id, gear, model, effort, shield, now, provider, worktree],
        )?;
        tx.commit()?;
        Ok(())
    })?;
    Ok(new_id)
}

// =========================================================================
// Phase 5: Real PCM16 WAV / 24 kHz Resampler, Local Whisper+Piper & Cloud Realtime WS
// =========================================================================

pub fn is_safe_ws_localhost_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let http_equiv = if let Some(rest) = trimmed.strip_prefix("ws://") {
        format!("http://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("wss://") {
        format!("https://{rest}")
    } else {
        return false;
    };
    is_safe_local_endpoint_url(&http_equiv)
}

/// Wraps raw signed 16-bit little-endian mono PCM bytes into a standard 44-byte RIFF/WAVE file.
pub fn pcm16_to_wav(pcm: &[u8], sample_rate: u32) -> Vec<u8> {
    let data_len = pcm.len() as u32;
    let riff_size = 36u32.saturating_add(data_len);
    let byte_rate = sample_rate.saturating_mul(2);
    let mut out = Vec::with_capacity(44 + pcm.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(pcm);
    out
}

/// Converts uncompressed PCM16 WAV bytes (1 or 2 channels, any sample rate) into 24 kHz mono s16le PCM.
pub fn wav_to_pcm24k(wav: &[u8]) -> Option<Vec<u8>> {
    if wav.len() < 44 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut sample_rate = 0u32;
    let mut channels = 0u16;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= wav.len() {
        let id = &wav[pos..pos + 4];
        let size = u32::from_le_bytes(wav[pos + 4..pos + 8].try_into().ok()?) as usize;
        let body_start = pos + 8;
        let body_end = body_start.checked_add(size)?.min(wav.len());
        if id == b"fmt " && body_end - body_start >= 16 {
            let audio_fmt = u16::from_le_bytes([wav[body_start], wav[body_start + 1]]);
            if audio_fmt != 1 {
                return None;
            }
            channels = u16::from_le_bytes([wav[body_start + 2], wav[body_start + 3]]);
            sample_rate = u32::from_le_bytes(wav[body_start + 4..body_start + 8].try_into().ok()?);
            let bits = u16::from_le_bytes(wav[body_start + 14..body_start + 16].try_into().ok()?);
            if !matches!(channels, 1 | 2) || !(8_000..=192_000).contains(&sample_rate) || bits != 16
            {
                return None;
            }
        } else if id == b"data" {
            data = Some(&wav[body_start..body_end]);
        }
        pos = body_start + size + (size & 1);
    }
    let pcm = data?;
    if channels == 0 || sample_rate == 0 {
        return None;
    }
    let frame_bytes = channels as usize * 2;
    let frames = pcm.len() / frame_bytes;
    if frames == 0 {
        return Some(Vec::new());
    }
    let mono: Vec<i16> = (0..frames)
        .map(|i| {
            let off = i * frame_bytes;
            let mut sum = 0i32;
            for c in 0..channels as usize {
                sum += i16::from_le_bytes([pcm[off + c * 2], pcm[off + c * 2 + 1]]) as i32;
            }
            (sum / channels as i32) as i16
        })
        .collect();
    if sample_rate == 24_000 {
        let mut out = Vec::with_capacity(mono.len() * 2);
        for s in mono {
            out.extend_from_slice(&s.to_le_bytes());
        }
        return Some(out);
    }
    let out_frames = ((mono.len() as u64 * 24_000) / sample_rate as u64).max(1) as usize;
    let mut out = Vec::with_capacity(out_frames * 2);
    for i in 0..out_frames {
        let src_pos = (i as f64) * (sample_rate as f64) / 24_000.0;
        let i0 = (src_pos.floor() as usize).min(mono.len() - 1);
        let i1 = (i0 + 1).min(mono.len() - 1);
        let frac = src_pos - (i0 as f64);
        let val = (mono[i0] as f64) + (f64::from(mono[i1]) - f64::from(mono[i0])) * frac;
        let clamped = val.round().clamp(i16::MIN as f64, i16::MAX as f64) as i16;
        out.extend_from_slice(&clamped.to_le_bytes());
    }
    Some(out)
}

/// Sends a WAV buffer to a localhost Whisper HTTP server (`/inference` or `/v1/audio/transcriptions`),
/// strictly SSRF-guarded and returning a secret-masked transcript.
pub async fn transcribe_local_whisper(
    whisper_url: &str,
    wav_bytes: Vec<u8>,
    masker: &SecretMasker,
) -> Result<String, String> {
    if !local::valid_url(whisper_url) {
        return Err("localWhisperUrl must point to localhost / 127.0.0.1 only.".into());
    }
    let base = whisper_url.trim_end_matches('/');
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;

    for path in ["/inference", "/v1/audio/transcriptions"] {
        let url = format!("{base}{path}");
        let resp = match client
            .post(&url)
            .header("Content-Type", "audio/wav")
            .body(wav_bytes.clone())
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            _ => continue,
        };
        let text_body = resp.text().await.unwrap_or_default();
        if let Ok(v) = serde_json::from_str::<Value>(&text_body)
            && let Some(t) = v["text"].as_str().or(v["transcript"].as_str())
        {
            return Ok(masker.mask(t.trim()));
        }
        let cleaned = text_body.trim();
        if !cleaned.is_empty() {
            return Ok(masker.mask(cleaned));
        }
    }
    Err(format!(
        "Local Whisper server at {whisper_url} did not return a transcript."
    ))
}

fn lookup_voice_key(vault: &SecretVault, names: &[&str]) -> Option<String> {
    if let Some(found) = names
        .iter()
        .find_map(|n| vault.get_runtime_secret_any_scope(n).ok().flatten())
    {
        return Some(found);
    }
    let allow_process_env = !is_test_adapter_mode()
        && !cfg!(test)
        && std::env::var("VECTOCODE_DATA_DIR")
            .ok()
            .map(|v| v.trim().is_empty())
            .unwrap_or(true);
    if allow_process_env {
        return names.iter().find_map(|n| {
            std::env::var(n)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        });
    }
    None
}

/// Tries local dictation. Only an explicit cloud opt-in permits OpenAI Whisper (`OPENAI_API_KEY`)
/// or Google Gemini (`GEMINI_API_KEY` / `GOOGLE_API_KEY`), returning a plain-English setup error
/// if no speech engine is configured yet.
pub async fn transcribe_wav(
    db: &Db,
    vault: &SecretVault,
    wav_bytes: Vec<u8>,
) -> Result<String, String> {
    if wav_bytes.len() < 44 {
        return Err("Recording was too short or empty.".into());
    }
    if is_test_adapter_mode() {
        return Ok("Test adapter dictation transcript.".into());
    }
    let cfg = VoiceEngine::default().load_config(db);
    let masker = vault.masker();

    let transcript = cfg
        .transcribe_local(&db.data_dir, wav_bytes.clone(), &masker)
        .await;
    if let Ok(t) = &transcript
        && !t.trim().is_empty()
    {
        return Ok(t.clone());
    }
    if cfg.local_only_dictation || cfg.provider == "local_whisper_piper" {
        return transcript.and_then(|_| Err("No speech was detected locally.".into()));
    }

    if let Some(api_key) = lookup_voice_key(vault, &["OPENAI_API_KEY"]) {
        let boundary = format!("----VectoCodeBoundary{}", now_ms());
        let mut body = Vec::with_capacity(wav_bytes.len() + 512);
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-1\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(&wav_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .post("https://api.openai.com/v1/audio/transcriptions")
            .header("Authorization", format!("Bearer {api_key}"))
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .body(body)
            .send()
            .await
            .map_err(|e| masker.mask(&format!("OpenAI transcription request failed: {e}")))?;
        let status = resp.status();
        let text_body = resp.text().await.unwrap_or_default();
        if status.is_success() {
            if let Ok(v) = serde_json::from_str::<Value>(&text_body)
                && let Some(t) = v["text"].as_str()
            {
                return Ok(masker.mask(t.trim()));
            }
            let cleaned = text_body.trim();
            if !cleaned.is_empty() {
                return Ok(masker.mask(cleaned));
            }
        }
        return Err(masker.mask(&format!(
            "OpenAI speech-to-text failed ({status}): {}",
            text_body.chars().take(160).collect::<String>()
        )));
    }

    if let Some(api_key) = lookup_voice_key(
        vault,
        &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"],
    ) {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| e.to_string())?;
        let payload = json!({
            "contents": [{
                "parts": [
                    { "text": "Transcribe the spoken words accurately. Output only the transcript text with no commentary or quotes." },
                    { "inlineData": { "mimeType": "audio/wav", "data": B64.encode(&wav_bytes) } }
                ]
            }]
        });
        let resp = client
            .post("https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent")
            .header("x-goog-api-key", api_key)
            .json(&payload)
            .send()
            .await
            .map_err(|e| masker.mask(&format!("Gemini transcription request failed: {e}")))?;
        let status = resp.status();
        let text_body = resp.text().await.unwrap_or_default();
        if status.is_success()
            && let Ok(v) = serde_json::from_str::<Value>(&text_body)
            && let Some(parts) = v["candidates"][0]["content"]["parts"].as_array()
        {
            let joined: String = parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_string();
            if !joined.is_empty() {
                return Ok(masker.mask(&joined));
            }
        }
        return Err(masker.mask(&format!(
            "Gemini speech-to-text failed ({status}): {}",
            text_body.chars().take(160).collect::<String>()
        )));
    }

    Err(
        "No speech-to-text engine is set up yet. Add a Google Gemini or OpenAI API key in Settings -> Secrets Vault, start Local Whisper, or press Win + H for built-in Windows Voice Typing."
            .into(),
    )
}

/// A picker ID is never a filename. Only allow packaged catalog IDs beside
/// the explicitly configured model, or that configured model itself.
fn piper_model_for_speaker(model: &Path, speaker: &str) -> Option<PathBuf> {
    if speaker.is_empty() || model.file_stem().and_then(|s| s.to_str()) == Some(speaker) {
        return Some(model.to_path_buf());
    }
    LOCAL_PIPER_VOICES
        .iter()
        .find(|v| v.0 == speaker)
        .map(|v| model.with_file_name(format!("{}.onnx", v.0)))
        .filter(|candidate| candidate.is_file())
}

/// Synthesizes 24 kHz mono s16le PCM via local `piper` CLI (when `PIPER_BIN` + `PIPER_VOICE_MODEL`
/// are configured) OR via localhost Piper HTTP server (`/synthesize` / `/tts`).
pub async fn synthesize_local_piper(piper_url: &str, text: &str, speaker: &str) -> Option<Vec<u8>> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    // 1. Local Piper CLI if explicitly configured
    if let (Ok(bin), Ok(model)) = (
        std::env::var("PIPER_BIN"),
        std::env::var("PIPER_VOICE_MODEL"),
    ) && !bin.trim().is_empty()
        && Path::new(model.trim()).is_file()
    {
        let selected = piper_model_for_speaker(Path::new(model.trim()), speaker)?;
        // The player applies the rate exactly once to all audio transports.
        let mut cmd = tokio::process::Command::new(bin.trim());
        crate::adapters::no_window_tokio(&mut cmd);
        if let Ok(mut child) = cmd
            .args([
                "--model",
                selected.to_str()?,
                "--output_file",
                "-",
                "--quiet",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
        {
            let pid = child.id().unwrap_or(0);
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(trimmed.as_bytes()).await;
                let _ = stdin.write_all(b"\n").await;
            }
            let stdout = child.stdout.take();
            let read_fut = async move {
                if let Some(mut out) = stdout {
                    let mut buf = Vec::new();
                    let _ = out.read_to_end(&mut buf).await;
                    buf
                } else {
                    Vec::new()
                }
            };
            let wait_fut = async {
                let (buf, st) = tokio::join!(read_fut, child.wait());
                (buf, st)
            };
            match tokio::time::timeout(Duration::from_secs(12), wait_fut).await {
                Ok((buf, Ok(status))) if status.success() => {
                    if let Some(pcm) = wav_to_pcm24k(&buf) {
                        return Some(pcm);
                    }
                }
                Ok(_) => {}
                Err(_) => {
                    if pid != 0 {
                        kill_process_tree_by_pid_async(pid).await;
                    }
                    let _ = child.kill().await;
                    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
                }
            }
        }
    }

    piper_http_voice(piper_url, trimmed, speaker).await
}

async fn piper_http_voice(piper_url: &str, text: &str, speaker: &str) -> Option<Vec<u8>> {
    if !local::valid_url(piper_url) {
        return None;
    }
    let base = piper_url.trim_end_matches('/');
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(1200))
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    for path in ["/synthesize", "/tts"] {
        let url = format!("{base}{path}");
        let resp = match client
            .post(&url)
            .json(&json!({ "text": text, "voice": speaker, "speed": 1.0 }))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r,
            _ => continue,
        };
        if let Ok(bytes) = resp.bytes().await
            && !bytes.is_empty()
        {
            if bytes.len() >= 44 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WAVE" {
                if let Some(pcm) = wav_to_pcm24k(&bytes) {
                    return Some(pcm);
                }
            } else {
                return Some(bytes.to_vec());
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
pub enum UpstreamVoiceOut {
    Tools(Vec<WorkspaceCall>),
    AudioPcm(Vec<u8>),
    Transcript(String),
    ReplyText(String),
    BargeInAck,
    Error(String),
}

pub enum UpstreamVoiceCmd {
    Results(Vec<(WorkspaceCall, Value)>),
    AppendPcm { pcm: Vec<u8>, sample_rate: u32 },
    Commit,
    BargeIn,
    Close,
}

fn gemini_audio_frame(pcm: &[u8], sample_rate: u32) -> Value {
    json!({
        "realtimeInput": {
            "audio": {
                "mimeType": format!("audio/pcm;rate={sample_rate}"),
                "data": B64.encode(pcm)
            }
        }
    })
}

fn gemini_commit_frame() -> Value {
    json!({
        "realtimeInput": {
            "audioStreamEnd": true
        }
    })
}

fn is_json_object_bytes(bytes: &[u8]) -> bool {
    bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{')
}

fn push_transcript_chunk(buf: &mut String, chunk: &str) {
    if chunk.is_empty() {
        return;
    }
    if buf.is_empty() {
        buf.push_str(chunk.trim_start());
        return;
    }
    let last_ws = buf.chars().last().is_some_and(char::is_whitespace);
    let next_ws = chunk.chars().next().is_some_and(char::is_whitespace);
    let starts_punct = chunk
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '.' | ',' | '!' | '?' | ':' | ';' | '\''));
    if !last_ws
        && !next_ws
        && !starts_punct
        && buf.ends_with(|c: char| c.is_alphanumeric())
        && chunk.starts_with(|c: char| c.is_alphanumeric())
    {
        // Keep exact streaming boundary if Gemini includes leading spaces; only insert space if neither side has one after sentence punctuation.
        buf.push_str(chunk);
    } else {
        buf.push_str(chunk);
    }
}

fn parse_upstream_json_frame(v: &Value, masker: &SecretMasker) -> Vec<UpstreamVoiceOut> {
    let mut events = Vec::new();
    match v["type"].as_str().unwrap_or("") {
        "response.audio.delta" | "response.output_audio.delta" => {
            if let Some(b64) = v["delta"].as_str()
                && let Ok(bytes) = B64.decode(b64)
            {
                events.push(UpstreamVoiceOut::AudioPcm(bytes));
            }
        }
        "response.output_audio_transcript.done"
        | "response.audio_transcript.done"
        | "response.output_text.done"
        | "response.text.done" => {
            if let Some(t) = v["transcript"].as_str().or(v["text"].as_str()) {
                events.push(UpstreamVoiceOut::ReplyText(masker.mask(t)));
            }
        }
        "conversation.item.input_audio_transcription.completed" => {
            if let Some(t) = v["transcript"].as_str() {
                events.push(UpstreamVoiceOut::Transcript(masker.mask(t)));
            }
        }
        "response.cancelled" | "response.canceled" => {
            events.push(UpstreamVoiceOut::BargeInAck);
        }
        "error" => {
            let msg = v["error"]["message"]
                .as_str()
                .unwrap_or("Realtime upstream error");
            events.push(UpstreamVoiceOut::Error(masker.mask(msg)));
        }
        _ => {
            if let Some(msg) = v["error"]["message"].as_str() {
                events.push(UpstreamVoiceOut::Error(masker.mask(msg)));
            }
            if let Some(sc) = v.get("serverContent") {
                if let Some(t) = sc["inputTranscription"]["text"].as_str() {
                    events.push(UpstreamVoiceOut::Transcript(masker.mask(t)));
                }
                let out_trans = sc["outputTranscription"]["text"].as_str();
                if let Some(t) = out_trans {
                    events.push(UpstreamVoiceOut::ReplyText(masker.mask(t)));
                }
                if let Some(parts) = sc["modelTurn"]["parts"].as_array() {
                    for part in parts {
                        if part["thought"].as_bool() == Some(true) {
                            continue;
                        }
                        if out_trans.is_none()
                            && let Some(t) = part["text"].as_str()
                        {
                            events.push(UpstreamVoiceOut::ReplyText(masker.mask(t)));
                        }
                        if let Some(b64) = part["inlineData"]["data"].as_str()
                            && let Ok(bytes) = B64.decode(b64)
                        {
                            events.push(UpstreamVoiceOut::AudioPcm(bytes));
                        }
                    }
                }
                if sc["interrupted"].as_bool() == Some(true) {
                    events.push(UpstreamVoiceOut::BargeInAck);
                }
            }
        }
    }
    events
}

#[cfg(test)]
fn decode_upstream_binary_or_text(raw: &[u8], masker: &SecretMasker) -> Vec<UpstreamVoiceOut> {
    if is_json_object_bytes(raw)
        && let Ok(v) = serde_json::from_slice::<Value>(raw)
    {
        return parse_upstream_json_frame(&v, masker);
    }
    vec![UpstreamVoiceOut::AudioPcm(raw.to_vec())]
}

/// Real `tokio-tungstenite` outbound WebSocket Realtime client for `gemini_live`, `openai_realtime`,
/// `xai_realtime`, and localhost `VECTOCODE_VOICE_UPSTREAM_URL` (under `VECTOCODE_TEST_ADAPTER=1`).
#[derive(Clone)]
pub struct RealtimeUpstreamBridge {
    cmd_tx: mpsc::Sender<UpstreamVoiceCmd>,
}

impl RealtimeUpstreamBridge {
    pub async fn connect(
        cfg: &PersistedVoiceConfig,
        vault: &SecretVault,
        out_tx: mpsc::Sender<UpstreamVoiceOut>,
    ) -> Result<Self, String> {
        let provider = cfg.provider.clone();
        let masker = vault.masker();

        // Optional localhost-only upstream WS override under VECTOCODE_TEST_ADAPTER=1
        let test_override = if is_test_adapter_mode() {
            std::env::var("VECTOCODE_VOICE_UPSTREAM_URL")
                .ok()
                .filter(|u| is_safe_ws_localhost_url(u))
        } else {
            None
        };

        let (ws_url, bearer_key) = if let Some(override_url) = test_override {
            (override_url, Some("test-override-token".to_string()))
        } else {
            match provider.as_str() {
                "gemini_live" => {
                    let key = lookup_voice_key(
                        vault,
                        &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"],
                    )
                    .ok_or_else(|| "GEMINI_API_KEY is not set in Keychain Vault.".to_string())?;
                    (
                        format!(
                            "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent?key={key}"
                        ),
                        None,
                    )
                }
                "openai_realtime" => {
                    let key = lookup_voice_key(vault, &["OPENAI_API_KEY"]).ok_or_else(|| {
                        "OPENAI_API_KEY is not set in Keychain Vault.".to_string()
                    })?;
                    (
                        "wss://api.openai.com/v1/realtime?model=gpt-realtime".to_string(),
                        Some(key),
                    )
                }
                "xai_realtime" => {
                    let key = lookup_voice_key(vault, &["XAI_API_KEY"])
                        .ok_or_else(|| "XAI_API_KEY is not set in Keychain Vault.".to_string())?;
                    ("wss://api.x.ai/v1/realtime".to_string(), Some(key))
                }
                _ => return Err("Provider does not use cloud realtime WebSocket.".into()),
            }
        };

        let mut req = ws_url
            .into_client_request()
            .map_err(|e| format!("Invalid realtime WebSocket URL: {e}"))?;
        if let Some(ref key) = bearer_key
            && let Ok(val) = format!("Bearer {key}").parse()
        {
            req.headers_mut().insert("Authorization", val);
        }

        let (ws_stream, _) = tokio::time::timeout(
            Duration::from_secs(10),
            tokio_tungstenite::connect_async(req),
        )
        .await
        .map_err(|_| "Timed out connecting to realtime voice WebSocket.".to_string())?
        .map_err(|e| format!("Realtime voice WebSocket connect failed: {e}"))?;

        let (mut ws_sink, mut ws_source) = ws_stream.split();
        let (cmd_tx, mut cmd_rx) = mpsc::channel::<UpstreamVoiceCmd>(64);

        let coordinate = cfg.workspace_coordinator;
        let setup = if provider == "gemini_live" {
            let gemini_model = gemini_live_model();
            let thinking_cfg = gemini_thinking_config(&gemini_model);
            let setup = json!({
                "setup": {
                    "model": gemini_model,
                    "generationConfig": {
                        "responseModalities": ["AUDIO"],
                        "speechConfig": {
                            "voiceConfig": { "prebuiltVoiceConfig": { "voiceName": cfg.speaker } }
                        },
                        "thinkingConfig": thinking_cfg
                    },
                    "systemInstruction": {
                        "parts": [{
                            "text": "You are VectoCode's live voice assistant. Keep spoken replies concise, warm, and natural in plain everyday language."
                        }]
                    },
                    "inputAudioTranscription": {},
                    "outputAudioTranscription": {},
                    "contextWindowCompression": { "triggerTokens": 12000, "slidingWindow": { "targetTokens": 6000 } },
                    "realtimeInputConfig": { "automaticActivityDetection": { "silenceDurationMs": 700 } }
                }
            });
            setup
        } else {
            Value::Null
        };
        let setup = coordinator::setup(&provider, cfg, setup);
        ws_sink
            .send(TungMsg::Text(setup.to_string().into()))
            .await
            .map_err(|_| "Voice setup failed.".to_string())?;

        let prov_clone = provider.clone();
        let out_tx_cmd = out_tx.clone();
        tokio::spawn(async move {
            let mut batch = Vec::new();
            let mut flush_at = tokio::time::Instant::now();
            let mut gemini_in_buf = String::new();
            let mut gemini_out_buf = String::new();
            loop {
                tokio::select! {
                    _ = tokio::time::sleep_until(flush_at), if !batch.is_empty() => {
                        if out_tx.send(UpstreamVoiceOut::Tools(std::mem::take(&mut batch))).await.is_err(){break;}
                    }
                    cmd = cmd_rx.recv() => match cmd {
                        Some(UpstreamVoiceCmd::Results(results))=>{
                            for frame in coordinator::replies(prov_clone=="gemini_live",results){
                                if ws_sink.send(TungMsg::Text(frame.to_string().into())).await.is_err(){return;}
                            }
                        }
                        Some(UpstreamVoiceCmd::AppendPcm { pcm, sample_rate }) => {
                            let frame = if prov_clone == "gemini_live" {
                                gemini_audio_frame(&pcm, sample_rate)
                            } else {
                                json!({
                                    "type": "input_audio_buffer.append",
                                    "audio": B64.encode(&pcm)
                                })
                            };
                            if ws_sink.send(TungMsg::Text(frame.to_string().into())).await.is_err() {
                                break;
                            }
                        }
                        Some(UpstreamVoiceCmd::Commit) => {
                            if prov_clone == "gemini_live" {
                                let frame = gemini_commit_frame();
                                if ws_sink.send(TungMsg::Text(frame.to_string().into())).await.is_err() {
                                    break;
                                }
                            } else {
                                let c1 = json!({ "type": "input_audio_buffer.commit" });
                                let c2 = json!({ "type": "response.create" });
                                if ws_sink.send(TungMsg::Text(c1.to_string().into())).await.is_err()
                                    || ws_sink.send(TungMsg::Text(c2.to_string().into())).await.is_err()
                                {
                                    break;
                                }
                            }
                        }
                        Some(UpstreamVoiceCmd::BargeIn) => {
                            if prov_clone == "gemini_live" {
                                if !gemini_out_buf.trim().is_empty() {
                                    let reply = std::mem::take(&mut gemini_out_buf);
                                    let _ = out_tx_cmd
                                        .send(UpstreamVoiceOut::ReplyText(masker.mask(reply.trim())))
                                        .await;
                                }
                                let _ = out_tx_cmd.send(UpstreamVoiceOut::BargeInAck).await;
                            } else {
                                let frame = json!({ "type": "response.cancel" });
                                let _ = ws_sink.send(TungMsg::Text(frame.to_string().into())).await;
                            }
                        }
                        Some(UpstreamVoiceCmd::Close) | None => {
                            let _ = ws_sink.send(TungMsg::Close(None)).await;
                            break;
                        }
                    },
                    incoming = ws_source.next() => match incoming {
                        Some(Ok(TungMsg::Binary(bin))) => {
                            if is_json_object_bytes(&bin)
                                && let Ok(v) = serde_json::from_slice::<Value>(&bin)
                            {
                                if coordinate {
                                    coordinator::collect(&v,prov_clone=="gemini_live",&mut batch,&mut flush_at);
                                }
                                if prov_clone == "gemini_live" {
                                    dispatch_gemini_value(
                                        &v,
                                        &masker,
                                        &mut gemini_in_buf,
                                        &mut gemini_out_buf,
                                        &out_tx,
                                    )
                                    .await;
                                } else {
                                    for ev in parse_upstream_json_frame(&v, &masker) {
                                        let _ = out_tx.send(ev).await;
                                    }
                                }
                            } else {
                                let _ = out_tx.send(UpstreamVoiceOut::AudioPcm(bin.to_vec())).await;
                            }
                        }
                        Some(Ok(TungMsg::Text(txt))) => {
                            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                                if coordinate {
                                    coordinator::collect(&v,prov_clone=="gemini_live",&mut batch,&mut flush_at);
                                }
                                if prov_clone == "gemini_live" {
                                    dispatch_gemini_value(
                                        &v,
                                        &masker,
                                        &mut gemini_in_buf,
                                        &mut gemini_out_buf,
                                        &out_tx,
                                    )
                                    .await;
                                } else {
                                    for ev in parse_upstream_json_frame(&v, &masker) {
                                        let _ = out_tx.send(ev).await;
                                    }
                                }
                            }
                        }
                        Some(Ok(TungMsg::Close(frame))) => {
                            flush_gemini_buffers(&masker, &mut gemini_in_buf, &mut gemini_out_buf, &out_tx).await;
                            if let Some(f) = frame {
                                let reason = f.reason.to_string();
                                if !reason.trim().is_empty() && u16::from(f.code) != 1000 {
                                    let _ = out_tx
                                        .send(UpstreamVoiceOut::Error(masker.mask(&format!(
                                            "Realtime voice closed ({}): {}",
                                            u16::from(f.code),
                                            reason
                                        ))))
                                        .await;
                                }
                            }
                            break;
                        }
                        None => {
                            flush_gemini_buffers(&masker, &mut gemini_in_buf, &mut gemini_out_buf, &out_tx).await;
                            break;
                        }
                        Some(Err(e)) => {
                            flush_gemini_buffers(&masker, &mut gemini_in_buf, &mut gemini_out_buf, &out_tx).await;
                            let _ = out_tx
                                .send(UpstreamVoiceOut::Error(masker.mask(&format!(
                                    "Realtime voice stream error: {e}"
                                ))))
                                .await;
                            break;
                        }
                        _ => {}
                    }
                }
            }
        });

        Ok(Self { cmd_tx })
    }

    pub async fn tool_results(&self, results: Vec<(WorkspaceCall, Value)>) {
        let _ = self.cmd_tx.send(UpstreamVoiceCmd::Results(results)).await;
    }

    pub async fn append_pcm(&self, pcm: Vec<u8>, sample_rate: u32) {
        let _ = self
            .cmd_tx
            .send(UpstreamVoiceCmd::AppendPcm { pcm, sample_rate })
            .await;
    }

    pub async fn commit(&self) {
        let _ = self.cmd_tx.send(UpstreamVoiceCmd::Commit).await;
    }

    pub async fn barge_in(&self) {
        let _ = self.cmd_tx.send(UpstreamVoiceCmd::BargeIn).await;
    }

    pub async fn close(&self) {
        let _ = self.cmd_tx.send(UpstreamVoiceCmd::Close).await;
    }
}

async fn fetch_gemini_api_voices(api_key: &str) -> Result<Vec<VoiceOption>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|_| "Failed to initialize HTTP client for voice catalog".to_string())?;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut page_token: Option<String> = None;

    for _ in 0..8 {
        let mut req = client
            .get("https://generativelanguage.googleapis.com/v1beta/voices")
            .header("x-goog-api-key", api_key)
            .query(&[("type", "prebuilt"), ("page_size", "500")]);
        if let Some(ref tok) = page_token {
            req = req.query(&[("page_token", tok.as_str())]);
        }
        let resp = req
            .send()
            .await
            .map_err(|_| "Failed to reach Google Voices API".to_string())?;
        if !resp.status().is_success() {
            return Err(format!("Google Voices API returned HTTP {}", resp.status()));
        }
        let body: Value = resp
            .json()
            .await
            .map_err(|_| "Failed to parse Google Voices API response".to_string())?;
        if let Some(arr) = body["voices"].as_array() {
            for v in arr {
                let raw_id = v["id"].as_str().unwrap_or("").trim();
                if raw_id.is_empty() {
                    continue;
                }
                let classic = !raw_id.contains('-');
                let display = v["display_name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(raw_id);
                let id = if classic {
                    display.to_string()
                } else {
                    raw_id.to_string()
                };
                if !seen.insert(id.to_ascii_lowercase()) {
                    continue;
                }
                out.push(VoiceOption {
                    id,
                    name: display.to_string(),
                    gender: v["gender"].as_str().unwrap_or("").trim().to_string(),
                    language_code: v["language_code"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("en-US")
                        .to_string(),
                    accent: v["accent"].as_str().unwrap_or("").trim().to_string(),
                    style: summarize_voice_style(
                        v["description"].as_str().unwrap_or(""),
                        v["persona"].as_str().unwrap_or(""),
                    ),
                    classic,
                });
            }
        }
        page_token = body["next_page_token"]
            .as_str()
            .or_else(|| body["nextPageToken"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if page_token.is_none() {
            break;
        }
    }

    for classic in builtin_gemini_classic_voices() {
        if seen.insert(classic.id.to_ascii_lowercase()) {
            out.push(classic);
        }
    }

    out.sort_by(|a, b| {
        b.classic
            .cmp(&a.classic)
            .then_with(|| {
                language_sort_key(&a.language_code).cmp(&language_sort_key(&b.language_code))
            })
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.id.to_ascii_lowercase().cmp(&b.id.to_ascii_lowercase()))
    });

    Ok(out)
}

async fn flush_gemini_buffers(
    masker: &SecretMasker,
    in_buf: &mut String,
    out_buf: &mut String,
    out_tx: &mpsc::Sender<UpstreamVoiceOut>,
) {
    if !in_buf.trim().is_empty() {
        let txt = std::mem::take(in_buf);
        let _ = out_tx
            .send(UpstreamVoiceOut::Transcript(masker.mask(txt.trim())))
            .await;
    }
    if !out_buf.trim().is_empty() {
        let txt = std::mem::take(out_buf);
        let _ = out_tx
            .send(UpstreamVoiceOut::ReplyText(masker.mask(txt.trim())))
            .await;
    }
}

async fn dispatch_gemini_value(
    v: &Value,
    masker: &SecretMasker,
    in_buf: &mut String,
    out_buf: &mut String,
    out_tx: &mpsc::Sender<UpstreamVoiceOut>,
) {
    if let Some(msg) = v["error"]["message"].as_str() {
        let _ = out_tx.send(UpstreamVoiceOut::Error(masker.mask(msg))).await;
    }
    let Some(sc) = v.get("serverContent") else {
        return;
    };
    if let Some(t) = sc["inputTranscription"]["text"].as_str() {
        if !out_buf.trim().is_empty() {
            let reply = std::mem::take(out_buf);
            let _ = out_tx
                .send(UpstreamVoiceOut::ReplyText(masker.mask(reply.trim())))
                .await;
        }
        push_transcript_chunk(in_buf, t);
        if sc["inputTranscription"]["finished"].as_bool() == Some(true) && !in_buf.trim().is_empty()
        {
            let txt = std::mem::take(in_buf);
            let _ = out_tx
                .send(UpstreamVoiceOut::Transcript(masker.mask(txt.trim())))
                .await;
        }
    }
    let has_model_audio = sc["modelTurn"]["parts"].as_array().is_some_and(|p| {
        p.iter()
            .any(|part| part["inlineData"]["data"].as_str().is_some())
    });
    let out_trans = sc["outputTranscription"]["text"].as_str();
    if (has_model_audio || out_trans.is_some()) && !in_buf.trim().is_empty() {
        let txt = std::mem::take(in_buf);
        let _ = out_tx
            .send(UpstreamVoiceOut::Transcript(masker.mask(txt.trim())))
            .await;
    }
    if let Some(t) = out_trans {
        push_transcript_chunk(out_buf, t);
    }
    if let Some(parts) = sc["modelTurn"]["parts"].as_array() {
        for part in parts {
            if part["thought"].as_bool() == Some(true) {
                continue;
            }
            if let Some(b64) = part["inlineData"]["data"].as_str()
                && let Ok(bytes) = B64.decode(b64)
            {
                let _ = out_tx.send(UpstreamVoiceOut::AudioPcm(bytes)).await;
            }
        }
    }
    if sc["outputTranscription"]["finished"].as_bool() == Some(true)
        || sc["turnComplete"].as_bool() == Some(true)
        || sc["interrupted"].as_bool() == Some(true)
    {
        flush_gemini_buffers(masker, in_buf, out_buf, out_tx).await;
    }
    if sc["interrupted"].as_bool() == Some(true) {
        let _ = out_tx.send(UpstreamVoiceOut::BargeInAck).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcript_labels_use_the_recorded_engine_or_a_neutral_legacy_name() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-voice-labels-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();
        let mut saved = Vec::new();
        for (provider, source, tts, event_override, label) in [
            (
                "local_whisper_piper",
                "built_in",
                "kokoro",
                None,
                "Local Whisper + Kokoro",
            ),
            (
                "local_whisper_piper",
                "http",
                "kokoro",
                None,
                "Local Whisper + Kokoro",
            ),
            (
                "local_whisper_piper",
                "http",
                "piper",
                None,
                "Local Whisper + Piper",
            ),
            (
                "local_whisper_piper",
                "http",
                "piper",
                Some(json!({"provider":"local_whisper_piper","duplex":true})),
                "Local Whisper",
            ),
            (
                "local_whisper_piper",
                "http",
                "kokoro",
                Some(
                    json!({"provider":"local_whisper_piper","localVoiceSource":"http","localTtsEngine":"unknown"}),
                ),
                "Local Whisper",
            ),
            ("gemini_live", "http", "piper", None, "Gemini Live"),
        ] {
            // Deliberately reuse the same speaker name for both local engines.
            engine
                .patch_config(
                    &db,
                    PatchVoiceConfig {
                        provider: Some(provider.into()),
                        local_voice_source: Some(source.into()),
                        local_tts_engine: Some(tts.into()),
                        speaker: Some(
                            if provider == "gemini_live" {
                                "Kore"
                            } else {
                                "af_heart"
                            }
                            .into(),
                        ),
                        ..Default::default()
                    },
                )
                .unwrap();
            let sid = engine
                .start_session(&db, &vault, None, None, None)
                .unwrap()
                .state
                .session_id
                .unwrap();
            if let Some(old) = event_override {
                db.with(|c| {
                    c.execute("UPDATE voice_events SET payload_json = ?1 WHERE session_id = ?2 AND kind = 'session_started'",
                        params![old.to_string(), sid])?;
                    Ok(())
                }).unwrap();
            }
            let card = engine
                .stop_session(&db, &vault, None)
                .unwrap()
                .transcript_card
                .unwrap();
            let title = format!("Voice check-in · {label}");
            assert_eq!(card.summary_title, title);
            assert!(card.bullets.contains(&format!("Provider: {label}")));
            assert!(card.turns.is_empty());
            saved.push((sid, title));
        }
        for (sid, title) in saved {
            let stored = engine.get_session_transcript(&db, &vault, &sid).unwrap();
            assert_eq!(stored.summary_title, title);
        }
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn voice_decisions_require_a_specific_pending_item_in_the_open_chat() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-voice-decisions-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO projects (id, name, path, created_at, updated_at)
                 VALUES ('one', 'One', '', 1, 1), ('two', 'Two', '', 1, 1);
                 INSERT INTO threads (id, project_id, title, worktree_path, created_at, updated_at)
                 VALUES ('a', 'one', 'First', 'main', 1, 1), ('b', 'one', 'Second', 'main', 1, 1),
                        ('c', 'two', 'Third', 'main', 1, 1);",
            )?;
            Ok(())
        })
        .unwrap();
        let add = |pid, tid, wt| {
            create_triage_item(
                &db,
                pid,
                tid,
                "review",
                "",
                wt,
                "Review",
                "Check this",
                "Needs OK",
            )
            .unwrap()
            .id
        };
        let a = add("one", "a", "main");
        let sibling = add("one", "a", "main");
        let other = add("one", "b", "main");
        let elsewhere = add("two", "c", "main");
        let old_checkout = add("one", "a", "another");
        let send = |id: Option<&str>, pid: Option<&str>, tid: Option<&str>, words: &str| {
            engine.dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: id.map(str::to_owned),
                    project_id: pid.map(str::to_owned),
                    thread_id: tid.map(str::to_owned),
                    transcript: words.into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
        };
        for (id, project, thread, words) in [
            (None, None, None, "approve"),
            (None, Some("one"), Some("a"), "reject it"),
            (Some(a.as_str()), None, Some("a"), "approve"),
            (Some(&a), Some("one"), None, "approve"),
            (
                Some(&a),
                Some("one"),
                Some("a"),
                "do not approve the request",
            ),
            (Some(&a), Some("one"), Some("a"), "approve?"),
            (Some(&other), Some("one"), Some("a"), "approve"),
            (Some(&elsewhere), Some("one"), Some("a"), "reject"),
            (Some(&old_checkout), Some("one"), Some("a"), "reject"),
            (Some("missing"), Some("one"), Some("a"), "approve"),
        ] {
            assert_eq!(
                send(id, project, thread, words).await.unwrap().action,
                "triage_selection_required"
            );
        }
        assert!(
            list_triage_items(&db, None)
                .unwrap()
                .iter()
                .all(|i| i.status == "pending")
        );
        assert_eq!(
            send(Some(&a), Some("one"), Some("a"), "approve")
                .await
                .unwrap()
                .action,
            "triage_approved"
        );
        assert_eq!(
            send(Some(&a), Some("one"), Some("a"), "reject")
                .await
                .unwrap()
                .action,
            "triage_selection_required"
        );
        assert_eq!(
            send(Some(&sibling), Some("one"), Some("a"), "reject")
                .await
                .unwrap()
                .action,
            "triage_rejected"
        );
        let items = list_triage_items(&db, None).unwrap();
        assert_eq!(items.iter().filter(|i| i.status == "pending").count(), 3);
        assert!(items.iter().any(|i| i.id == a && i.status == "approved"));
        assert!(
            items
                .iter()
                .any(|i| i.id == sibling && i.status == "rejected")
        );
        let started = engine
            .start_session(
                &db,
                &vault,
                Some("one"),
                Some("a"),
                Some("local_whisper_piper"),
            )
            .unwrap();
        assert!(
            engine
                .stop_session_if_current(&db, &vault, Some("b"), Some("old"))
                .await
                .is_err()
        );
        assert!(engine.is_active());
        let stopped = engine
            .stop_session_if_current(&db, &vault, Some("b"), started.state.session_id.as_deref())
            .await
            .unwrap();
        assert!(stopped.transcript_card.is_some());
        assert!(
            engine
                .stop_session(&db, &vault, Some("b"))
                .unwrap()
                .transcript_card
                .is_none()
        );
        let origins = db.with(|c| Ok(c.query_row(
            "SELECT (SELECT thread_id FROM voice_sessions), (SELECT COUNT(*) FROM messages WHERE thread_id = 'b')",
            [], |r| Ok((r.get::<_, String>(0)?, r.get::<_,i64>(1)?)),
        )?)).unwrap();
        assert_eq!(origins, ("a".into(), 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn voice_bound_turn_rejects_stale_session_checkout_and_model() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-voice-bound-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();
        let started = engine
            .start_session(&db, &vault, None, None, Some("local_whisper_piper"))
            .unwrap();
        let session = started.state.session_id.unwrap();
        let mut req = VoiceDispatchRequest {
            review_token: None,
            target: Some(VoiceTurnTarget {
                session_id: session.clone(),
                worktree: "main".into(),
                model: "local:fixture".into(),
                effort: "medium".into(),
                shield_mode: "Balanced".into(),
            }),
            triage_item_id: None,
            project_id: Some("default".into()),
            thread_id: None,
            transcript: "Check the task".into(),
            gear: Some("Quick".into()),
            require_confirm_on_external: true,
        };
        let send = |req| engine.dispatch_intent(&db, &settings, &vault, req);
        let first = send(req.clone()).await.unwrap();
        assert_eq!(first.action, "thread_dispatched");
        assert!(
            send(req.clone()).await.is_err(),
            "a second unbound turn must not open another chat"
        );
        req.thread_id = first.thread_id;
        req.transcript = "Inspect my screen".into();
        assert_eq!(
            send(req.clone()).await.unwrap().client_action.unwrap()["type"],
            "inspect_screen"
        );
        for (field, value) in [
            ("worktree", "wrong"),
            ("model", "changed"),
            ("session", "old"),
            ("shield", "Plan"),
        ] {
            let mut changed = req.clone();
            let target = changed.target.as_mut().unwrap();
            match field {
                "worktree" => target.worktree = value.into(),
                "model" => target.model = value.into(),
                "session" => target.session_id = value.into(),
                _ => target.shield_mode = value.into(),
            }
            assert!(send(changed).await.is_err());
        }
        req.transcript = "Share the result".into();
        let gated = send(req.clone()).await.unwrap();
        assert_eq!(gated.action, "needs_ok_gated");
        engine
            .stop_session_if_current(&db, &vault, None, Some(&session))
            .await
            .unwrap();
        assert!(send(req.clone()).await.is_err());
        let (count,tid,model):(i64,String,String) = db.with(|c| Ok(c.query_row(
            "SELECT (SELECT COUNT(*) FROM threads),s.thread_id,t.model FROM voice_sessions s JOIN threads t ON t.id=s.thread_id",
            [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        )?)).unwrap();
        assert_eq!(count, 1);
        assert_eq!(Some(tid), req.thread_id);
        assert_eq!(model, "local:fixture");
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn playback_settings_persist_without_swapping_active_realtime_speaker() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-playback-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();
        for (provider, original, next) in [
            ("local_whisper_piper", "af_heart", "af_bella"),
            ("gemini_live", "Kore", "Puck"),
            ("xai_realtime", "eve", "sal"),
            ("openai_realtime", "alloy", "cedar"),
        ] {
            engine
                .update_config(
                    &db,
                    &vault,
                    PatchVoiceConfig {
                        provider: Some(provider.into()),
                        speaker: Some(original.into()),
                        speed: Some(1.0),
                        duplex: Some(false),
                        ..Default::default()
                    },
                )
                .unwrap();
            let call = engine.start_session(&db, &vault, None, None, None).unwrap();
            let sid = call.state.session_id.unwrap();
            let update = |session: &str, voice: &str, speed| PatchVoiceConfig {
                speaker: Some(voice.into()),
                speed: Some(speed),
                session_id: Some(session.into()),
                expected_provider: Some(provider.into()),
                ..Default::default()
            };
            for patch in [
                update("stale", next, 1.5),
                update(&sid, "", 1.5),
                update(&sid, next, f64::NAN),
                PatchVoiceConfig {
                    expected_provider: Some("different".into()),
                    ..update(&sid, next, 1.5)
                },
            ] {
                assert!(
                    engine
                        .update_config_async(&db, &vault, patch)
                        .await
                        .is_err()
                );
                let unchanged = engine.load_config(&db);
                assert_eq!(
                    (unchanged.speaker.as_str(), unchanged.speed),
                    (original, 1.0)
                );
            }
            let saved = engine
                .update_config_async(&db, &vault, update(&sid, next, 1.25))
                .await
                .unwrap();
            let active = if provider == "local_whisper_piper" {
                next
            } else {
                original
            };
            assert_eq!(saved.state.session_id.as_ref(), Some(&sid));
            assert!(saved.state.active && !saved.config.duplex);
            assert_eq!(saved.state.active_speaker.as_deref(), Some(active));
            let stored = db.with(|c| Ok(c.query_row(
                "SELECT speaker, speed, duplex FROM voice_sessions WHERE id=?1 AND ended_at IS NULL",
                params![sid], |r| Ok((r.get::<_,String>(0)?,r.get::<_,f64>(1)?,r.get::<_,bool>(2)?)),
            )?)).unwrap();
            assert_eq!(stored, (active.into(), 1.25, false));
            let reloaded = VoiceEngine::new().load_config(&db);
            assert_eq!((reloaded.speaker.as_str(), reloaded.speed), (next, 1.25));
            let ended = engine.stop_session(&db, &vault, None).unwrap();
            assert_eq!(ended.state.active_speaker, None);
            let reopened = engine.start_session(&db, &vault, None, None, None).unwrap();
            assert_eq!(reopened.state.active_speaker.as_deref(), Some(next));
            assert_ne!(reopened.state.session_id.as_ref(), Some(&sid));
            assert_eq!(reopened.config.speed, 1.25);
            assert!(
                engine
                    .update_config(&db, &vault, update(&sid, original, 1.0))
                    .is_err()
            );
            engine.stop_session(&db, &vault, None).unwrap();
        }
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn selected_piper_voice_uses_neutral_rate_and_only_known_local_models() {
        let dir = std::env::temp_dir().join(format!("vc-piper-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let model = dir.join("configured.onnx");
        let ryan = dir.join("en_US-ryan-medium.onnx");
        std::fs::write(&ryan, []).unwrap();
        assert_eq!(
            piper_model_for_speaker(&model, "configured"),
            Some(model.clone())
        );
        assert_eq!(
            piper_model_for_speaker(&model, "en_US-ryan-medium"),
            Some(ryan)
        );
        assert!(piper_model_for_speaker(&model, "es_ES-davefx-medium").is_none());
        assert!(piper_model_for_speaker(&model, "../other").is_none());
        let _ = std::fs::remove_dir_all(dir);

        let endpoint = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", endpoint.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (mut client, _) = endpoint.accept().await.unwrap();
            let mut bytes = Vec::new();
            let payload = loop {
                let mut buf = [0; 1024];
                let size = client.read(&mut buf).await.unwrap();
                assert!(size > 0 && bytes.len() < 8192);
                bytes.extend_from_slice(&buf[..size]);
                if let Some(start) = bytes.windows(4).position(|w| w == b"\r\n\r\n")
                    && let Ok(value) = serde_json::from_slice::<Value>(&bytes[start + 4..])
                {
                    break value;
                }
            };
            client
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n1234")
                .await
                .unwrap();
            payload
        });
        let pcm = piper_http_voice(&url, "Test only", "en_US-ryan-medium").await;
        assert_eq!(pcm.as_deref(), Some(b"1234".as_slice()));
        assert_eq!(
            server.await.unwrap(),
            json!({
                "text":"Test only", "voice":"en_US-ryan-medium", "speed":1.0
            })
        );
    }

    #[test]
    fn late_replies_keep_the_transcript_without_resuming_audio_or_call_state() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-voice-order-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();
        let start = || {
            engine
                .start_session(&db, &vault, None, None, Some("local_whisper_piper"))
                .unwrap()
                .state
                .session_id
                .unwrap()
        };
        let sid = start();
        let mut rx = engine.subscribe();
        let mut drain = || std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
        // Split each turn at the same boundary as the async coordinator.
        // Complete it on demand, without real audio, network requests or sleeps.
        let begin = |text: &str| {
            let mut st = engine.state.lock().unwrap();
            let (_, active, user_turn_id) = engine.begin_dispatch(&mut st, text, now_ms());
            assert!(active);
            VoiceDispatchResponse {
                action: "status_reply".into(),
                transcript: text.into(),
                spoken_response: format!("Answer to {text}"),
                user_turn_id,
                reply_turn_id: uuid::Uuid::new_v4().to_string(),
                user_created_at: ts_to_iso(now_ms()),
                reply_created_at: ts_to_iso(now_ms()),
                ..Default::default()
            }
        };
        let finish = |session: &str, reply| {
            engine.finish_dispatch(&db, session, true, None, reply, now_ms())
        };
        let transcript_only = |events: Vec<Value>| {
            assert_eq!(events.len(), 1, "Unexpected audio or state: {events:?}");
            assert_eq!(events[0]["type"], "voice.reply");
        };

        let old = begin("interrupted");
        engine.barge_in_inner(&db).unwrap();
        let counts: Vec<_> = drain()
            .into_iter()
            .filter_map(|frame| frame["bargeInCount"].as_u64())
            .collect();
        assert_eq!(counts, [0, 1, 1]);
        finish(&sid, old).unwrap();
        transcript_only(drain());
        let saved: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT payload_json FROM voice_events WHERE session_id=?1 AND kind='dispatch'",
                    [&sid],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let saved: Value = serde_json::from_str(&saved).unwrap();
        assert_eq!(saved["transcript"], "interrupted");
        assert_eq!(saved["spokenResponse"], "Answer to interrupted");

        for still_paused in [true, false] {
            let before_review = begin("before review");
            drain();
            engine
                .review_note(&sid, "note-1", "review_note_start")
                .unwrap();
            if !still_paused {
                engine
                    .review_note(&sid, "note-1", "review_note_end")
                    .unwrap();
            }
            finish(&sid, before_review).unwrap();
            transcript_only(drain());
            if still_paused {
                engine
                    .review_note(&sid, "note-1", "review_note_cancel")
                    .unwrap();
            }
        }

        let older = begin("older");
        let latest = begin("latest");
        drain();
        finish(&sid, older).unwrap();
        transcript_only(drain());
        assert_eq!(engine.state.lock().unwrap().session_state, "thinking");
        finish(&sid, latest).unwrap();
        let events = drain();
        assert_eq!(events.len(), 3);
        assert_eq!(events[1]["type"], "voice.tts_audio");
        assert_eq!(events[1]["text"], "Answer to latest");
        assert_eq!(events[2]["sessionState"], "listening");
        assert_eq!(events[2]["bargeInCount"], 1);

        let pending = begin("old call");
        engine.stop_session(&db, &vault, None).unwrap();
        drain();
        assert!(finish(&sid, pending.clone()).is_err());
        assert!(drain().is_empty());
        let replacement = start();
        let fresh = begin("new call");
        drain();
        assert!(finish(&sid, pending).is_err());
        assert!(drain().is_empty());
        finish(&replacement, fresh).unwrap();
        let events = drain();
        assert_eq!(events[1]["text"], "Answer to new call");
        assert_eq!(events[2]["bargeInCount"], 0);
        engine.stop_session(&db, &vault, None).unwrap();
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn voice_config_ssrf_barge_in_snapshot_and_shield_gated_dispatch() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-voice-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        vault
            .set_secret(
                "VOICE_TEST_SECRET",
                "voice-secret-token-777",
                Some("global"),
                None,
            )
            .unwrap();
        let engine = VoiceEngine::new();

        // SSRF check blocks non-loopback Whisper/Piper URL
        let ssrf = engine.update_config(
            &db,
            &vault,
            PatchVoiceConfig {
                local_whisper_url: Some("https://evil.example.com".into()),
                ..Default::default()
            },
        );
        assert!(matches!(ssrf, Err(VoiceError::SsrfBlocked(_))));

        // Valid config persists & clamps speed
        let updated = engine
            .update_config(
                &db,
                &vault,
                PatchVoiceConfig {
                    provider: Some("local_whisper_piper".into()),
                    speaker: Some("af_heart".into()),
                    speed: Some(1.25),
                    duplex: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(updated.config.provider, "local_whisper_piper");
        assert_eq!(updated.config.speaker, "af_heart");
        assert_eq!(updated.config.speed, 1.25);

        // Start session & barge-in
        let started = engine
            .start_session(&db, &vault, Some("proj_1"), None, None)
            .unwrap();
        assert!(started.state.active);
        assert_eq!(started.state.session_state, "listening");

        let barged = engine.barge_in(&db, &vault).unwrap();
        assert_eq!(barged.state.barge_in_count, 1);
        assert_eq!(barged.state.session_state, "listening");

        // External push intent is gated with Needs OK + secret scrubbed
        let gated = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_1".into()),
                    thread_id: None,
                    transcript: "Push voice-secret-token-777 to production now".into(),
                    gear: Some("VectoFlow".into()),
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(gated.action, "needs_ok_gated");
        let tri = gated.triage_item.unwrap();
        assert_eq!(tri.bucket, "Needs OK");
        assert!(!tri.summary.contains("voice-secret-token-777"));
        assert!(tri.summary.contains("***"));

        // Status readout answers from live snapshot
        let status_rep = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_1".into()),
                    thread_id: None,
                    transcript: "What's waiting on me and what's our quota status?".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(status_rep.action, "status_reply");
        assert!(status_rep.spoken_response.contains("Needs OK"));

        let stopped = engine.stop_session(&db, &vault, None).unwrap();
        assert!(!stopped.state.active);
        assert_eq!(stopped.state.session_state, "idle");
        assert!(!stopped.config.enabled);
        let card = stopped.transcript_card.unwrap();
        assert!(!card.turns.is_empty());
        let fetched = engine
            .get_session_transcript(&db, &vault, &card.session_id)
            .unwrap();
        assert_eq!(fetched.session_id, card.session_id);

        // WAV build + 16 kHz -> 24 kHz PCM resampler round-trip
        let samples_16k: Vec<u8> = (0..160i16)
            .flat_map(|i| (i.wrapping_mul(100)).to_le_bytes())
            .collect();
        let wav = pcm16_to_wav(&samples_16k, 16_000);
        let pcm24k = wav_to_pcm24k(&wav).unwrap();
        // 160 samples at 16 kHz = 10ms -> 240 samples at 24 kHz = 480 bytes
        assert_eq!(pcm24k.len(), 480);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn voice_orchestration_gear_client_actions_steering_and_quota_pacing() {
        let _adapter_mode = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-voice-orch-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();

        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO projects (id, name, path, created_at, updated_at)
                 VALUES ('proj_v1', 'Demo App', '/tmp/demo', ?1, ?1)",
                params![now],
            )?;
            c.execute(
                "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
                 VALUES ('thr_v1', 'proj_v1', 'Main', 'Quick', 'claude-sonnet-4-6', 'medium', 'Balanced', 'main', 'main', 'idle', 'Active', 'claude', ?1, ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        // 1. Mode switch (English + Spanish)
        let sw = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Switch to orchestrator mode".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(sw.action, "gear_changed");
        assert_eq!(
            sw.client_action,
            Some(json!({ "type": "set_gear", "gear": "Orchestrator" }))
        );
        let db_gear: String = db
            .with(|c| {
                Ok(
                    c.query_row("SELECT mode FROM threads WHERE id = 'thr_v1'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(db_gear, "Orchestrator");

        let sw_es = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Cambiar a modo rápido".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            sw_es.client_action,
            Some(json!({ "type": "set_gear", "gear": "Quick" }))
        );

        // 2. Browser, Screen, Panel, Settings client_action shapes
        let brw = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Open github.com in browser".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            brw.client_action,
            Some(json!({ "type": "open_browser", "url": "https://github.com" }))
        );

        let scr = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Inspect my screen please".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(scr.client_action, Some(json!({ "type": "inspect_screen" })));
        assert!(scr.spoken_response.contains("Choose Inspect PC screen"));
        assert!(brw.spoken_response.contains("choose Go"));

        let exp = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Expand right panel to full view".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            exp.client_action,
            Some(json!({ "type": "expand_panel", "expanded": true }))
        );

        let rst = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Exit full view and restore split view".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            rst.client_action,
            Some(json!({ "type": "expand_panel", "expanded": false }))
        );

        let pv = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Open password vault".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            pv.client_action,
            Some(json!({ "type": "open_settings", "section": "vault" }))
        );

        // 3. Idle task dispatch emits run_thread client_action
        let idle_task = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Review the readme file".into(),
                    gear: Some("Orchestrator".into()),
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(idle_task.action, "thread_dispatched");
        assert!(!idle_task.steered);
        assert_eq!(
            idle_task.client_action,
            Some(json!({
                "type": "run_thread",
                "threadId": "thr_v1",
                "prompt": "Review the readme file"
            }))
        );

        // 4. Mid-run live steering when a running row exists in runs
        db.with(|c| {
            c.execute(
                "INSERT INTO runs (id, project_id, thread_id, gear, provider, model, status, started_at)
                 VALUES ('run_live1', 'proj_v1', 'thr_v1', 'Orchestrator', 'claude', 'claude-sonnet-4-6', 'running', ?1)",
                params![now],
            )?;
            Ok(())
        })
        .unwrap();

        let steered = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Also check the dark theme contrast".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert!(steered.steered);
        assert_eq!(
            steered.spoken_response,
            "I queued that update for the next step in this conversation."
        );
        let queued = crate::commands::list_queued_steers(&db, "thr_v1");
        assert!(
            queued
                .iter()
                .any(|q| q.content.contains("dark theme contrast"))
        );

        // No implicit stop, cross-project steer, or cancellation of a sibling chat.
        assert!(!detect_stop_run_intent("do not stop the current run"));
        assert!(active_voice_run(&db, None, "proj_v1").unwrap().is_none());
        assert!(
            active_voice_run(&db, Some("thr_v1"), "elsewhere")
                .unwrap()
                .is_none()
        );
        let cancel_signal = engine.run_registry.register("run_live1");
        let mut events = engine.run_events.subscribe();

        // 5. Stop/cancel active run via voice
        let stopped = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "Stop the current run".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(stopped.action, "run_canceled");
        assert!(*cancel_signal.borrow());
        assert_eq!(events.try_recv().unwrap()["type"], "run.canceled");
        let run_status: String = db
            .with(|c| {
                Ok(
                    c.query_row("SELECT status FROM runs WHERE id = 'run_live1'", [], |r| {
                        r.get(0)
                    })?,
                )
            })
            .unwrap();
        assert_eq!(run_status, "canceled");

        // 6. Quota pacing spoken summary includes 5h + weekly + pace_note with no markdown
        let paced_plan = PlanQuota {
            provider: "claude".into(),
            label: "Claude".into(),
            status: "ok".into(),
            five_hour_used_pct: Some(68.0),
            five_hour_remaining_pct: Some(32.0),
            five_hour_reset_at: Some((Utc::now() + chrono::Duration::hours(2)).to_rfc3339()),
            weekly_used_pct: Some(41.0),
            weekly_remaining_pct: Some(59.0),
            weekly_reset_at: Some((Utc::now() + chrono::Duration::days(3)).to_rfc3339()),
            pacing: "fast".into(),
            detail: "Live".into(),
            pace_note: Some("At this pace, 5h window hits 100% in ~35m (before reset)".into()),
        };
        let raw_plan = serde_json::to_string(&paced_plan).unwrap();
        db.with(|c| {
            c.execute(
                "INSERT INTO quota_readings (provider, billing, status, plan_type, five_hour_used, weekly_used, raw_json, note, read_at)
                 VALUES ('claude', 'subscription', 'ok', '', 68.0, 41.0, ?1, 'Live', ?2)",
                params![raw_plan, now],
            )?;
            Ok(())
        })
        .unwrap();

        let q_rep = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
                    review_token: None,
                    target: None,
                    triage_item_id: None,
                    project_id: Some("proj_v1".into()),
                    thread_id: Some("thr_v1".into()),
                    transcript: "What are my quota limits and pacing?".into(),
                    gear: None,
                    require_confirm_on_external: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(q_rep.action, "status_reply");
        assert!(q_rep.spoken_response.contains("five-hour limit"));
        assert!(q_rep.spoken_response.contains("weekly limit"));
        assert!(q_rep.spoken_response.contains("35 minutes"));
        assert!(!q_rep.spoken_response.contains('`'));
        assert!(!q_rep.spoken_response.contains("**"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gemini_key_recognition_updates_flags_and_bridge_across_scopes() {
        let _adapter_mode = crate::adapters::override_test_adapter_mode(false);

        let dir = std::env::temp_dir().join(format!("vc-voice-gemkey-{}", uuid::Uuid::new_v4()));
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();
        let cfg = PersistedVoiceConfig {
            provider: "gemini_live".into(),
            ..Default::default()
        };

        let flags_before = engine.keychain_flags(&vault);
        assert!(!flags_before.gemini_live);
        let bridge_before = engine.bridge_info(&cfg, &flags_before);
        assert!(!bridge_before.ready);
        assert_eq!(bridge_before.transport, "browser_fallback");

        // Project-scoped Gemini key is recognized immediately across scopes
        vault
            .set_secret(
                "GEMINI_API_KEY",
                "AIzaSyProjectKeyTest1234",
                Some("project"),
                Some("proj_1"),
            )
            .unwrap();
        let flags_proj = engine.keychain_flags(&vault);
        assert!(flags_proj.gemini_live);
        assert_eq!(
            lookup_voice_key(&vault, &["GEMINI_API_KEY"]).as_deref(),
            Some("AIzaSyProjectKeyTest1234")
        );

        // Global Gemini key takes precedence over project-scoped key
        vault
            .set_secret(
                "GEMINI_API_KEY",
                "AIzaSyGlobalKeyTest5678",
                Some("global"),
                None,
            )
            .unwrap();
        let flags_global = engine.keychain_flags(&vault);
        assert!(flags_global.gemini_live);
        assert_eq!(
            lookup_voice_key(&vault, &["GEMINI_API_KEY"]).as_deref(),
            Some("AIzaSyGlobalKeyTest5678")
        );
        let bridge_after = engine.bridge_info(&cfg, &flags_global);
        assert!(bridge_after.ready);
        assert_eq!(bridge_after.transport, "gemini_live_ws");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gemini_live_outbound_frames_and_binary_json_decoding_work() {
        let masker = SecretMasker::new();
        masker.add_secret("secret_tok_999");

        let audio_frame = gemini_audio_frame(&[1u8, 2, 3, 4], 16_000);
        assert!(
            audio_frame
                .get("realtimeInput")
                .and_then(|r| r.get("audio"))
                .is_some()
        );
        assert!(audio_frame["realtimeInput"].get("mediaChunks").is_none());
        assert_eq!(
            audio_frame["realtimeInput"]["audio"]["mimeType"],
            "audio/pcm;rate=16000"
        );

        let commit_frame = gemini_commit_frame();
        assert_eq!(commit_frame["realtimeInput"]["audioStreamEnd"], json!(true));
        assert!(commit_frame.get("clientContent").is_none());

        // Google Gemini Live sends serverContent UTF-8 JSON inside Binary WebSocket frames
        let sample_pcm = vec![10u8, 20, 30, 40];
        let gem_bin = json!({
            "serverContent": {
                "inputTranscription": { "text": "Hello with secret_tok_999" },
                "outputTranscription": { "text": "Hi there!" },
                "modelTurn": {
                    "parts": [
                        {
                            "text": "**Thinking Process**\nInternal hidden reasoning that must never appear.",
                            "thought": true
                        },
                        {
                            "inlineData": {
                                "mimeType": "audio/pcm;rate=24000",
                                "data": B64.encode(&sample_pcm)
                            }
                        }
                    ]
                },
                "interrupted": true
            }
        })
        .to_string()
        .into_bytes();

        let decoded = decode_upstream_binary_or_text(&gem_bin, &masker);
        assert!(
            matches!(decoded.first(), Some(UpstreamVoiceOut::Transcript(t)) if t.contains("***") && !t.contains("secret_tok_999"))
        );
        assert!(
            decoded
                .iter()
                .any(|e| matches!(e, UpstreamVoiceOut::ReplyText(r) if r == "Hi there!"))
        );
        assert!(!decoded.iter().any(|e| matches!(e, UpstreamVoiceOut::ReplyText(r) if r.contains("Thinking Process") || r.contains("Internal hidden"))));
        assert!(
            decoded
                .iter()
                .any(|e| matches!(e, UpstreamVoiceOut::AudioPcm(p) if p == &sample_pcm))
        );
        assert!(
            decoded
                .iter()
                .any(|e| matches!(e, UpstreamVoiceOut::BargeInAck))
        );

        // Raw non-JSON binary PCM bytes still pass straight through untouched
        let raw_pcm = vec![0x11u8, 0x22, 0x33, 0x44];
        let decoded_pcm = decode_upstream_binary_or_text(&raw_pcm, &masker);
        assert_eq!(decoded_pcm.len(), 1);
        assert!(matches!(&decoded_pcm[0], UpstreamVoiceOut::AudioPcm(p) if p == &raw_pcm));
    }

    #[tokio::test]
    async fn gemini_4_live_model_and_voice_catalog_cover_all_voices() {
        assert_eq!(gemini_live_model(), "models/gemini-4-live");
        assert_eq!(
            gemini_thinking_config("models/gemini-4-live"),
            json!({ "thinkingLevel": "MINIMAL" })
        );
        assert_eq!(
            gemini_thinking_config("models/gemini-2.5-flash-native-audio-preview-12-2025"),
            json!({ "thinkingBudget": 0 })
        );

        let dir = std::env::temp_dir().join(format!("vc-voice-cat-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();

        let gem = engine.list_voices(&db, &vault, Some("gemini_live")).await;
        assert_eq!(gem.provider, "gemini_live");
        assert_eq!(gem.model, "models/gemini-4-live");
        assert_eq!(gem.voices.len(), 30);
        for required in ["Kore", "Puck", "Sulafat", "Zephyr", "Zubenelgenubi"] {
            assert!(
                gem.voices.iter().any(|v| v.id == required && v.classic),
                "missing classic Gemini voice {required}"
            );
        }

        let oai = engine
            .list_voices(&db, &vault, Some("openai_realtime"))
            .await;
        assert_eq!(oai.voices.len(), 10);
        assert!(oai.voices.iter().any(|v| v.id == "marin"));
        assert!(oai.voices.iter().any(|v| v.id == "cedar"));

        let xai = engine.list_voices(&db, &vault, Some("xai_realtime")).await;
        assert_eq!(xai.voices.len(), 5);
        assert!(xai.voices.iter().any(|v| v.id == "rex"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
