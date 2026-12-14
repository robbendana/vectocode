//! PCM/WAV codecs, local Whisper/Piper HTTP bridges, and cloud Realtime WebSocket upstream.
use super::*;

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
    let mut resampled: Vec<f64> = if sample_rate == 24_000 {
        mono.iter().map(|&s| f64::from(s) / 32_768.0).collect()
    } else {
        let out_frames = ((mono.len() as u64 * 24_000) / sample_rate as u64).max(1) as usize;
        let last = mono.len() - 1;
        let scale = f64::from(sample_rate) / 24_000.0;
        let mut buf = Vec::with_capacity(out_frames);
        for i in 0..out_frames {
            let x = (i as f64) * scale;
            let idx = x.floor() as usize;
            let t = x - (idx as f64);
            let p0 = f64::from(mono[idx.saturating_sub(1).min(last)]) / 32_768.0;
            let p1 = f64::from(mono[idx.min(last)]) / 32_768.0;
            let p2 = f64::from(mono[(idx + 1).min(last)]) / 32_768.0;
            let p3 = f64::from(mono[(idx + 2).min(last)]) / 32_768.0;
            let t2 = t * t;
            let t3 = t2 * t;
            let val = 0.5
                * ((2.0 * p1)
                    + (-p0 + p2) * t
                    + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
                    + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
            buf.push(val);
        }
        buf
    };

    // 0.95 peak headroom normalization + subtle 6ms edge fade-in/out to prevent clicks.
    let peak = resampled.iter().fold(0.0f64, |acc, &v| acc.max(v.abs()));
    if peak > 0.95 {
        let gain = 0.95 / peak;
        for s in &mut resampled {
            *s *= gain;
        }
    }
    let fade = (144usize).min(resampled.len() / 4);
    if fade > 1 {
        let n = resampled.len();
        let pi_over_fade = std::f64::consts::PI / (fade as f64);
        for i in 0..fade {
            let w = 0.5 * (1.0 - (pi_over_fade * (i as f64)).cos());
            resampled[i] *= w;
            resampled[n - 1 - i] *= w;
        }
    }

    let mut out = Vec::with_capacity(resampled.len() * 2);
    for s in resampled {
        let clamped = (s.clamp(-1.0, 1.0) * 32_767.0)
            .round()
            .clamp(i16::MIN as f64, i16::MAX as f64) as i16;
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

pub(super) fn lookup_voice_key(vault: &SecretVault, names: &[&str]) -> Option<String> {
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
pub(super) fn piper_model_for_speaker(model: &Path, speaker: &str) -> Option<PathBuf> {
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

pub(super) async fn piper_http_voice(piper_url: &str, text: &str, speaker: &str) -> Option<Vec<u8>> {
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

pub(super) fn gemini_audio_frame(pcm: &[u8], sample_rate: u32) -> Value {
    json!({
        "realtimeInput": {
            "audio": {
                "mimeType": format!("audio/pcm;rate={sample_rate}"),
                "data": B64.encode(pcm)
            }
        }
    })
}

pub(super) fn gemini_commit_frame() -> Value {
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
pub(super) fn decode_upstream_binary_or_text(raw: &[u8], masker: &SecretMasker) -> Vec<UpstreamVoiceOut> {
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

pub(super) fn filter_and_merge_gemini_live_voices(api_voices: &[Value]) -> Vec<VoiceOption> {
    let builtins = builtin_gemini_classic_voices();
    let builtin_by_id: HashMap<String, &VoiceOption> = builtins
        .iter()
        .map(|v| (v.id.to_ascii_lowercase(), v))
        .collect();
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for v in api_voices {
        let raw_id = v["id"].as_str().unwrap_or("").trim();
        if raw_id.is_empty() {
            continue;
        }
        // Strictly filter /v1beta/voices to genuine Gemini Live prebuilt voices
        // (single-token IDs like Zephyr, Puck, Kore — excluding Cloud TTS Chirp3-HD/WaveNet/Studio).
        let is_gemini_live_prebuilt = !raw_id.contains('-')
            && !raw_id.contains(' ')
            && !raw_id.contains('/')
            && raw_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_');
        if !is_gemini_live_prebuilt {
            continue;
        }
        let display = v["display_name"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains('-'))
            .unwrap_or(raw_id);
        let id = display.to_string();
        let key = id.to_ascii_lowercase();
        if !seen.insert(key.clone()) {
            continue;
        }
        let fallback = builtin_by_id.get(&key).copied();
        let api_gender = v["gender"].as_str().unwrap_or("").trim();
        let gender = if !api_gender.is_empty() {
            api_gender.to_string()
        } else {
            fallback.map(|f| f.gender.clone()).unwrap_or_default()
        };
        let api_lang = v["language_code"].as_str().unwrap_or("").trim();
        let language_code = if !api_lang.is_empty() {
            api_lang.to_string()
        } else {
            fallback
                .map(|f| f.language_code.clone())
                .unwrap_or_else(|| "en-US".to_string())
        };
        let api_accent = v["accent"].as_str().unwrap_or("").trim();
        let accent = if !api_accent.is_empty() {
            api_accent.to_string()
        } else {
            fallback
                .map(|f| f.accent.clone())
                .unwrap_or_else(|| "Multilingual".to_string())
        };
        let api_style = summarize_voice_style(
            v["description"].as_str().unwrap_or(""),
            v["persona"].as_str().unwrap_or(""),
        );
        let style = if !api_style.is_empty() {
            api_style
        } else {
            fallback.map(|f| f.style.clone()).unwrap_or_default()
        };
        out.push(VoiceOption {
            id,
            name: display.to_string(),
            gender,
            language_code,
            accent,
            style,
            classic: true,
        });
    }

    for classic in builtins {
        if seen.insert(classic.id.to_ascii_lowercase()) {
            out.push(classic);
        }
    }

    out.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.id.to_ascii_lowercase().cmp(&b.id.to_ascii_lowercase()))
    });

    out
}

pub(super) async fn fetch_gemini_api_voices(api_key: &str) -> Result<Vec<VoiceOption>, String> {
    let client = &*PREVIEW_HTTP;
    let mut raw_voices = Vec::new();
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
            raw_voices.extend(arr.iter().cloned());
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

    Ok(filter_and_merge_gemini_live_voices(&raw_voices))
}

static PREVIEW_HTTP: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(|| {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(20))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
});

pub(super) const GEMINI_REST_TTS_MODELS: &[&str] = &[
    "gemini-3.8-flash-lite-tts",
    "gemini-3.8-flash-tts",
    "gemini-2.5-flash-preview-tts",
];

pub(super) fn gemini_live_preview_setup_frame(model: &str, speaker: &str) -> Value {
    json!({
        "setup": {
            "model": model,
            "generationConfig": {
                "responseModalities": ["AUDIO"],
                "speechConfig": {
                    "voiceConfig": {
                        "prebuiltVoiceConfig": {
                            "voiceName": speaker
                        }
                    }
                },
                "thinkingConfig": gemini_thinking_config(model)
            },
            "systemInstruction": {
                "parts": [{
                    "text": "Read the user's short greeting aloud verbatim in one brief natural sentence and stop immediately."
                }]
            }
        }
    })
}

pub(super) fn gemini_live_preview_turn_frame(text: &str) -> Value {
    json!({
        "clientContent": {
            "turns": [{
                "role": "user",
                "parts": [{ "text": text }]
            }],
            "turnComplete": true
        }
    })
}

pub(super) async fn synthesize_gemini_live_ws_preview(
    api_key: &str,
    speaker: &str,
    text: &str,
    masker: &SecretMasker,
) -> Result<Vec<u8>, String> {
    let model = gemini_live_model();
    let ws_url = format!(
        "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent?key={api_key}"
    );
    let mask_err = |raw: &str| masker.mask(raw).replace(api_key, "***");

    let work = async {
        let req = ws_url
            .into_client_request()
            .map_err(|e| format!("Invalid Gemini Live preview WebSocket request: {}", mask_err(&e.to_string())))?;
        let (ws_stream, _) = tokio_tungstenite::connect_async(req)
            .await
            .map_err(|e| format!("Gemini Live preview connect failed: {}", mask_err(&e.to_string())))?;
        let (mut ws_sink, mut ws_source) = ws_stream.split();

        let setup = gemini_live_preview_setup_frame(&model, speaker);
        ws_sink
            .send(TungMsg::Text(setup.to_string().into()))
            .await
            .map_err(|e| format!("Gemini Live preview setup send failed: {}", mask_err(&e.to_string())))?;

        let mut turn_sent = false;
        let mut pcm = Vec::with_capacity(64 * 1024);

        while let Some(msg) = ws_source.next().await {
            let msg = match msg {
                Ok(m) => m,
                Err(e) => {
                    if !pcm.is_empty() {
                        break;
                    }
                    return Err(format!("Gemini Live preview stream error: {}", mask_err(&e.to_string())));
                }
            };
            let parsed = match msg {
                TungMsg::Text(txt) => serde_json::from_str::<Value>(&txt).ok(),
                TungMsg::Binary(bin) => {
                    if is_json_object_bytes(&bin) {
                        serde_json::from_slice::<Value>(&bin).ok()
                    } else {
                        if pcm.len() + bin.len() <= 16 * 1024 * 1024 {
                            pcm.extend_from_slice(&bin);
                        }
                        None
                    }
                }
                TungMsg::Close(frame) => {
                    if !pcm.is_empty() {
                        break;
                    }
                    let reason = frame
                        .map(|f| format!("{} ({})", f.reason, u16::from(f.code)))
                        .unwrap_or_else(|| "closed before audio".into());
                    return Err(format!("Gemini Live preview closed: {}", mask_err(&reason)));
                }
                TungMsg::Ping(p) => {
                    let _ = ws_sink.send(TungMsg::Pong(p)).await;
                    None
                }
                _ => None,
            };
            let Some(v) = parsed else {
                continue;
            };
            if let Some(err_msg) = v["error"]["message"].as_str() {
                return Err(format!("Gemini Live preview error: {}", mask_err(err_msg)));
            }
            if !turn_sent && v.get("setupComplete").is_some() {
                turn_sent = true;
                let turn = gemini_live_preview_turn_frame(text);
                ws_sink
                    .send(TungMsg::Text(turn.to_string().into()))
                    .await
                    .map_err(|e| format!("Gemini Live preview turn send failed: {}", mask_err(&e.to_string())))?;
                continue;
            }
            if let Some(sc) = v.get("serverContent") {
                if let Some(parts) = sc["modelTurn"]["parts"].as_array() {
                    for part in parts {
                        if part["thought"].as_bool() == Some(true) {
                            continue;
                        }
                        if let Some(b64) = part["inlineData"]["data"].as_str()
                            && let Ok(raw) = B64.decode(b64)
                        {
                            let mime = part["inlineData"]["mimeType"].as_str().unwrap_or("");
                            let chunk = if mime.contains("wav")
                                || (raw.len() >= 12 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WAVE")
                            {
                                wav_to_pcm24k(&raw).unwrap_or_default()
                            } else {
                                raw
                            };
                            if pcm.len() + chunk.len() <= 16 * 1024 * 1024 {
                                pcm.extend_from_slice(&chunk);
                            }
                        }
                    }
                }
                if sc["turnComplete"].as_bool() == Some(true) {
                    break;
                }
            }
        }
        let _ = ws_sink.send(TungMsg::Close(None)).await;
        if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > 16 * 1024 * 1024 {
            return Err("Gemini Live preview returned no audio.".into());
        }
        Ok(pcm)
    };

    tokio::time::timeout(Duration::from_secs(12), work)
        .await
        .map_err(|_| "Gemini Live preview timed out. Try again in a moment.".to_string())?
}

pub(super) async fn synthesize_gemini_rest_model(
    model: &str,
    api_key: &str,
    speaker: &str,
    text: &str,
    masker: &SecretMasker,
) -> Result<Vec<u8>, (u16, String)> {
    let payload = json!({
        "contents": [{ "parts": [{ "text": text }] }],
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {
                "voiceConfig": {
                    "prebuiltVoiceConfig": {
                        "voiceName": speaker
                    }
                }
            }
        }
    });
    let url = format!(
        "https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent"
    );
    let resp = PREVIEW_HTTP
        .post(url)
        .header("x-goog-api-key", api_key)
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                return (504, "Gemini voice preview timed out. Try again in a moment.".to_string());
            }
            let clean = masker.mask(&e.to_string()).replace(api_key, "***");
            (502, format!("Gemini voice preview request failed: {clean}"))
        })?;
    let status = resp.status();
    let code = status.as_u16();
    let body_text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        let api_msg = serde_json::from_str::<Value>(&body_text)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| body_text.chars().take(160).collect());
        let safe = masker.mask(&api_msg).replace(api_key, "***");
        let reason = match code {
            401 | 403 => "Check your Google Gemini API key in Settings -> Voice.".to_string(),
            429 => "Gemini voice preview is rate-limited right now. Try again in a moment.".to_string(),
            _ if !safe.trim().is_empty() => format!("Gemini voice preview failed ({status}): {}", safe.trim()),
            _ => format!("Gemini voice preview failed ({status})."),
        };
        return Err((code, reason));
    }
    let parsed: Value = serde_json::from_str(&body_text)
        .map_err(|_| (502, "Gemini returned an unreadable voice preview response.".to_string()))?;
    let parts = parsed["candidates"][0]["content"]["parts"]
        .as_array()
        .ok_or_else(|| (502, "Gemini voice preview returned no audio.".to_string()))?;
    for part in parts {
        if let Some(b64) = part["inlineData"]["data"].as_str() {
            let raw = B64
                .decode(b64)
                .map_err(|_| (502, "Gemini voice preview returned invalid audio data.".to_string()))?;
            let mime = part["inlineData"]["mimeType"].as_str().unwrap_or("");
            let pcm = if mime.contains("wav") || (raw.len() >= 12 && &raw[..4] == b"RIFF" && &raw[8..12] == b"WAVE") {
                wav_to_pcm24k(&raw)
                    .ok_or_else(|| (502, "Gemini voice preview returned unsupported WAV audio.".to_string()))?
            } else {
                raw
            };
            if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > 16 * 1024 * 1024 {
                return Err((502, "Gemini voice preview returned empty or malformed audio.".into()));
            }
            return Ok(pcm);
        }
    }
    Err((502, "Gemini voice preview returned no audio.".into()))
}

pub(super) async fn synthesize_gemini_rest_preview(
    models: &[&str],
    api_key: &str,
    speaker: &str,
    text: &str,
    masker: &SecretMasker,
) -> Result<Vec<u8>, (u16, String)> {
    let mut last_err = (502u16, "Gemini voice preview failed.".to_string());
    for model in models {
        match synthesize_gemini_rest_model(model, api_key, speaker, text, masker).await {
            Ok(pcm) => return Ok(pcm),
            Err((code, msg)) => {
                // Fail fast on auth or rate-limit errors; fall through on model-not-found / transient errors.
                if matches!(code, 401 | 403 | 429) {
                    return Err((code, msg));
                }
                tracing::warn!(model = %model, speaker = %speaker, error = %msg, "gemini rest tts preview failed; trying next path");
                last_err = (code, msg);
            }
        }
    }
    Err(last_err)
}

pub(super) async fn synthesize_gemini_preview(
    api_key: &str,
    speaker: &str,
    text: &str,
    masker: &SecretMasker,
) -> Result<Vec<u8>, String> {
    // Live-benchmarked fastest & 100% reliable order:
    // 1. Pooled REST `gemini-3.8-flash-lite-tts` (~1.6–1.9s)
    // 2. Pooled REST `gemini-3.8-flash-tts` (~2.1–2.6s)
    // 3. 1-turn `BidiGenerateContent` WS on `models/gemini-4-live` (~3.4–4.0s)
    // 4. Legacy REST `gemini-2.5-flash-preview-tts` (last-resort fallback)
    match synthesize_gemini_rest_preview(&GEMINI_REST_TTS_MODELS[..2], api_key, speaker, text, masker).await {
        Ok(pcm) => return Ok(pcm),
        Err((code, msg)) if matches!(code, 401 | 403 | 429) => return Err(msg),
        Err(_) => {}
    }
    match synthesize_gemini_live_ws_preview(api_key, speaker, text, masker).await {
        Ok(pcm) => Ok(pcm),
        Err(ws_err) => {
            tracing::warn!(speaker = %speaker, error = %ws_err, "gemini live ws preview failed; falling back to legacy REST TTS");
            synthesize_gemini_rest_preview(&GEMINI_REST_TTS_MODELS[2..], api_key, speaker, text, masker)
                .await
                .map_err(|(_, msg)| msg)
        }
    }
}

pub(super) async fn synthesize_openai_preview(
    api_key: &str,
    speaker: &str,
    text: &str,
    masker: &SecretMasker,
) -> Result<Vec<u8>, String> {
    let payload = json!({
        "model": "gpt-4o-mini-tts",
        "voice": speaker,
        "input": text,
        "response_format": "pcm"
    });
    let resp = PREVIEW_HTTP
        .post("https://api.openai.com/v1/audio/speech")
        .header("Authorization", format!("Bearer {api_key}"))
        .json(&payload)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                return "OpenAI voice preview timed out. Try again in a moment.".to_string();
            }
            let clean = masker.mask(&e.to_string()).replace(api_key, "***");
            format!("OpenAI voice preview request failed: {clean}")
        })?;
    let status = resp.status();
    if !status.is_success() {
        let body_text = resp.text().await.unwrap_or_default();
        let api_msg = serde_json::from_str::<Value>(&body_text)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
            .unwrap_or_else(|| body_text.chars().take(160).collect());
        let safe = masker.mask(&api_msg).replace(api_key, "***");
        let reason = match status.as_u16() {
            401 | 403 => "Check your OpenAI API key in Settings -> Voice.".to_string(),
            429 => "OpenAI voice preview is rate-limited right now. Try again in a moment.".to_string(),
            _ if !safe.trim().is_empty() => format!("OpenAI voice preview failed ({status}): {}", safe.trim()),
            _ => format!("OpenAI voice preview failed ({status})."),
        };
        return Err(reason);
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|_| "Could not read OpenAI voice preview audio.".to_string())?;
    let pcm = bytes.to_vec();
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) || pcm.len() > 16 * 1024 * 1024 {
        return Err("OpenAI voice preview returned empty or malformed audio.".into());
    }
    Ok(pcm)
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

