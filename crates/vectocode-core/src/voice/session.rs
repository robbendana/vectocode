//! Voice session lifecycle, configuration persistence, snapshots, and transcripts.
use super::*;
use super::upstream::{
    fetch_gemini_api_voices, lookup_voice_key, piper_model_for_speaker, synthesize_gemini_preview,
    synthesize_openai_preview,
};
use sha2::{Digest, Sha256};

const PREVIEW_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const PREVIEW_CACHE_MAX_ENTRIES: usize = 64;
const DISK_PREVIEW_DIR: &str = "voice-previews-v1";
const DISK_PREVIEW_MAX_FILES: usize = 100;
const DISK_PREVIEW_TTL: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const DISK_PREVIEW_MAX_BYTES: usize = 16 * 1024 * 1024;

fn sanitize_preview_segment(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(32)
        .collect();
    if clean.is_empty() {
        "voice".into()
    } else {
        clean
    }
}

pub(super) fn disk_preview_path(
    data_dir: &Path,
    provider_label: &str,
    cache_scope: &str,
    speaker: &str,
    text: &str,
) -> PathBuf {
    let mut hasher = Sha256::new();
    hasher.update(cache_scope.as_bytes());
    hasher.update(b"\0");
    hasher.update(speaker.as_bytes());
    hasher.update(b"\0");
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let mut hash12 = String::with_capacity(12);
    for byte in &digest[..6] {
        use std::fmt::Write as _;
        let _ = write!(&mut hash12, "{byte:02x}");
    }
    let file = format!(
        "{}-{}-{hash12}.pcm",
        sanitize_preview_segment(provider_label),
        sanitize_preview_segment(speaker),
    );
    data_dir.join(DISK_PREVIEW_DIR).join(file)
}

pub(super) fn disk_preview_read(
    data_dir: &Path,
    provider_label: &str,
    cache_scope: &str,
    speaker: &str,
    text: &str,
) -> Option<Vec<u8>> {
    let path = disk_preview_path(data_dir, provider_label, cache_scope, speaker, text);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    if meta.len() == 0 || meta.len() as usize > DISK_PREVIEW_MAX_BYTES || meta.len() % 2 != 0 {
        return None;
    }
    if let Ok(modified) = meta.modified()
        && let Ok(age) = modified.elapsed()
        && age > DISK_PREVIEW_TTL
    {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    if bytes.is_empty() || !bytes.len().is_multiple_of(2) || bytes.len() > DISK_PREVIEW_MAX_BYTES {
        return None;
    }
    Some(bytes)
}

pub(super) fn disk_preview_write_capped(
    data_dir: &Path,
    provider_label: &str,
    cache_scope: &str,
    speaker: &str,
    text: &str,
    pcm: &[u8],
    max_files: usize,
) {
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > DISK_PREVIEW_MAX_BYTES {
        return;
    }
    let dir = data_dir.join(DISK_PREVIEW_DIR);
    if let Err(err) = std::fs::create_dir_all(&dir) {
        tracing::warn!(error = %err, "create voice-previews-v1 cache dir failed");
        return;
    }
    let target = disk_preview_path(data_dir, provider_label, cache_scope, speaker, text);
    let tmp = dir.join(format!(".tmp-{}.pcm", uuid::Uuid::new_v4()));
    if let Err(err) = std::fs::write(&tmp, pcm) {
        tracing::warn!(error = %err, "write temp voice preview cache file failed");
        let _ = std::fs::remove_file(&tmp);
        return;
    }
    if let Err(first_err) = std::fs::rename(&tmp, &target) {
        // On Windows, replacing an existing file via rename can fail; remove target and retry once.
        let _ = std::fs::remove_file(&target);
        if let Err(err) = std::fs::rename(&tmp, &target) {
            tracing::warn!(first_error = %first_err, error = %err, "atomic rename voice preview cache failed");
            let _ = std::fs::remove_file(&tmp);
            return;
        }
    }
    prune_disk_preview_cache(&dir, max_files);
}

fn prune_disk_preview_cache(dir: &Path, max_files: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(".pcm") || name.starts_with(".tmp-") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(std::time::UNIX_EPOCH);
        if modified.elapsed().is_ok_and(|age| age > DISK_PREVIEW_TTL) {
            let _ = std::fs::remove_file(&path);
            continue;
        }
        files.push((modified, path));
    }
    if files.len() > max_files {
        files.sort_by_key(|(mtime, _)| *mtime);
        let to_remove = files.len() - max_files;
        for (_, old_path) in files.into_iter().take(to_remove) {
            let _ = std::fs::remove_file(&old_path);
        }
    }
}

fn valid_preview_speaker(raw: &str) -> Result<String, String> {
    let s = raw.trim();
    if s.is_empty()
        || s.len() > 96
        || !s
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
    {
        return Err("Choose a valid voice speaker.".into());
    }
    Ok(s.to_string())
}

fn synthetic_test_preview_pcm() -> Vec<u8> {
    // 0.1s deterministic 24 kHz mono s16le gentle 440 Hz tone (4800 bytes) for offline test adapter mode.
    let samples = 2400usize;
    let mut pcm = Vec::with_capacity(samples * 2);
    for i in 0..samples {
        let phase = 2.0 * std::f64::consts::PI * 440.0 * (i as f64) / 24_000.0;
        let sample = (phase.sin() * 4000.0).round() as i16;
        pcm.extend_from_slice(&sample.to_le_bytes());
    }
    pcm
}

impl VoiceEngine {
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

    fn cache_get_preview(&self, key: &PreviewCacheKey) -> Option<(String, String, Vec<u8>)> {
        let mut cache = self.preview_cache.lock().unwrap_or_else(|e| e.into_inner());
        let entry = cache.get(key)?;
        if entry.0.elapsed() < PREVIEW_CACHE_TTL {
            return Some((entry.1.clone(), entry.2.clone(), entry.3.clone()));
        }
        cache.remove(key);
        None
    }

    fn cache_put_preview(
        &self,
        key: PreviewCacheKey,
        engine_or_provider: &str,
        speaker: &str,
        pcm: &[u8],
    ) {
        let mut cache = self.preview_cache.lock().unwrap_or_else(|e| e.into_inner());
        let now = std::time::Instant::now();
        cache.retain(|_, v| v.0.elapsed() < PREVIEW_CACHE_TTL);
        while cache.len() >= PREVIEW_CACHE_MAX_ENTRIES {
            if let Some(oldest_key) = cache
                .iter()
                .min_by_key(|(_, v)| v.0)
                .map(|(k, _)| k.clone())
            {
                cache.remove(&oldest_key);
            } else {
                break;
            }
        }
        cache.insert(
            key,
            (
                now,
                engine_or_provider.to_string(),
                speaker.to_string(),
                pcm.to_vec(),
            ),
        );
    }

    /// Synthesizes 24 kHz mono s16le PCM for either local speech (`local_whisper_piper` or legacy
    /// `provider_override: None` callers like Read Aloud) or real cloud neural previews
    /// (`gemini_live`, `openai_realtime`), returning `(engine_or_provider, resolved_speaker, pcm_24k)`.
    #[allow(clippy::too_many_arguments)]
    pub async fn preview_voice(
        &self,
        db: &Db,
        vault: &SecretVault,
        provider_override: Option<&str>,
        speaker_override: Option<&str>,
        text: &str,
        engine_override: Option<&str>,
        built_in: bool,
    ) -> Result<(String, String, Vec<u8>), String> {
        let masker = vault.masker();
        let masked_text = masker.mask(text.trim());
        if masked_text.is_empty() || masked_text.chars().count() > 1200 {
            return Err("Use between one and 1,200 characters for voice playback.".into());
        }

        let mut cfg = self.load_config(db);
        let provider = match provider_override.map(str::trim).filter(|s| !s.is_empty()) {
            Some(p) => {
                let norm = p.to_ascii_lowercase();
                if !matches!(
                    norm.as_str(),
                    "local_whisper_piper" | "gemini_live" | "openai_realtime" | "xai_realtime"
                ) {
                    return Err("Choose a supported voice provider.".into());
                }
                norm
            }
            // Legacy Read Aloud / local synthesis callers omit `provider` and expect local TTS.
            None => "local_whisper_piper".to_string(),
        };

        if provider == "local_whisper_piper" {
            match engine_override {
                Some("built_in") => cfg.local_voice_source = "built_in".into(),
                Some("http") if !built_in => cfg.local_voice_source = "http".into(),
                None if built_in => cfg.local_voice_source = "built_in".into(),
                None => {}
                _ => return Err("Choose one local speaker.".into()),
            }
            let speaker_raw = speaker_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| cfg.local_speaker());
            let resolved_speaker = valid_preview_speaker(speaker_raw)?;
            // Only cache explicit speaker previews (not legacy Read Aloud / loopback HTTP checks)
            // and scope the key to the active local source/engine/endpoint so config changes never collide.
            let local_cache_key = speaker_override.map(|_| {
                let endpoint = if cfg.built_in() {
                    "pack"
                } else if cfg.kokoro() {
                    cfg.local_kokoro_url.as_str()
                } else {
                    cfg.local_piper_url.as_str()
                };
                (
                    format!("local:{}:{}:{}", cfg.local_voice_source, cfg.local_tts_engine, endpoint),
                    resolved_speaker.clone(),
                    masked_text.clone(),
                )
            });
            if let Some(ref key) = local_cache_key {
                if let Some(hit) = self.cache_get_preview(key) {
                    return Ok(hit);
                }
                if !is_test_adapter_mode()
                    && let Some(disk_pcm) =
                        disk_preview_read(&db.data_dir, "local_whisper_piper", &key.0, &key.1, &key.2)
                {
                    self.cache_put_preview(key.clone(), &cfg.local_tts_engine, &resolved_speaker, &disk_pcm);
                    return Ok((cfg.local_tts_engine.clone(), resolved_speaker, disk_pcm));
                }
            }
            let pcm = cfg
                .speak_local_for_speaker(&db.data_dir, &masked_text, speaker_override)
                .await
                .map_err(|msg| masker.mask(&msg))?;
            if let Some(key) = local_cache_key {
                if !is_test_adapter_mode() {
                    disk_preview_write_capped(
                        &db.data_dir,
                        "local_whisper_piper",
                        &key.0,
                        &key.1,
                        &key.2,
                        &pcm,
                        DISK_PREVIEW_MAX_FILES,
                    );
                }
                self.cache_put_preview(key, &cfg.local_tts_engine, &resolved_speaker, &pcm);
            }
            return Ok((cfg.local_tts_engine.clone(), resolved_speaker, pcm));
        }

        if provider == "xai_realtime" {
            return Err(
                "Voice preview isn't available for xAI Realtime yet — select this voice and start Live Voice to hear it."
                    .into(),
            );
        }

        let default_speaker = if cfg.provider == provider && !cfg.speaker.trim().is_empty() {
            cfg.speaker.as_str()
        } else if provider == "gemini_live" {
            "Kore"
        } else {
            "alloy"
        };
        let resolved_speaker = valid_preview_speaker(
            speaker_override
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(default_speaker),
        )?;

        if is_test_adapter_mode() {
            return Ok((provider, resolved_speaker, synthetic_test_preview_pcm()));
        }

        let cache_key = (provider.clone(), resolved_speaker.clone(), masked_text.clone());
        if let Some(hit) = self.cache_get_preview(&cache_key) {
            return Ok(hit);
        }
        if let Some(disk_pcm) = disk_preview_read(
            &db.data_dir,
            &provider,
            &provider,
            &resolved_speaker,
            &masked_text,
        ) {
            self.cache_put_preview(cache_key, &provider, &resolved_speaker, &disk_pcm);
            return Ok((provider, resolved_speaker, disk_pcm));
        }

        let pcm = match provider.as_str() {
            "gemini_live" => {
                let api_key = lookup_voice_key(
                    vault,
                    &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_GEMINI_API_KEY"],
                )
                .ok_or_else(|| {
                    "Add your Google Gemini API key in Settings -> Voice to preview Gemini voices."
                        .to_string()
                })?;
                synthesize_gemini_preview(&api_key, &resolved_speaker, &masked_text, &masker)
                    .await?
            }
            "openai_realtime" => {
                let api_key = lookup_voice_key(vault, &["OPENAI_API_KEY"]).ok_or_else(|| {
                    "Add your OpenAI API key in Settings -> Voice to preview OpenAI voices."
                        .to_string()
                })?;
                synthesize_openai_preview(&api_key, &resolved_speaker, &masked_text, &masker)
                    .await?
            }
            _ => return Err("Choose a supported voice provider.".into()),
        };

        disk_preview_write_capped(
            &db.data_dir,
            &provider,
            &provider,
            &resolved_speaker,
            &masked_text,
            &pcm,
            DISK_PREVIEW_MAX_FILES,
        );
        self.cache_put_preview(cache_key, &provider, &resolved_speaker, &pcm);
        Ok((provider, resolved_speaker, pcm))
    }

    pub(super) fn patch_config(&self, db: &Db, patch: PatchVoiceConfig) -> VoiceResult<()> {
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

    pub(super) fn barge_in_inner(&self, db: &Db) -> VoiceResult<()> {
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
}
