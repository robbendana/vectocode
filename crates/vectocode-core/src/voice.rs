mod coordinator;
pub use coordinator::WorkspaceCall;
mod local;
pub mod packs;
pub use packs::{kokoro_tier, shutdown_readers, sweep_orphaned_scratch_dirs};
mod wireframe;
mod workspace;
pub use workspace::{WorkspaceVoiceControl, realtime_request, session_request};
mod dispatch;
use dispatch::{detect_gear_switch, normalize_voice_text, resolve_or_create_voice_thread};
#[cfg(test)]
use dispatch::{active_voice_run, detect_stop_run_intent};
pub use dispatch::format_spoken_quota_briefing;
mod session;
mod upstream;
pub use upstream::{
    RealtimeUpstreamBridge, UpstreamVoiceCmd, UpstreamVoiceOut, is_safe_ws_localhost_url,
    pcm16_to_wav, synthesize_local_piper, transcribe_local_whisper, transcribe_wav, wav_to_pcm24k,
};
#[cfg(test)]
mod tests;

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
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc};
use tokio_tungstenite::tungstenite::Message as TungMsg;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

pub fn is_realtime_provider(provider: &str) -> bool {
    matches!(provider, "gemini_live" | "openai_realtime" | "xai_realtime")
}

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
    pub kokoro_tier: String,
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
type PreviewCacheKey = (String, String, String);
type PreviewCacheEntry = (std::time::Instant, String, String, Vec<u8>);
type PreviewCache = Arc<Mutex<HashMap<PreviewCacheKey, PreviewCacheEntry>>>;
type StoredTranscript = (String, i64, Option<i64>, i64, String, String, String);

#[derive(Clone)]
pub struct VoiceEngine {
    workspace: Arc<Mutex<workspace::Desk>>,
    run_registry: RunRegistry,
    run_events: broadcast::Sender<Value>,
    state: Arc<Mutex<VoiceRuntimeState>>,
    ws_tx: broadcast::Sender<Value>,
    gemini_voices_cache: CatalogCache,
    preview_cache: PreviewCache,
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
            preview_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Value> {
        self.ws_tx.subscribe()
    }

    pub fn emit(&self, event: Value) {
        let _ = self.ws_tx.send(event);
    }

}
