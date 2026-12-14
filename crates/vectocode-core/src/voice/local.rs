//! Local speech is a strict transport choice. A missing engine never authorizes
//! browser recognition, an API key, or another service.
use super::packs::PACK_VOICES;
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Ready {
    pub whisper: bool,
    pub piper: bool,
    pub kokoro: bool,
    pub kitten: bool,
    pub kokoro_tier: &'static str,
}
impl Default for Ready {
    fn default() -> Self {
        Self {
            whisper: false,
            piper: false,
            kokoro: false,
            kitten: false,
            kokoro_tier: "none",
        }
    }
}
impl Ready {
    pub fn available(self, cfg: &PersistedVoiceConfig) -> bool {
        self.whisper
            && if cfg.local_tts_engine == "kitten" {
                self.kitten
            } else if cfg.kokoro() {
                self.kokoro
            } else {
                self.piper
            }
    }
}
pub(super) async fn readiness(cfg: &PersistedVoiceConfig, dir: &Path) -> Ready {
    if is_test_adapter_mode() {
        return Ready {
            whisper: true,
            piper: true,
            kokoro: true,
            kitten: true,
            kokoro_tier: "standard_int8",
        };
    }
    if cfg.built_in() {
        let tier = packs::kokoro_tier(dir);
        return Ready {
            whisper: packs::ready(dir, "whisper"),
            kokoro: tier != "none",
            piper: packs::ready(dir, "piper"),
            kitten: packs::ready(dir, "kitten"),
            kokoro_tier: tier,
        };
    }
    let piper_cli = matches!((std::env::var("PIPER_BIN"),std::env::var("PIPER_VOICE_MODEL")),
        (Ok(bin),Ok(model)) if !bin.trim().is_empty()&&Path::new(model.trim()).is_file()&&crate::adapters::which_bin(bin.trim()));
    let (whisper, piper, kokoro) = tokio::join!(
        is_loopback_tcp_listening(&cfg.local_whisper_url),
        is_loopback_tcp_listening(&cfg.local_piper_url),
        is_loopback_tcp_listening(&cfg.local_kokoro_url)
    );
    Ready {
        whisper,
        piper: piper || piper_cli,
        kitten: false,
        kokoro,
        kokoro_tier: if kokoro { "hd_onnx" } else { "none" },
    }
}

pub(super) fn ready_sync(cfg: &PersistedVoiceConfig, dir: &Path) -> Ready {
    // Unit tests can opt into the adapter on this thread alone.
    if is_test_adapter_mode() {
        return Ready {
            whisper: true,
            piper: true,
            kokoro: true,
            kitten: true,
            kokoro_tier: "standard_int8",
        };
    }
    let cfg = cfg.clone();
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map(|r| r.block_on(readiness(&cfg, &dir)))
            .unwrap_or_default()
    })
    .join()
    .unwrap_or_default()
}

pub(super) fn valid_url(value: &str) -> bool {
    url::Url::parse(value).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && (is_safe_local_endpoint_url(value)
                || matches!(u.host(),Some(url::Host::Ipv6(ip)) if ip.is_loopback()))
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
    })
}

fn check_voice(input: &str) -> VoiceResult<String> {
    if input.is_empty()
        || input.len() > 96
        || !input
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(VoiceError::Invalid(
            "Choose an available local speaker.".into(),
        ));
    }
    Ok(input.into())
}

impl PersistedVoiceConfig {
    pub fn built_in(&self) -> bool {
        self.local_voice_source == "built_in"
    }
    pub fn engine_label(&self) -> &'static str {
        match self.local_tts_engine.as_str() {
            "kitten" => "Kitten",
            "piper" => "Piper",
            _ => "Kokoro",
        }
    }
    pub fn kokoro(&self) -> bool {
        self.local_tts_engine == "kokoro"
    }
    pub fn local_speaker(&self) -> &str {
        if self.built_in() {
            &self.local_pack_speaker
        } else if self.kokoro() {
            &self.local_kokoro_speaker
        } else {
            &self.local_piper_speaker
        }
    }
    // Never reuse a Kokoro or Piper voice ID on a cloud route, or vice versa.
    pub(super) fn select_provider(&mut self, provider: String) {
        if provider != self.provider {
            self.speaker = match provider.as_str() {
                "gemini_live" => "Kore",
                "openai_realtime" => "alloy",
                "xai_realtime" => "eve",
                _ => self.local_speaker(),
            }
            .into();
            self.workspace_coordinator = false;
            self.provider = provider;
        }
    }
    pub(super) fn decode(raw: &str) -> Option<Self> {
        let data: Value = serde_json::from_str(raw).ok()?;
        let legacy = data.get("localVoiceSource").is_none() && data.get("provider").is_some();
        let prior_builtin =
            data.get("localPackSpeaker").is_none() && data["localVoiceSource"] == "built_in";
        let mut cfg: Self = serde_json::from_value(data).ok()?;
        if legacy
            && (cfg.provider == "local_whisper_piper"
                || cfg.local_whisper_url != Self::default().local_whisper_url
                || cfg.local_piper_url != Self::default().local_piper_url)
        {
            cfg.local_voice_source = "http".into();
            cfg.local_tts_engine = "piper".into();
            if cfg.provider == "local_whisper_piper" {
                cfg.local_piper_speaker = cfg.speaker.clone();
            }
        }
        if prior_builtin
            && PACK_VOICES
                .iter()
                .any(|(id, _)| *id == cfg.local_kokoro_speaker)
        {
            cfg.local_pack_speaker = cfg.local_kokoro_speaker.clone();
        }
        Some(cfg)
    }
    pub(super) fn apply_local(&mut self, p: &PatchVoiceConfig) -> VoiceResult<()> {
        if let Some(v) = p.read_replies_after_dictation {
            self.read_replies_after_dictation = v;
        }
        if let Some(v) = p.local_only_dictation {
            self.local_only_dictation = v;
        }
        if let Some(v) = &p.local_kokoro_url {
            if !valid_url(v.trim()) {
                return Err(VoiceError::SsrfBlocked(
                    "Kokoro must use a local address without credentials, query or fragment."
                        .into(),
                ));
            }
            self.local_kokoro_url = v.trim().into();
        }
        let http = p.local_whisper_url.is_some()
            || p.local_piper_url.is_some()
            || p.local_kokoro_url.is_some();
        if let Some(source) = p.local_voice_source.as_deref() {
            if !matches!(source, "http" | "built_in") {
                return Err(VoiceError::Invalid(
                    "Choose an installed or local server voice.".into(),
                ));
            }
            self.local_voice_source = source.into();
        } else if http {
            self.local_voice_source = "http".into();
        }
        if let Some(engine) = p.local_tts_engine.as_deref() {
            if !matches!(engine, "piper" | "kokoro") && !(self.built_in() && engine == "kitten") {
                return Err(VoiceError::Invalid(
                    "Choose a supported local engine. Kitten requires Local packs.".into(),
                ));
            }
            self.local_tts_engine = engine.into();
        } else if p.local_voice_source.as_deref() == Some("built_in")
            || p.local_kokoro_url.is_some()
            || !self.built_in() && self.local_tts_engine == "kitten"
        {
            self.local_tts_engine = "kokoro".into();
        } else if p.local_piper_url.is_some() {
            self.local_tts_engine = "piper".into();
        }
        if self.built_in()
            && !packs::voices(&self.local_tts_engine)
                .iter()
                .any(|(id, _)| *id == self.local_pack_speaker)
        {
            self.local_pack_speaker = packs::voices(&self.local_tts_engine)
                .first()
                .ok_or_else(|| VoiceError::Invalid("Unknown speech pack.".into()))?
                .0
                .into();
        }
        if let Some(v) = &p.local_pack_speaker {
            self.local_pack_speaker = check_voice(v.trim())?;
        }
        if let Some(v) = &p.local_kokoro_speaker {
            self.local_kokoro_speaker = check_voice(v.trim())?;
        }
        if let Some(v) = &p.local_piper_speaker {
            self.local_piper_speaker = check_voice(v.trim())?;
        }
        if self.provider == "local_whisper_piper" {
            if let Some(speaker) = &p.speaker {
                if self.built_in() {
                    self.local_pack_speaker = check_voice(speaker.trim())?;
                } else if self.kokoro() {
                    self.local_kokoro_speaker = check_voice(speaker.trim())?;
                } else {
                    self.local_piper_speaker = check_voice(speaker.trim())?;
                }
            }
            self.speaker = self.local_speaker().into();
        }
        if !["kokoro", "kokoro-hq", "piper", "kitten"]
            .into_iter()
            .filter(|k| {
                !self.built_in()
                    || *k == self.local_tts_engine
                    || (self.local_tts_engine == "kokoro" && *k == "kokoro-hq")
            })
            .flat_map(packs::voices)
            .any(|(id, _)| *id == self.local_pack_speaker)
        {
            return Err(VoiceError::Invalid(
                "Choose a speaker available in the selected speech pack.".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn view(self, flags: KeychainVoiceFlags, ready: Ready) -> VoiceConfigView {
        VoiceConfigView {
            enabled: self.enabled,
            provider: self.provider,
            duplex: self.duplex,
            workspace_coordinator: self.workspace_coordinator,
            speaker: self.speaker,
            speed: self.speed,
            local_whisper_url: self.local_whisper_url,
            local_piper_url: self.local_piper_url,
            local_voice_source: self.local_voice_source,
            local_tts_engine: self.local_tts_engine,
            local_kokoro_url: self.local_kokoro_url,
            local_kokoro_speaker: self.local_kokoro_speaker,
            local_pack_speaker: self.local_pack_speaker,
            local_piper_speaker: self.local_piper_speaker,
            local_only_dictation: self.local_only_dictation,
            read_replies_after_dictation: self.read_replies_after_dictation,
            local_whisper_ready: ready.whisper,
            local_piper_ready: ready.piper,
            local_kokoro_ready: ready.kokoro,
            local_kitten_ready: ready.kitten,
            kokoro_tier: ready.kokoro_tier.to_string(),
            keychain_configured: flags,
        }
    }

    pub async fn transcribe_local(
        &self,
        dir: &Path,
        wav: Vec<u8>,
        masker: &SecretMasker,
    ) -> Result<String, String> {
        if wav.len() < 44 {
            return Err("No valid recording was captured.".into());
        }
        if self.built_in() {
            return packs::transcribe(dir, &wav)
                .await
                .map(|t| masker.mask(t.trim()))
                .map_err(|e| masker.mask(&e));
        }
        transcribe_local_whisper(&self.local_whisper_url, wav, masker).await
    }

    pub async fn speak_local(&self, dir: &Path, text: &str) -> Result<Vec<u8>, String> {
        self.speak_local_for_speaker(dir, text, None).await
    }

    pub async fn speak_local_for_speaker(
        &self,
        data_dir: &Path,
        text: &str,
        speaker_override: Option<&str>,
    ) -> Result<Vec<u8>, String> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 1200 {
            return Err("Use between one and 1,200 characters for local playback.".into());
        }
        let raw_speaker = speaker_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.local_speaker());
        let speaker = check_voice(raw_speaker).map_err(|e| e.to_string())?;
        let pcm = if self.built_in() {
            let allowed = packs::voices(&self.local_tts_engine)
                .iter()
                .any(|(id, _)| *id == speaker)
                || (self.local_tts_engine == "kokoro"
                    && packs::voices("kokoro-hq")
                        .iter()
                        .any(|(id, _)| *id == speaker))
                || (speaker_override.is_some()
                    && ["kokoro", "kokoro-hq", "piper", "kitten"]
                        .into_iter()
                        .flat_map(packs::voices)
                        .any(|(id, _)| *id == speaker));
            if !allowed {
                return Err("Choose a voice from the selected local pack.".into());
            }
            packs::synthesize(data_dir, text, &speaker).await?
        } else if self.kokoro() {
            synthesize_kokoro(&self.local_kokoro_url, text, &speaker).await?
        } else {
            synthesize_local_piper(&self.local_piper_url, text, &speaker)
                .await
                .ok_or("The selected local Piper voice is unavailable.")?
        };
        if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > 16 * 1024 * 1024 {
            return Err("The local speaker returned invalid audio.".into());
        }
        Ok(pcm)
    }
}

async fn synthesize_kokoro(base: &str, text: &str, speaker: &str) -> Result<Vec<u8>, String> {
    if !valid_url(base) {
        return Err("Kokoro must use a local address.".into());
    }
    let base = base.trim_end_matches('/').trim_end_matches("/v1");
    let failure =
        "Local Kokoro did not return supported audio. Check its address and selected voice.";
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(35))
        .build()
        .map_err(|_| failure)?;
    let mut res=client.post(format!("{base}/v1/audio/speech"))
      .json(&json!({"model":"kokoro","input":text,"voice":speaker,"response_format":"wav","speed":1.0}))
      .send().await.map_err(|_|failure)?;
    if !res.status().is_success() {
        return Err(failure.into());
    }
    let mut wav = vec![];
    while let Some(chunk) = res.chunk().await.map_err(|_| failure)? {
        if wav.len() + chunk.len() > 16 * 1024 * 1024 {
            return Err(failure.into());
        }
        wav.extend_from_slice(&chunk);
    }
    wav_to_pcm24k(&wav).ok_or_else(|| failure.into())
}

pub(super) fn catalog(config: &PersistedVoiceConfig, provider: String) -> VoiceCatalogResponse {
    let choices: &[(&str, &str)] = if config.built_in() {
        packs::voices(&config.local_tts_engine)
    } else {
        &[
            ("af_heart", "Heart"),
            ("af_bella", "Bella"),
            ("af_sky", "Sky"),
            ("am_adam", "Adam"),
            ("am_michael", "Michael"),
            ("bf_emma", "Emma"),
            ("bm_george", "George"),
        ]
    };
    let voices = choices
        .iter()
        .map(|(id, name)| VoiceOption {
            id: (*id).into(),
            name: (*name).into(),
            gender: String::new(),
            language_code: if id.starts_with("es_MX") {
                "es-MX"
            } else if id.starts_with("ef_") || id.starts_with("em_") {
                "es-ES"
            } else if id.starts_with('b') {
                "en-GB"
            } else {
                "en-US"
            }
            .into(),
            accent: "Local".into(),
            style: config.engine_label().into(),
            classic: true,
        })
        .collect::<Vec<_>>();
    VoiceCatalogResponse {
        provider,
        model: config.local_tts_engine.clone(),
        source: "builtin".into(),
        languages: collect_voice_languages(&voices),
        voices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn old_piper_config_and_custom_urls_survive_separate_builtin_voice_selection() {
        let new = PersistedVoiceConfig::default();
        assert_eq!(new.provider, "local_whisper_piper");
        assert_eq!(new.speaker, "af_heart");
        assert!(!new.enabled);
        assert!(new.local_only_dictation && new.built_in() && new.kokoro());
        assert!(!new.read_replies_after_dictation);
        assert_eq!(new.local_speaker(), "af_heart");
        for old in [
            json!({"provider":"local_whisper_piper","speaker":"en_US-amy-medium"}),
            json!({"provider":"gemini_live","speaker":"Kore","localWhisperUrl":"http://127.0.0.1:7755","localPiperUrl":"http://127.0.0.1:9001"}),
        ] {
            let mut conf = PersistedVoiceConfig::decode(&old.to_string()).unwrap();
            assert!(!conf.built_in() && !conf.kokoro());
            if conf.provider == "local_whisper_piper" {
                assert_eq!(conf.local_speaker(), "en_US-amy-medium");
            } else {
                assert_eq!(conf.local_whisper_url, "http://127.0.0.1:7755");
                assert_eq!(conf.local_piper_url, "http://127.0.0.1:9001");
            }
            let original = conf.local_speaker().to_string();
            conf.apply_local(&PatchVoiceConfig {
                local_tts_engine: Some("kokoro".into()),
                local_kokoro_speaker: Some("af_sky".into()),
                ..Default::default()
            })
            .unwrap();
            conf.apply_local(&PatchVoiceConfig {
                local_voice_source: Some("built_in".into()),
                local_pack_speaker: Some("af_bella".into()),
                ..Default::default()
            })
            .unwrap();
            assert_eq!(conf.local_speaker(), "af_bella");
            let mut saved = PersistedVoiceConfig::decode(&json!(conf).to_string()).unwrap();
            saved
                .apply_local(&PatchVoiceConfig {
                    local_voice_source: Some("http".into()),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(saved.local_speaker(), "af_sky");
            saved
                .apply_local(&PatchVoiceConfig {
                    local_tts_engine: Some("piper".into()),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(saved.local_speaker(), original);
            assert!(
                saved
                    .apply_local(&PatchVoiceConfig {
                        local_pack_speaker: Some("unknown".into()),
                        ..Default::default()
                    })
                    .is_err()
            );
        }
        assert!(valid_url("http://[::1]:8080"));
        for bad in [
            "http://user:pw@localhost",
            "http://localhost?secret=1",
            "http://example.com",
            "http://localhost#fragment",
        ] {
            assert!(!valid_url(bad));
        }
    }

    #[tokio::test]
    async fn review_notes_block_normal_voice_and_do_not_survive_call_changes() {
        let _mode = crate::adapters::override_test_adapter_mode(true);
        let path = std::env::temp_dir().join(format!("vc-note-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&path).unwrap();
        let settings = SettingsStore::new(path.clone(), json!({}));
        let vault = SecretVault::new(path.clone(), true);
        let engine = VoiceEngine::new();
        let start = || engine.start_session(&db, &vault, None, None, Some("local_whisper_piper"));
        assert!(engine.barge_in(&db, &vault).is_err());
        let sid = start().unwrap().state.session_id.unwrap();
        assert!(start().is_err());
        assert!(engine.accepts_audio(&sid));
        assert!(
            engine
                .review_note("old", "n1", "review_note_start")
                .is_err()
        );
        assert_eq!(
            engine.review_note(&sid, "n1", "review_note_start").unwrap(),
            "ready"
        );
        assert!(!engine.accepts_audio(&sid));
        let turn = session_request(&db, &sid, "Create a build task")
            .unwrap()
            .unwrap();
        assert!(
            engine
                .dispatch_intent(&db, &settings, &vault, turn.clone())
                .await
                .is_err()
        );
        assert!(
            engine
                .review_note(&sid, "other", "review_note_end")
                .is_err()
        );
        assert!(
            engine
                .update_config(
                    &db,
                    &vault,
                    PatchVoiceConfig {
                        provider: Some("gemini_live".into()),
                        ..Default::default()
                    }
                )
                .is_err()
        );
        assert!(
            engine
                .update_config(
                    &db,
                    &vault,
                    PatchVoiceConfig {
                        local_voice_source: Some("http".into()),
                        ..Default::default()
                    }
                )
                .is_err()
        );
        assert_eq!(
            engine
                .review_note(&sid, "n1", "review_note_cancel")
                .unwrap(),
            "canceled"
        );
        assert_eq!(
            engine.review_note(&sid, "n2", "review_note_start").unwrap(),
            "ready"
        );
        assert_eq!(
            engine.review_note(&sid, "n2", "review_note_end").unwrap(),
            "ended"
        );
        assert!(engine.accepts_audio(&sid));
        engine.stop_session(&db, &vault, None).unwrap();
        let newer = start().unwrap().state.session_id.unwrap();
        assert!(engine.accepts_audio(&newer));
        assert!(!engine.owns_session(&sid));
        assert!(
            engine
                .dispatch_intent(&db, &settings, &vault, turn)
                .await
                .is_err()
        );
        let count = db
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM threads", [], |r| r.get::<_, i64>(0))?))
            .unwrap();
        assert_eq!(count, 0);
        engine.stop_session(&db, &vault, None).unwrap();
        drop(db);
        let _ = std::fs::remove_dir_all(path);
    }
}
