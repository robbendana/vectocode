use crate::adapters::{
    is_safe_local_endpoint_url, is_test_adapter_mode, kill_process_tree_by_pid_async,
};
use crate::db::{Db, now_ms};
use crate::orchestrator::{
    TriageItem, apply_triage_action, create_triage_item, infer_provider_for_model,
    list_triage_items,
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
    if !is_safe_local_endpoint_url(raw_url) {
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
        Some(h) => match h.parse::<std::net::IpAddr>() {
            Ok(ip) if ip.is_loopback() => vec![ip],
            _ => return false,
        },
        None => return false,
    };
    for ip in ips {
        let addr = std::net::SocketAddr::new(ip, port);
        if matches!(
            tokio::time::timeout(Duration::from_millis(35), tokio::net::TcpStream::connect(addr)).await,
            Ok(Ok(_))
        ) {
            return true;
        }
    }
    false
}

async fn local_voice_status_async(cfg: &PersistedVoiceConfig) -> (bool, bool, bool) {
    if is_test_adapter_mode() {
        return (true, true, true);
    }
    let piper_cli = matches!(
        (std::env::var("PIPER_BIN"), std::env::var("PIPER_VOICE_MODEL")),
        (Ok(bin), Ok(model))
            if !bin.trim().is_empty()
                && Path::new(model.trim()).is_file()
                && crate::adapters::which_bin(bin.trim())
    );
    let whisper_up = is_loopback_tcp_listening(&cfg.local_whisper_url).await;
    let piper_up = piper_cli || is_loopback_tcp_listening(&cfg.local_piper_url).await;
    (whisper_up && piper_up, whisper_up, piper_up)
}

fn local_voice_status(cfg: &PersistedVoiceConfig) -> (bool, bool, bool) {
    if is_test_adapter_mode() {
        return (true, true, true);
    }
    let cfg_c = cfg.clone();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map(|rt| rt.block_on(local_voice_status_async(&cfg_c)))
            .unwrap_or((false, false, false))
    })
    .join()
    .unwrap_or((false, false, false))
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
#[serde(rename_all = "camelCase")]
pub struct PersistedVoiceConfig {
    pub enabled: bool,
    pub provider: String,
    pub duplex: bool,
    pub speaker: String,
    pub speed: f64,
    pub local_whisper_url: String,
    pub local_piper_url: String,
}

impl Default for PersistedVoiceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: "gemini_live".to_string(),
            duplex: true,
            speaker: "Kore".to_string(),
            speed: 1.0,
            local_whisper_url: "http://127.0.0.1:8178".to_string(),
            local_piper_url: "http://127.0.0.1:5000".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceConfigView {
    pub enabled: bool,
    pub provider: String,
    pub duplex: bool,
    pub speaker: String,
    pub speed: f64,
    pub local_whisper_url: String,
    pub local_piper_url: String,
    pub keychain_configured: KeychainVoiceFlags,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceRuntimeState {
    pub active: bool,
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
    ("es_ES-davefx-medium", "Davefx (Spanish Spain)", "male", "es-ES"),
    ("es_MX-claude-high", "Claude (Spanish Mexico)", "female", "es-MX"),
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
    let clean = if short_desc.is_empty() { persona.trim() } else { short_desc };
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
    pub enabled: Option<bool>,
    pub provider: Option<String>,
    pub duplex: Option<bool>,
    pub speaker: Option<String>,
    pub speed: Option<f64>,
    pub local_whisper_url: Option<String>,
    pub local_piper_url: Option<String>,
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
pub struct VoiceDispatchRequest {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceDispatchResponse {
    pub action: String,
    pub spoken_response: String,
    pub thread_id: Option<String>,
    pub triage_item: Option<TriageItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_action: Option<Value>,
    #[serde(default)]
    pub steered: bool,
}

#[derive(Clone)]
pub struct VoiceEngine {
    state: Arc<Mutex<VoiceRuntimeState>>,
    ws_tx: broadcast::Sender<Value>,
    gemini_voices_cache: Arc<Mutex<Option<(std::time::Instant, Vec<VoiceOption>)>>>,
}

impl Default for VoiceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceEngine {
    pub fn new() -> Self {
        let (ws_tx, _) = broadcast::channel(256);
        Self {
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
                .and_then(|s| serde_json::from_str::<PersistedVoiceConfig>(&s).ok())
                .unwrap_or_default())
        })
        .unwrap_or_default()
    }

    fn save_config(&self, db: &Db, cfg: &PersistedVoiceConfig) -> VoiceResult<()> {
        let raw = serde_json::to_string(cfg).unwrap_or_else(|_| "{}".into());
        let now = now_ms();
        db.with(|c| {
            c.execute(
                "INSERT INTO voice_config (id, config_json, updated_at) VALUES (1, ?1, ?2)
                 ON CONFLICT(id) DO UPDATE SET config_json = ?1, updated_at = ?2",
                params![raw, now],
            )?;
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
            local_whisper_piper: local_voice_status(&PersistedVoiceConfig::default()).0,
        }
    }

    pub async fn status_async(&self, db: &Db, vault: &SecretVault) -> VoiceStatusResponse {
        let cfg = self.load_config(db);
        let (local_ready, whisper_up, piper_up) = local_voice_status_async(&cfg).await;
        let mut flags = KeychainVoiceFlags {
            gemini_live: lookup_voice_key(
                vault,
                &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"],
            )
            .is_some(),
            openai_realtime: lookup_voice_key(vault, &["OPENAI_API_KEY"]).is_some(),
            xai_realtime: lookup_voice_key(vault, &["XAI_API_KEY"]).is_some(),
            local_whisper_piper: local_ready,
        };
        let bridge = if cfg.provider == "local_whisper_piper" {
            self.local_bridge_info(&cfg, local_ready, whisper_up, piper_up)
        } else {
            self.bridge_info(&cfg, &flags)
        };
        flags.local_whisper_piper = local_ready;
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        VoiceStatusResponse {
            config: VoiceConfigView {
                enabled: cfg.enabled,
                provider: cfg.provider,
                duplex: cfg.duplex,
                speaker: cfg.speaker,
                speed: cfg.speed,
                local_whisper_url: cfg.local_whisper_url,
                local_piper_url: cfg.local_piper_url,
                keychain_configured: flags,
            },
            state: st,
            bridge,
            transcript_card: None,
        }
    }

    fn local_bridge_info(
        &self,
        cfg: &PersistedVoiceConfig,
        ready: bool,
        whisper_up: bool,
        piper_up: bool,
    ) -> VoiceBridgeInfo {
        VoiceBridgeInfo {
            transport: if ready {
                "local_whisper_piper_http"
            } else {
                "browser_fallback"
            }
            .into(),
            ready,
            sample_rate: 24_000,
            detail: if is_test_adapter_mode() {
                format!(
                    "Local $0 Whisper ({}) + Piper ({}) 24 kHz PCM bridge ready",
                    cfg.local_whisper_url, cfg.local_piper_url
                )
            } else if ready {
                format!(
                    "Local Whisper ({}) and Piper ({}) running on this computer",
                    cfg.local_whisper_url, cfg.local_piper_url
                )
            } else if !whisper_up && !piper_up {
                "Local Whisper and Piper aren't installed or running on this computer yet — using your browser's built-in voice for now".into()
            } else if !piper_up {
                "Piper speech output isn't running on this computer yet — using browser voice for replies".into()
            } else {
                "Local Whisper speech input isn't running on this computer yet — using browser voice for listening".into()
            },
        }
    }

    pub fn bridge_info(&self, cfg: &PersistedVoiceConfig, flags: &KeychainVoiceFlags) -> VoiceBridgeInfo {
        let test_mode = is_test_adapter_mode();
        let has_override = test_mode
            && std::env::var("VECTOCODE_VOICE_UPSTREAM_URL")
                .ok()
                .is_some_and(|u| is_safe_ws_localhost_url(&u));
        match cfg.provider.as_str() {
            "gemini_live" => {
                let ready = flags.gemini_live || has_override || test_mode;
                VoiceBridgeInfo {
                    transport: if ready { "gemini_live_ws" } else { "browser_fallback" }.into(),
                    ready,
                    sample_rate: 24_000,
                    detail: if flags.gemini_live || has_override {
                        "Ready for 24 kHz PCM duplex streaming via Gemini 4 Live".into()
                    } else if test_mode {
                        "Gemini 4 Live WebSocket ready (test adapter mode)".into()
                    } else {
                        "Add GEMINI_API_KEY in Keychain Vault for Gemini 4 Live (using browser fallback)".into()
                    },
                }
            }
            "openai_realtime" => {
                let ready = flags.openai_realtime || has_override || test_mode;
                VoiceBridgeInfo {
                    transport: if ready { "openai_realtime_ws" } else { "browser_fallback" }.into(),
                    ready,
                    sample_rate: 24_000,
                    detail: if flags.openai_realtime || has_override {
                        "Ready for 24 kHz PCM duplex streaming via OpenAI Realtime WebSocket".into()
                    } else if test_mode {
                        "OpenAI Realtime WebSocket ready (test adapter mode)".into()
                    } else {
                        "Add OPENAI_API_KEY in Keychain Vault for OpenAI Realtime WS (using browser fallback)".into()
                    },
                }
            }
            "xai_realtime" => {
                let ready = flags.xai_realtime || has_override || test_mode;
                VoiceBridgeInfo {
                    transport: if ready { "xai_realtime_ws" } else { "browser_fallback" }.into(),
                    ready,
                    sample_rate: 24_000,
                    detail: if flags.xai_realtime || has_override {
                        "Ready for 24 kHz PCM duplex streaming via xAI Realtime WebSocket".into()
                    } else if test_mode {
                        "xAI Realtime WebSocket ready (test adapter mode)".into()
                    } else {
                        "Add XAI_API_KEY in Keychain Vault for xAI Realtime WS (using browser fallback)".into()
                    },
                }
            }
            "local_whisper_piper" => {
                let (ready, whisper_up, piper_up) = local_voice_status(cfg);
                self.local_bridge_info(cfg, ready, whisper_up, piper_up)
            }
            _ => VoiceBridgeInfo {
                transport: "browser_fallback".into(),
                ready: true,
                sample_rate: 24_000,
                detail: "Browser SpeechRecognition + SpeechSynthesis fallback".into(),
            },
        }
    }

    pub fn status(&self, db: &Db, vault: &SecretVault) -> VoiceStatusResponse {
        let cfg = self.load_config(db);
        let mut flags = self.keychain_flags(vault);
        let (local_ready, _, _) = local_voice_status(&cfg);
        flags.local_whisper_piper = local_ready;
        let bridge = self.bridge_info(&cfg, &flags);
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        VoiceStatusResponse {
            config: VoiceConfigView {
                enabled: cfg.enabled,
                provider: cfg.provider,
                duplex: cfg.duplex,
                speaker: cfg.speaker,
                speed: cfg.speed,
                local_whisper_url: cfg.local_whisper_url,
                local_piper_url: cfg.local_piper_url,
                keychain_configured: flags,
            },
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
                    model: "gpt-4o-realtime-preview".into(),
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
            _ => {
                let voices: Vec<VoiceOption> = LOCAL_PIPER_VOICES
                    .iter()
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

    pub fn update_config(
        &self,
        db: &Db,
        vault: &SecretVault,
        patch: PatchVoiceConfig,
    ) -> VoiceResult<VoiceStatusResponse> {
        let mut cfg = self.load_config(db);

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
            cfg.provider = norm;
        }
        if let Some(duplex) = patch.duplex {
            cfg.duplex = duplex;
        }
        if let Some(ref speaker) = patch.speaker {
            let trimmed = speaker.trim();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return Err(VoiceError::Invalid(
                    "Speaker name must be between 1 and 64 characters.".into(),
                ));
            }
            cfg.speaker = trimmed.to_string();
        }
        if let Some(speed) = patch.speed {
            if !speed.is_finite() {
                return Err(VoiceError::Invalid("Voice speed must be a finite number.".into()));
            }
            cfg.speed = (speed.clamp(0.75, 1.75) * 100.0).round() / 100.0;
        }
        if let Some(ref url) = patch.local_whisper_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() && !is_safe_local_endpoint_url(trimmed) {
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
            if !trimmed.is_empty() && !is_safe_local_endpoint_url(trimmed) {
                return Err(VoiceError::SsrfBlocked(
                    "localPiperUrl must point to localhost / 127.0.0.1 / [::1] only.".into(),
                ));
            }
            if !trimmed.is_empty() {
                cfg.local_piper_url = trimmed.to_string();
            }
        }

        self.save_config(db, &cfg)?;
        Ok(self.status(db, vault))
    }

    pub async fn update_config_async(
        &self,
        db: &Db,
        vault: &SecretVault,
        patch: PatchVoiceConfig,
    ) -> VoiceResult<VoiceStatusResponse> {
        let mut cfg = self.load_config(db);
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
            cfg.provider = norm;
        }
        if let Some(duplex) = patch.duplex {
            cfg.duplex = duplex;
        }
        if let Some(ref speaker) = patch.speaker {
            let trimmed = speaker.trim();
            if trimmed.is_empty() || trimmed.len() > 64 {
                return Err(VoiceError::Invalid(
                    "Speaker name must be between 1 and 64 characters.".into(),
                ));
            }
            cfg.speaker = trimmed.to_string();
        }
        if let Some(speed) = patch.speed {
            if !speed.is_finite() {
                return Err(VoiceError::Invalid("Voice speed must be a finite number.".into()));
            }
            cfg.speed = (speed.clamp(0.75, 1.75) * 100.0).round() / 100.0;
        }
        if let Some(ref url) = patch.local_whisper_url {
            let trimmed = url.trim();
            if !trimmed.is_empty() && !is_safe_local_endpoint_url(trimmed) {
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
            if !trimmed.is_empty() && !is_safe_local_endpoint_url(trimmed) {
                return Err(VoiceError::SsrfBlocked(
                    "localPiperUrl must point to localhost / 127.0.0.1 / [::1] only.".into(),
                ));
            }
            if !trimmed.is_empty() {
                cfg.local_piper_url = trimmed.to_string();
            }
        }
        self.save_config(db, &cfg)?;
        Ok(self.status_async(db, vault).await)
    }

    pub async fn start_session_async(
        &self,
        db: &Db,
        vault: &SecretVault,
        project_id: Option<&str>,
        thread_id: Option<&str>,
        provider_override: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        let mut resp = self.start_session_inner(db, vault, project_id, thread_id, provider_override)?;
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
        let mut resp = self.start_session_inner(db, vault, project_id, thread_id, provider_override)?;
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
        let mut cfg = self.load_config(db);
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
            cfg.provider = norm;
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

        cfg.enabled = true;
        self.save_config(db, &cfg)?;

        let session_id = format!("vs_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
        let now = now_ms();
        let pid = project_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let tid_clean = thread_id.map(str::trim).unwrap_or("");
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
                    json!({ "provider": cfg.provider, "duplex": cfg.duplex }).to_string(),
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
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.active = true;
            st.session_id = Some(session_id.clone());
            st.session_state = "listening".to_string();
            st.active_project_id = pid;
            st.updated_at = ts_to_iso(now);
            st.barge_in_count
        };

        self.emit(json!({
            "type": "voice.state",
            "sessionState": "listening",
            "active": true,
            "bargeInCount": barge_count
        }));

        let fresh_st = self.state.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Ok(VoiceStatusResponse {
            config: VoiceConfigView {
                enabled: cfg.enabled,
                provider: cfg.provider,
                duplex: cfg.duplex,
                speaker: cfg.speaker,
                speed: cfg.speed,
                local_whisper_url: cfg.local_whisper_url,
                local_piper_url: cfg.local_piper_url,
                keychain_configured: flags,
            },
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
        let card = self.stop_session_inner(db, vault, thread_id)?;
        let mut resp = self.status_async(db, vault).await;
        resp.transcript_card = Some(card);
        Ok(resp)
    }

    pub fn stop_session(
        &self,
        db: &Db,
        vault: &SecretVault,
        thread_id: Option<&str>,
    ) -> VoiceResult<VoiceStatusResponse> {
        let card = self.stop_session_inner(db, vault, thread_id)?;
        let mut resp = self.status(db, vault);
        resp.transcript_card = Some(card);
        Ok(resp)
    }

    fn stop_session_inner(
        &self,
        db: &Db,
        vault: &SecretVault,
        thread_id: Option<&str>,
    ) -> VoiceResult<VoiceTranscriptCard> {
        let now = now_ms();
        let masker = vault.masker();
        let mut cfg = self.load_config(db);
        cfg.enabled = false;
        self.save_config(db, &cfg)?;

        let (old_sid, barge_count, last_tr, last_rep) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let prev = st.session_id.take();
            let lt = st.last_transcript.clone();
            let lr = st.last_reply.clone();
            st.active = false;
            st.session_state = "idle".to_string();
            st.updated_at = ts_to_iso(now);
            (prev, st.barge_in_count, lt, lr)
        };

        let sid = old_sid.unwrap_or_else(|| {
            format!("vs_{}", &uuid::Uuid::new_v4().simple().to_string()[..8])
        });

        let (started_ms, provider_name): (i64, String) = db
            .with(|c| {
                let row: Option<(i64, String)> = c
                    .query_row(
                        "SELECT started_at, provider FROM voice_sessions WHERE id = ?1",
                        params![sid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                Ok(row.unwrap_or((now, cfg.provider.clone())))
            })
            .unwrap_or((now, cfg.provider.clone()));

        // Build turn-by-turn transcript from voice_events (dispatch records)
        let mut turns: Vec<VoiceTurn> = Vec::new();
        let events: Vec<(String, i64)> = db
            .with(|c| {
                let mut stmt = c.prepare(
                    "SELECT payload_json, created_at FROM voice_events
                     WHERE session_id = ?1 AND kind = 'dispatch' ORDER BY id ASC",
                )?;
                let rows = stmt
                    .query_map(params![sid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .unwrap_or_default();

        for (payload_str, ts) in events {
            if let Ok(v) = serde_json::from_str::<Value>(&payload_str) {
                let iso = ts_to_iso(ts);
                if let Some(u) = v["transcript"].as_str().filter(|s| !s.trim().is_empty()) {
                    turns.push(VoiceTurn {
                        role: "user".to_string(),
                        text: masker.mask(u.trim()),
                        timestamp: iso.clone(),
                    });
                }
                if let Some(a) = v["spokenResponse"].as_str().filter(|s| !s.trim().is_empty()) {
                    turns.push(VoiceTurn {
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
                    role: "user".to_string(),
                    text: masker.mask(last_tr.trim()),
                    timestamp: iso.clone(),
                });
            }
            if !last_rep.trim().is_empty() {
                turns.push(VoiceTurn {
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
            "local_whisper_piper" => "Local Whisper + Piper",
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
        let tid_clean = thread_id.map(str::trim).unwrap_or("");

        let _ = db.with(|c| {
            let updated = c.execute(
                "UPDATE voice_sessions
                 SET status = 'idle', ended_at = ?1, duration_sec = ?2, summary_title = ?3,
                     bullets_json = ?4, turns_json = ?5, thread_id = ?6
                 WHERE id = ?7",
                params![now, duration_sec, summary_title, bullets_json, turns_json, tid_clean, sid],
            )?;
            if updated == 0 {
                c.execute(
                    "INSERT INTO voice_sessions (id, project_id, provider, speaker, speed, duplex, status, barge_in_count, started_at, ended_at, duration_sec, summary_title, bullets_json, turns_json, thread_id)
                     VALUES (?1, '', ?2, ?3, ?4, ?5, 'idle', ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                    params![
                        sid,
                        provider_name,
                        cfg.speaker,
                        cfg.speed,
                        if cfg.duplex { 1 } else { 0 },
                        barge_count as i64,
                        started_ms,
                        now,
                        duration_sec,
                        summary_title,
                        bullets_json,
                        turns_json,
                        tid_clean
                    ],
                )?;
            }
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
        });

        self.emit(json!({
            "type": "voice.state",
            "sessionState": "idle",
            "active": false,
            "bargeInCount": barge_count
        }));

        Ok(card)
    }

    pub fn get_session_transcript(
        &self,
        db: &Db,
        vault: &SecretVault,
        session_id: &str,
    ) -> VoiceResult<VoiceTranscriptCard> {
        let masker = vault.masker();
        let row: Option<(String, i64, Option<i64>, i64, String, String, String)> = db.with(|c| {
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

    pub async fn barge_in_async(&self, db: &Db, vault: &SecretVault) -> VoiceResult<VoiceStatusResponse> {
        self.barge_in_inner(db)?;
        Ok(self.status_async(db, vault).await)
    }

    pub fn barge_in(&self, db: &Db, vault: &SecretVault) -> VoiceResult<VoiceStatusResponse> {
        self.barge_in_inner(db)?;
        Ok(self.status(db, vault))
    }

    fn barge_in_inner(&self, db: &Db) -> VoiceResult<()> {
        let now = now_ms();
        let (sid, active, barge_count) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !st.active {
                st.active = true;
                if st.session_id.is_none() {
                    st.session_id = Some(format!(
                        "vs_{}",
                        &uuid::Uuid::new_v4().simple().to_string()[..8]
                    ));
                }
            }
            st.barge_in_count += 1;
            st.session_state = "listening".to_string();
            st.updated_at = ts_to_iso(now);
            (
                st.session_id.clone().unwrap_or_default(),
                st.active,
                st.barge_in_count,
            )
        };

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
            "bargeInCount": barge_count
        }));
        self.emit(json!({
            "type": "voice.state",
            "sessionState": "listening",
            "active": active,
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
            return Err(VoiceError::Invalid("Voice transcript cannot be empty.".into()));
        }
        let transcript = masker.mask(raw_trimmed);
        let norm = normalize_voice_text(&transcript);

        let now = now_ms();
        let (sid, active, barge_count) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.last_transcript = transcript.clone();
            if st.active {
                st.session_state = "thinking".to_string();
            }
            st.updated_at = ts_to_iso(now);
            (
                st.session_id.clone().unwrap_or_default(),
                st.active,
                st.barge_in_count,
            )
        };

        self.emit(json!({ "type": "voice.transcript", "text": transcript }));
        if active {
            self.emit(json!({
                "type": "voice.state",
                "sessionState": "thinking",
                "active": true,
                "bargeInCount": barge_count
            }));
        }

        let pid = req
            .project_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let project_root: Option<PathBuf> = pid.as_deref().and_then(|p| {
            db.with(|c| {
                Ok(c.query_row("SELECT path FROM projects WHERE id = ?1", params![p], |r| {
                    r.get::<_, String>(0)
                })
                .ok()
                .map(PathBuf::from))
            })
            .ok()
            .flatten()
        });

        let resolved = settings.resolve(pid.as_deref(), project_root.as_deref());
        let shield_mode = resolved.effective["shieldMode"]
            .as_str()
            .unwrap_or("Balanced")
            .to_string();

        let is_external_or_risky = [
            "push",
            "deploy",
            "publish",
            "merge to main",
            "merge into main",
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

        let response = if detect_stop_run_intent(&norm) {
            let canceled_tid = cancel_active_run_in_db(db, req.thread_id.as_deref());
            match canceled_tid {
                Some(tid) => VoiceDispatchResponse {
                    action: "run_canceled".to_string(),
                    spoken_response: "Stopped the active run.".to_string(),
                    thread_id: Some(tid.clone()),
                    triage_item: None,
                    client_action: Some(json!({ "type": "stop_run", "threadId": tid })),
                    steered: false,
                },
                None => VoiceDispatchResponse {
                    action: "run_canceled".to_string(),
                    spoken_response: "There is no active run right now.".to_string(),
                    thread_id: req.thread_id.clone(),
                    triage_item: None,
                    client_action: None,
                    steered: false,
                },
            }
        } else if let Some(gear) = detect_gear_switch(&norm) {
            if let Some(tid) = req
                .thread_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let _ = db.with(|c| {
                    c.execute(
                        "UPDATE threads SET mode = ?1, updated_at = ?2 WHERE id = ?3",
                        params![gear, now_ms(), tid],
                    )?;
                    Ok(())
                });
            }
            VoiceDispatchResponse {
                action: "gear_changed".to_string(),
                spoken_response: format!("Switched to {gear} mode."),
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(json!({ "type": "set_gear", "gear": gear })),
                steered: false,
            }
        } else if let Some((client_action, spoken)) =
            detect_client_control_intent(&transcript, &norm, &masker)
        {
            VoiceDispatchResponse {
                action: "client_action".to_string(),
                spoken_response: spoken,
                thread_id: req.thread_id.clone(),
                triage_item: None,
                client_action: Some(client_action),
                steered: false,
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
            }
        } else if let Some(decision) = detect_triage_decision(&norm) {
            let pending = list_triage_items(db, pid.as_deref())
                .unwrap_or_default()
                .into_iter()
                .find(|i| i.bucket == "Needs OK" && i.status == "pending")
                .or_else(|| {
                    list_triage_items(db, None)
                        .unwrap_or_default()
                        .into_iter()
                        .find(|i| i.bucket == "Needs OK" && i.status == "pending")
                });
            if let Some(item) = pending {
                let updated = apply_triage_action(db, &item.id, decision, "")
                    .unwrap_or(item);
                self.emit(json!({ "type": "voice.triage_alert", "triageItem": updated }));
                let spoken = if decision == "approve" {
                    masker.mask(&format!(
                        "Approved {} and moved it to Ready to Ship.",
                        updated.title
                    ))
                } else {
                    masker.mask(&format!("Rejected {}.", updated.title))
                };
                VoiceDispatchResponse {
                    action: if decision == "approve" {
                        "triage_approved".to_string()
                    } else {
                        "triage_rejected".to_string()
                    },
                    spoken_response: spoken,
                    thread_id: req.thread_id.clone(),
                    triage_item: Some(updated),
                    client_action: None,
                    steered: false,
                }
            } else {
                VoiceDispatchResponse {
                    action: "triage_none".to_string(),
                    spoken_response: "There are no pending Needs OK items right now.".to_string(),
                    thread_id: req.thread_id.clone(),
                    triage_item: None,
                    client_action: None,
                    steered: false,
                }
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
                "claude",
                "main",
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
            }
        } else {
            // Check whether the active thread currently has a live running job -> mid-run steer
            let target_pid = pid.clone().unwrap_or_else(|| "default".to_string());
            let running_tid = find_running_thread_id(db, req.thread_id.as_deref(), &target_pid);
            if let Some(active_tid) = running_tid {
                let _ = crate::commands::queue_steer_message(db, &active_tid, &transcript);
                VoiceDispatchResponse {
                    action: "run_steered".to_string(),
                    spoken_response: "Got it — I steered the active run with that update."
                        .to_string(),
                    thread_id: Some(active_tid),
                    triage_item: None,
                    client_action: None,
                    steered: true,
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
                    .unwrap_or("VectoFlow");
                let model = resolved.effective["model"]
                    .as_str()
                    .unwrap_or("claude-sonnet-4-6");
                let effort = resolved.effective["effort"].as_str().unwrap_or("medium");

                let tid = resolve_or_create_voice_thread(
                    db,
                    req.thread_id.as_deref(),
                    &target_pid,
                    gear,
                    model,
                    effort,
                    &shield_mode,
                )?;

                let spoken = masker.mask(&format!("Sent to {gear} on your active thread."));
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
                }
            }
        };

        let finish_ms = now_ms();
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.last_reply = response.spoken_response.clone();
            if st.active {
                st.session_state = "listening".to_string();
            }
            st.updated_at = ts_to_iso(finish_ms);
        }

        let _ = db.with(|c| {
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, ?2, 'dispatch', ?3, ?4)",
                params![
                    sid,
                    pid.as_deref().unwrap_or(""),
                    json!({
                        "action": response.action,
                        "transcript": transcript,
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
            "action": response.action,
            "text": response.spoken_response,
            "threadId": response.thread_id,
            "steered": response.steered
        });
        if let Some(ref ca) = response.client_action {
            reply_ev["clientAction"] = ca.clone();
        }
        self.emit(reply_ev);
        self.emit(json!({
            "type": "voice.tts_audio",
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
                "bargeInCount": barge_count
            }));
        }

        Ok(response)
    }

    pub fn record_realtime_turn(&self, db: &Db, vault: &SecretVault, speaker: &str, text: &str) {
        let masker = vault.masker();
        let cleaned = masker.mask(text.trim());
        let trimmed = cleaned.trim();
        if trimmed.is_empty() {
            return;
        }
        let now = now_ms();
        let (sid, pid) = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(sid) = st.session_id.clone() else {
                return;
            };
            if speaker == "user" {
                st.last_transcript = trimmed.to_string();
            } else {
                st.last_reply = trimmed.to_string();
            }
            st.updated_at = ts_to_iso(now);
            (sid, st.active_project_id.clone().unwrap_or_default())
        };
        let payload = if speaker == "user" {
            json!({ "action": "realtime_turn", "transcript": trimmed })
        } else {
            json!({ "action": "realtime_reply", "spokenResponse": trimmed })
        };
        let _ = db.with(|c| {
            c.execute(
                "INSERT INTO voice_events (session_id, project_id, kind, payload_json, created_at)
                 VALUES (?1, ?2, 'dispatch', ?3, ?4)",
                params![sid, pid, payload.to_string(), now],
            )?;
            Ok(())
        });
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
    .iter()
    .any(|kw| norm.contains(kw))
}

fn cancel_active_run_in_db(db: &Db, thread_id: Option<&str>) -> Option<String> {
    let now = now_ms();
    db.with(|c| {
        let target: Option<(String, String)> = if let Some(tid) =
            thread_id.map(str::trim).filter(|s| !s.is_empty())
        {
            c.query_row(
                "SELECT id, thread_id FROM runs WHERE thread_id = ?1 AND status = 'running' ORDER BY started_at DESC LIMIT 1",
                params![tid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
        } else {
            c.query_row(
                "SELECT id, thread_id FROM runs WHERE status = 'running' ORDER BY started_at DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
        };
        if let Some((run_id, tid)) = target {
            c.execute(
                "UPDATE runs SET status = 'canceled', finished_at = COALESCE(finished_at, ?1) WHERE id = ?2",
                params![now, run_id],
            )?;
            c.execute(
                "UPDATE threads SET status = 'idle', updated_at = ?1 WHERE id = ?2",
                params![now, tid],
            )?;
            Ok(Some(tid))
        } else {
            Ok(None)
        }
    })
    .ok()
    .flatten()
}

fn detect_gear_switch(norm: &str) -> Option<&'static str> {
    if [
        "switch to orchestrator",
        "orchestrator mode",
        "use orchestrator",
        "activate orchestrator",
        "modo orquestador",
        "cambiar a orquestador",
        "usar orquestador",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some("Orchestrator");
    }
    if [
        "switch to hive",
        "use hive mode",
        "hive mode",
        "vectohive mode",
        "switch to vectohive",
        "use vectohive",
        "modo hive",
        "modo colmena",
        "modo vectohive",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some("VectoHive");
    }
    if [
        "switch to flow",
        "use flow mode",
        "flow mode",
        "vectoflow mode",
        "switch to vectoflow",
        "use vectoflow",
        "modo flow",
        "modo flujo",
        "modo vectoflow",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some("VectoFlow");
    }
    if [
        "switch to quick",
        "use quick mode",
        "quick mode",
        "modo rapido",
        "cambiar a rapido",
        "usar modo rapido",
    ]
    .iter()
    .any(|kw| norm.contains(kw))
    {
        return Some("Quick");
    }
    None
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
                && parts
                    .iter()
                    .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == ':'))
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

fn detect_client_control_intent(
    transcript: &str,
    norm: &str,
    masker: &SecretMasker,
) -> Option<(Value, String)> {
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
            "Looking at your screen now.".to_string(),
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
            let display = url
                .trim_start_matches("https://")
                .trim_start_matches("http://");
            masker.mask(&format!("Opening {display} in the built-in browser."))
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
    if [
        "open connectors",
        "open integrations",
        "abrir conectores",
    ]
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
    let trimmed = norm.trim_matches(|c: char| !c.is_alphanumeric() && c != ' ');
    if matches!(
        trimmed,
        "approve" | "yes approve" | "approve it" | "approve that" | "aprueba" | "aprobar" | "si aprueba" | "dale ok"
    ) || [
        "approve pending",
        "approve the pending",
        "approve needs ok",
        "approve that request",
        "approve the request",
        "aprueba el pendiente",
        "aprobar pendiente",
    ]
    .iter()
    .any(|kw| trimmed.contains(kw))
    {
        return Some("approve");
    }
    if matches!(
        trimmed,
        "reject" | "no reject" | "reject it" | "reject that" | "rechaza" | "rechazar"
    ) || [
        "reject pending",
        "reject the pending",
        "reject needs ok",
        "reject that request",
        "reject the request",
        "rechaza el pendiente",
        "rechazar pendiente",
    ]
    .iter()
    .any(|kw| trimmed.contains(kw))
    {
        return Some("reject");
    }
    None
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

fn find_running_thread_id(
    db: &Db,
    requested_tid: Option<&str>,
    project_id: &str,
) -> Option<String> {
    if let Some(tid) = requested_tid.map(str::trim).filter(|s| !s.is_empty()) {
        let is_running: bool = db
            .with(|c| {
                let cnt: i64 = c.query_row(
                    "SELECT COUNT(*) FROM runs WHERE thread_id = ?1 AND status = 'running'",
                    params![tid],
                    |r| r.get(0),
                )?;
                Ok(cnt > 0)
            })
            .unwrap_or(false);
        if is_running {
            return Some(tid.to_string());
        }
        return None;
    }
    db.with(|c| {
        c.query_row(
            "SELECT thread_id FROM runs WHERE project_id = ?1 AND status = 'running' ORDER BY started_at DESC LIMIT 1",
            params![project_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(Into::into)
    })
    .ok()
    .flatten()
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
    .filter(|g| matches!(g.as_str(), "Quick" | "VectoFlow" | "Orchestrator" | "VectoHive"))
}

fn resolve_or_create_voice_thread(
    db: &Db,
    requested_tid: Option<&str>,
    project_id: &str,
    gear: &str,
    model: &str,
    effort: &str,
    shield: &str,
) -> VoiceResult<String> {
    if let Some(tid) = requested_tid.map(str::trim).filter(|s| !s.is_empty()) {
        let exists: bool = db.with(|c| {
            Ok(c.query_row("SELECT 1 FROM threads WHERE id = ?1", params![tid], |_| {
                Ok(true)
            })
            .optional()?
            .unwrap_or(false))
        })?;
        if exists {
            return Ok(tid.to_string());
        }
    }
    let existing: Option<String> = db.with(|c| {
        c.query_row(
            "SELECT id FROM threads WHERE project_id = ?1 AND archived = 0 ORDER BY updated_at DESC LIMIT 1",
            params![project_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(Into::into)
    })?;
    if let Some(tid) = existing {
        return Ok(tid);
    }
    let new_id = format!("thr_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let provider = infer_provider_for_model(model, None);
    db.with(|c| {
        c.execute(
            "INSERT INTO threads (id, project_id, title, mode, model, effort, shield_mode, worktree_path, branch, status, triage_status, provider, created_at, updated_at)
             VALUES (?1, ?2, 'Voice Coordinator', ?3, ?4, ?5, ?6, 'main', 'main', 'idle', 'Active', ?8, ?7, ?7)",
            params![new_id, project_id, gear, model, effort, shield, now, provider],
        )?;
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
    let mut sample_rate = 22_050u32;
    let mut channels = 1u16;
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
            channels = u16::from_le_bytes([wav[body_start + 2], wav[body_start + 3]]).max(1);
            sample_rate =
                u32::from_le_bytes(wav[body_start + 4..body_start + 8].try_into().ok()?).max(8_000);
        } else if id == b"data" {
            data = Some(&wav[body_start..body_end]);
        }
        pos = body_start + size + (size & 1);
    }
    let pcm = data?;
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
        let val = (mono[i0] as f64) + ((mono[i1] - mono[i0]) as f64) * frac;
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
    if !is_safe_local_endpoint_url(whisper_url) {
        return Err("localWhisperUrl must point to localhost / 127.0.0.1 only.".into());
    }
    let base = whisper_url.trim_end_matches('/');
    let client = reqwest::Client::builder()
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

/// Transcribes a WAV buffer using Local Whisper first, then OpenAI Whisper (`OPENAI_API_KEY`)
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

    if let Ok(t) = transcribe_local_whisper(&cfg.local_whisper_url, wav_bytes.clone(), &masker).await
        && !t.trim().is_empty()
    {
        return Ok(t);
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

    if let Some(api_key) =
        lookup_voice_key(vault, &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"])
    {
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

/// Synthesizes 24 kHz mono s16le PCM via local `piper` CLI (when `PIPER_BIN` + `PIPER_VOICE_MODEL`
/// are configured) OR via localhost Piper HTTP server (`/synthesize` / `/tts`).
pub async fn synthesize_local_piper(piper_url: &str, text: &str, speed: f64) -> Option<Vec<u8>> {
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
        let len_scale = format!("{:.2}", (1.0 / speed.clamp(0.75, 1.75)));
        let mut cmd = tokio::process::Command::new(bin.trim());
        crate::adapters::no_window_tokio(&mut cmd);
        if let Ok(mut child) = cmd
            .args([
                "--model",
                model.trim(),
                "--length_scale",
                &len_scale,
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

    // 2. Localhost Piper HTTP endpoint (SSRF-guarded)
    if !is_safe_local_endpoint_url(piper_url) {
        return None;
    }
    let base = piper_url.trim_end_matches('/');
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_millis(1200))
        .timeout(Duration::from_secs(10))
        .build()
        .ok()?;
    for path in ["/synthesize", "/tts"] {
        let url = format!("{base}{path}");
        let resp = match client
            .post(&url)
            .json(&json!({ "text": trimmed, "speed": speed }))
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
    AudioPcm(Vec<u8>),
    Transcript(String),
    ReplyText(String),
    BargeInAck,
    Error(String),
}

pub enum UpstreamVoiceCmd {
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
    if !last_ws && !next_ws && !starts_punct && buf.ends_with(|c: char| c.is_alphanumeric()) && chunk.starts_with(|c: char| c.is_alphanumeric()) {
        // Keep exact streaming boundary if Gemini includes leading spaces; only insert space if neither side has one after sentence punctuation.
        buf.push_str(chunk);
    } else {
        buf.push_str(chunk);
    }
}

fn parse_upstream_json_frame(v: &Value, masker: &SecretMasker) -> Vec<UpstreamVoiceOut> {
    let mut events = Vec::new();
    match v["type"].as_str().unwrap_or("") {
        "response.audio.delta" => {
            if let Some(b64) = v["delta"].as_str()
                && let Ok(bytes) = B64.decode(b64)
            {
                events.push(UpstreamVoiceOut::AudioPcm(bytes));
            }
        }
        "response.audio_transcript.delta" | "response.text.delta" | "response.text.done" => {
            if let Some(t) = v["delta"].as_str().or(v["text"].as_str()) {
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
                    let key = lookup_voice_key(vault, &["OPENAI_API_KEY"])
                        .ok_or_else(|| "OPENAI_API_KEY is not set in Keychain Vault.".to_string())?;
                    (
                        "wss://api.openai.com/v1/realtime?model=gpt-4o-realtime-preview"
                            .to_string(),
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
        if let Some(ref key) = bearer_key {
            if let Ok(val) = format!("Bearer {key}").parse() {
                req.headers_mut().insert("Authorization", val);
            }
            if provider == "openai_realtime"
                && let Ok(val) = "realtime=v1".parse()
            {
                req.headers_mut().insert("OpenAI-Beta", val);
            }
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

        // Send initial setup handshake frame
        if provider == "gemini_live" {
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
            let _ = ws_sink.send(TungMsg::Text(setup.to_string().into())).await;
        } else {
            let setup = json!({
                "type": "session.update",
                "session": {
                    "modalities": ["audio", "text"],
                    "voice": cfg.speaker.to_lowercase(),
                    "input_audio_format": "pcm16",
                    "output_audio_format": "pcm16"
                }
            });
            let _ = ws_sink.send(TungMsg::Text(setup.to_string().into())).await;
        }

        let prov_clone = provider.clone();
        let out_tx_cmd = out_tx.clone();
        tokio::spawn(async move {
            let mut gemini_in_buf = String::new();
            let mut gemini_out_buf = String::new();
            loop {
                tokio::select! {
                    cmd = cmd_rx.recv() => match cmd {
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
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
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
        let _ = out_tx
            .send(UpstreamVoiceOut::Error(masker.mask(msg)))
            .await;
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
        if sc["inputTranscription"]["finished"].as_bool() == Some(true)
            && !in_buf.trim().is_empty()
        {
            let txt = std::mem::take(in_buf);
            let _ = out_tx
                .send(UpstreamVoiceOut::Transcript(masker.mask(txt.trim())))
                .await;
        }
    }
    let has_model_audio = sc["modelTurn"]["parts"]
        .as_array()
        .is_some_and(|p| p.iter().any(|part| part["inlineData"]["data"].as_str().is_some()));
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

    #[tokio::test]
    async fn voice_config_ssrf_barge_in_snapshot_and_shield_gated_dispatch() {
        let dir = std::env::temp_dir().join(format!("vc-voice-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();
        let settings = SettingsStore::new(dir.clone(), json!({}));
        let vault = SecretVault::new(dir.clone(), true);
        vault
            .set_secret("VOICE_TEST_SECRET", "voice-secret-token-777", Some("global"), None)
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
                    speaker: Some("Puck".into()),
                    speed: Some(1.25),
                    duplex: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(updated.config.provider, "local_whisper_piper");
        assert_eq!(updated.config.speaker, "Puck");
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
        unsafe {
            std::env::set_var("VECTOCODE_TEST_ADAPTER", "1");
        }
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
            .with(|c| Ok(c.query_row("SELECT mode FROM threads WHERE id = 'thr_v1'", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(db_gear, "Orchestrator");

        let sw_es = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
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

        let exp = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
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
            "Got it — I steered the active run with that update."
        );
        let queued = crate::commands::list_queued_steers(&db, "thr_v1");
        assert!(queued
            .iter()
            .any(|q| q.content.contains("dark theme contrast")));

        // 5. Stop/cancel active run via voice
        let stopped = engine
            .dispatch_intent(
                &db,
                &settings,
                &vault,
                VoiceDispatchRequest {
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
        let run_status: String = db
            .with(|c| Ok(c.query_row("SELECT status FROM runs WHERE id = 'run_live1'", [], |r| r.get(0))?))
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
        let prev_test_adapter = std::env::var("VECTOCODE_TEST_ADAPTER").ok();
        unsafe {
            std::env::remove_var("VECTOCODE_TEST_ADAPTER");
        }

        let dir = std::env::temp_dir().join(format!("vc-voice-gemkey-{}", uuid::Uuid::new_v4()));
        let vault = SecretVault::new(dir.clone(), true);
        let engine = VoiceEngine::new();
        let mut cfg = PersistedVoiceConfig::default();
        cfg.provider = "gemini_live".into();

        let flags_before = engine.keychain_flags(&vault);
        assert!(!flags_before.gemini_live);
        let bridge_before = engine.bridge_info(&cfg, &flags_before);
        assert!(!bridge_before.ready);
        assert_eq!(bridge_before.transport, "browser_fallback");

        // Project-scoped Gemini key is recognized immediately across scopes
        vault
            .set_secret("GEMINI_API_KEY", "AIzaSyProjectKeyTest1234", Some("project"), Some("proj_1"))
            .unwrap();
        let flags_proj = engine.keychain_flags(&vault);
        assert!(flags_proj.gemini_live);
        assert_eq!(
            lookup_voice_key(&vault, &["GEMINI_API_KEY"]).as_deref(),
            Some("AIzaSyProjectKeyTest1234")
        );

        // Global Gemini key takes precedence over project-scoped key
        vault
            .set_secret("GEMINI_API_KEY", "AIzaSyGlobalKeyTest5678", Some("global"), None)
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
        if let Some(prev) = prev_test_adapter {
            unsafe {
                std::env::set_var("VECTOCODE_TEST_ADAPTER", prev);
            }
        }
    }

    #[test]
    fn gemini_live_outbound_frames_and_binary_json_decoding_work() {
        let masker = SecretMasker::new();
        masker.add_secret("secret_tok_999");

        let audio_frame = gemini_audio_frame(&[1u8, 2, 3, 4], 16_000);
        assert!(audio_frame.get("realtimeInput").and_then(|r| r.get("audio")).is_some());
        assert!(audio_frame["realtimeInput"].get("mediaChunks").is_none());
        assert_eq!(audio_frame["realtimeInput"]["audio"]["mimeType"], "audio/pcm;rate=16000");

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
        assert!(matches!(decoded.first(), Some(UpstreamVoiceOut::Transcript(t)) if t.contains("***") && !t.contains("secret_tok_999")));
        assert!(decoded.iter().any(|e| matches!(e, UpstreamVoiceOut::ReplyText(r) if r == "Hi there!")));
        assert!(!decoded.iter().any(|e| matches!(e, UpstreamVoiceOut::ReplyText(r) if r.contains("Thinking Process") || r.contains("Internal hidden"))));
        assert!(decoded.iter().any(|e| matches!(e, UpstreamVoiceOut::AudioPcm(p) if p == &sample_pcm)));
        assert!(decoded.iter().any(|e| matches!(e, UpstreamVoiceOut::BargeInAck)));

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

        let oai = engine.list_voices(&db, &vault, Some("openai_realtime")).await;
        assert_eq!(oai.voices.len(), 10);
        assert!(oai.voices.iter().any(|v| v.id == "marin"));
        assert!(oai.voices.iter().any(|v| v.id == "cedar"));

        let xai = engine.list_voices(&db, &vault, Some("xai_realtime")).await;
        assert_eq!(xai.voices.len(), 5);
        assert!(xai.voices.iter().any(|v| v.id == "rex"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
