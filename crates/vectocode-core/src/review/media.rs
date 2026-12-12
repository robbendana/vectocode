//! Local, seekable windows. Media bytes stay on disk. Only bounded JPEGs,
//! masked text and explicit continuation positions leave this module.
use super::*;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::Read;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::Semaphore;

static EXTRACTORS: Semaphore = Semaphore::const_new(2);
const CHANGED: &str =
    "This recording changed during review. Reopen it before selecting more excerpts.";
const BAD_INPUT: &str = "The local decoder could not read this clip. Check the file format and seek to a playable position.";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MediaExtractOptions {
    pub max_frames: usize,
    pub start_sec: f64,
    pub window_sec: f64,
    pub transcribe: bool,
    pub source_version: Option<String>,
}

impl Default for MediaExtractOptions {
    fn default() -> Self {
        Self {
            max_frames: 6,
            start_sec: 0.,
            window_sec: 30.,
            transcribe: true,
            source_version: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaKeyframe {
    pub timestamp_sec: f64,
    pub label: String,
    pub path: Option<String>,
    pub data_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranscriptSegment {
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaExtractResult {
    pub path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub source_version: String,
    pub duration_seconds: Option<f64>,
    pub extractor: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub next_start_sec: Option<f64>,
    pub has_audio: bool,
    pub keyframes: Vec<MediaKeyframe>,
    pub transcript_segments: Vec<TranscriptSegment>,
    pub transcript_status: String,
    pub transcript_excerpt: String,
    pub warnings: Vec<String>,
    pub provider_routing_note: String,
}

pub fn open_media(root: &Path, path: &str) -> ReviewResult<(String, File)> {
    let rel = path.trim().replace('\\', "/");
    let denied = || {
        ReviewError::Forbidden("Choose a regular, non-secret file in this working copy. Links and external paths are blocked.".into())
    };
    if rel.is_empty()
        || rel.contains(':')
        || rel.chars().any(char::is_control)
        || !is_safe_relative_path(&rel)
        || is_forbidden_secret_path(&rel)
    {
        return Err(denied());
    }
    let full = crate::git::workspace_child(root, &rel).map_err(|_| denied())?;
    if !full.is_file() {
        return Err(ReviewError::NotFound(
            "The selected media file was not found.".into(),
        ));
    }
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let file = options.open(&full)?;
    if !file.metadata()?.is_file() {
        return Err(denied());
    }
    let root = root.canonicalize()?;
    let expected = root.join(&rel);
    if full.canonicalize()? != expected {
        return Err(denied());
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        if std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))? != expected {
            return Err(denied());
        }
    }
    Ok((rel, file))
}

fn version(root: &Path, rel: &str, file: &File) -> ReviewResult<String> {
    let metadata = file.metadata()?;
    let mut hash = Sha256::new();
    hash.update(format!(
        "{:?}:{rel}:{}:{:?}",
        root,
        metadata.len(),
        metadata.modified()?
    ));
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.update(format!(
            "{}:{}:{}:{}",
            metadata.dev(),
            metadata.ino(),
            metadata.ctime(),
            metadata.ctime_nsec()
        ));
    }
    Ok(format!("{:x}", hash.finalize()))
}

struct Source<'a> {
    file: &'a File,
    path: std::path::PathBuf,
    mime: &'a str,
}

impl Source<'_> {
    // Force a concrete demuxer. Never auto-detect playlists, concat scripts
    // or external streams. Unix decoders seek through the pinned descriptor.
    fn command(&self, tool: &str, seek: Option<f64>) -> ReviewResult<Command> {
        let format = match self.mime {
            "video/mp4" | "video/quicktime" | "audio/mp4" => "mov",
            "video/x-matroska" | "video/webm" => "matroska",
            "audio/mpeg" => "mp3",
            "audio/wav" => "wav",
            "audio/ogg" => "ogg",
            "audio/flac" => "flac",
            _ => {
                return Err(ReviewError::Invalid(
                    "Choose an MP4, WebM, MOV, MKV, MP3, WAV, M4A, Ogg or FLAC file.".into(),
                ));
            }
        };
        let mut cmd = Command::new(tool);
        crate::adapters::no_window_tokio(&mut cmd);
        cmd.kill_on_drop(true)
            .stdin(Stdio::from(self.file.try_clone()?))
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .env_remove("FFREPORT")
            .args(["-v", "error", "-max_alloc", "134217728"]);
        if let Some(t) = seek {
            cmd.args([
                "-nostdin",
                "-xerror",
                "-threads",
                "1",
                "-filter_threads",
                "1",
                "-ss",
                &format!("{t:.6}"),
            ]);
        }
        cmd.args(["-protocol_whitelist", "file", "-f", format, "-i"]);
        if cfg!(target_os = "linux") {
            cmd.arg("/proc/self/fd/0");
        } else if cfg!(unix) {
            cmd.arg("/dev/fd/0");
        } else {
            cmd.arg(&self.path);
        }
        Ok(cmd)
    }

    async fn probe(&self) -> ReviewResult<(f64, bool, bool)> {
        let mut command = self.command("ffprobe", None)?;
        command.args([
            "-show_entries",
            "format=duration:stream=codec_type,duration:stream_disposition=attached_pic",
            "-of",
            "json",
        ]);
        let info: Value = serde_json::from_slice(&bounded(command, 64 * 1024).await?)
            .map_err(|_| ReviewError::Invalid(BAD_INPUT.into()))?;
        let mut video = false;
        let mut audio = false;
        let seconds = |x: &Value| {
            x.as_str()
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0.)
        };
        let mut duration = seconds(&info["format"]["duration"]).unwrap_or(0.);
        for stream in info["streams"].as_array().into_iter().flatten() {
            if stream["disposition"]["attached_pic"] == 1 {
                continue;
            }
            video |= stream["codec_type"] == "video";
            audio |= stream["codec_type"] == "audio";
            duration = duration.max(seconds(&stream["duration"]).unwrap_or(0.));
        }
        if duration <= 0. || duration > 9e12 || !(video || audio) {
            return Err(ReviewError::Invalid(BAD_INPUT.into()));
        }
        Ok((duration, video, audio))
    }

    async fn sample(&self, t: f64) -> ReviewResult<MediaKeyframe> {
        let mut cmd = self.command("ffmpeg", Some(t))?;
        cmd.args(["-map","0:V:0","-an","-sn","-dn","-frames:v","1","-vf","scale=w='min(iw,960)':h='min(ih,720)':force_original_aspect_ratio=decrease:force_divisible_by=2",
            "-threads","1","-q:v","4","-f","image2pipe","-c:v","mjpeg","pipe:1"]);
        let bytes = bounded(cmd, 768 * 1024).await?;
        if !bytes.starts_with(&[255, 216, 255]) || !bytes.ends_with(&[255, 217]) {
            return Err(ReviewError::Invalid(BAD_INPUT.into()));
        }
        let total = t.floor() as u64;
        Ok(MediaKeyframe {
            timestamp_sec: t,
            label: format!(
                "{:02}:{:02}:{:02}.{:03}",
                total / 3600,
                total / 60 % 60,
                total % 60,
                (t.fract() * 1000.) as u64
            ),
            path: None,
            data_url: format!("data:image/jpeg;base64,{}", B64.encode(bytes)),
        })
    }

    async fn clip(&self, start: f64, end: f64) -> ReviewResult<Vec<u8>> {
        let mut cmd = self.command("ffmpeg", Some(start))?;
        cmd.args([
            "-map",
            "0:a:0",
            "-vn",
            "-sn",
            "-dn",
            "-t",
            &format!("{:.6}", end - start),
            "-ac",
            "1",
            "-ar",
            "16000",
            "-f",
            "s16le",
            "-c:a",
            "pcm_s16le",
            "pipe:1",
        ]);
        let pcm = bounded(cmd, 16 * 32_000).await?;
        if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
            return Err(ReviewError::Invalid(BAD_INPUT.into()));
        }
        Ok(wav(&pcm))
    }
}

fn wav(pcm: &[u8]) -> Vec<u8> {
    let len = pcm.len() as u32;
    let mut output = Vec::with_capacity(44 + pcm.len());
    output.extend(b"RIFF");
    output.extend((36 + len).to_le_bytes());
    output.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    output.extend(16000_u32.to_le_bytes());
    output.extend(32000_u32.to_le_bytes());
    output.extend(b"\x02\0\x10\0data");
    output.extend(len.to_le_bytes());
    output.extend(pcm);
    output
}

async fn bounded(mut command: Command, cap: usize) -> ReviewResult<Vec<u8>> {
    let tool = command
        .as_std()
        .get_program()
        .to_string_lossy()
        .into_owned();
    let task = async {
        let mut child = command.spawn().map_err(|_| {
            ReviewError::Invalid(format!(
                "Install {tool} locally or check its executable permissions, then retry."
            ))
        })?;
        let mut out = Vec::new();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| ReviewError::Invalid(BAD_INPUT.into()))?;
        stdout.take(cap as u64 + 1).read_to_end(&mut out).await?;
        if out.len() > cap {
            return Err(ReviewError::Invalid(
                "This sample is too large to preview. Try a different timestamp.".into(),
            ));
        }
        if !child.wait().await?.success() {
            return Err(ReviewError::Invalid(BAD_INPUT.into()));
        }
        Ok(out)
    };
    tokio::time::timeout(Duration::from_secs(25), task)
        .await
        .map_err(|_| {
            ReviewError::Invalid(format!(
                "{tool} timed out. Try a shorter window or fewer samples."
            ))
        })?
}

async fn transcript(
    source: &Source<'_>,
    data_dir: &Path,
    masker: &SecretMasker,
    out: &mut MediaExtractResult,
) {
    if !crate::voice::packs::ready(data_dir, "whisper") {
        out.transcript_status = "unavailable".into();
        out.warnings.push("Install and verify the local Whisper pack in Voice settings, then retry this window. No recording was uploaded.".into());
        return;
    }
    let mut at = out.start_sec;
    while at < out.end_sec {
        let end = (at + 15.).min(out.end_sec);
        let audio = match source.clip(at, end).await {
            Ok(audio) => audio,
            Err(error) => {
                out.transcript_status = "unavailable".into();
                out.warnings
                    .push(format!("Audio could not be decoded at {at:.2}s. {error}"));
                return;
            }
        };
        let actual = (at + (audio.len() - 44) as f64 / 32_000.).min(end);
        let text = if audio[44..].iter().all(|v| *v == 0) {
            String::new()
        } else {
            match crate::voice::packs::transcribe(data_dir, &audio).await {
                Ok(text) => masker.mask(text.trim()),
                Err(reason) => {
                    out.transcript_status = "unavailable".into();
                    out.warnings.push(format!(
                        "No transcript for this window at {at:.2}s. {}",
                        masker.mask(&reason)
                    ));
                    return;
                }
            }
        };
        if !text.is_empty() {
            out.transcript_segments.push(TranscriptSegment {
                start_sec: at,
                end_sec: actual,
                text,
            });
        }
        at = end;
    }
    out.transcript_status = if out.transcript_segments.is_empty() {
        "silent"
    } else {
        "ready"
    }
    .into();
    out.transcript_excerpt = out
        .transcript_segments
        .iter()
        .map(|s| format!("[{:.2}–{:.2}s] {}", s.start_sec, s.end_sec, s.text))
        .collect::<Vec<_>>()
        .join("\n");
}

pub async fn extract_local_media(
    root: &Path,
    data_dir: &Path,
    path: &str,
    options: MediaExtractOptions,
    masker: &SecretMasker,
) -> ReviewResult<MediaExtractResult> {
    let _permit = EXTRACTORS.try_acquire().map_err(|_| {
        ReviewError::Conflict(
            "Two media windows are being decoded. Wait for one to finish, then retry.".into(),
        )
    })?;
    let (rel, file) = open_media(root, path)?;
    let (mime, kind) = detect_media_mime_and_kind(&rel);
    let token = version(root, &rel, &file)?;
    if options.source_version.as_ref().is_some_and(|v| v != &token) {
        return Err(ReviewError::Conflict(CHANGED.into()));
    }
    let mut out=MediaExtractResult{
        path:rel.clone(),kind:kind.into(),size_bytes:file.metadata()?.len(),source_version:token,
        duration_seconds:None,extractor:"rust_fallback".into(),start_sec:0.,end_sec:0.,next_start_sec:None,
        has_audio:false,keyframes:vec![],transcript_segments:vec![],transcript_status:"no_audio".into(),
        transcript_excerpt:String::new(),warnings:vec![],
        provider_routing_note:"The source stays local. Only explicitly selected excerpts and supported images can be included when you send a message.".into(),
    };
    if kind == "document" && is_text_mime(mime) {
        let mut bytes = vec![];
        file.take(4096).read_to_end(&mut bytes)?;
        out.transcript_excerpt = masker
            .mask(&String::from_utf8_lossy(&bytes))
            .chars()
            .take(1000)
            .collect();
        return Ok(out);
    }
    let start = options.start_sec;
    if !start.is_finite()
        || start < 0.
        || !(1.0..=90.).contains(&options.window_sec)
        || !(1..=12).contains(&options.max_frames)
    {
        return Err(ReviewError::Invalid(
            "Choose a nonnegative start, a 1–90 second window and 1–12 images per window.".into(),
        ));
    }
    let source = Source {
        file: &file,
        path: root.join(&rel),
        mime,
    };
    let (duration, video, audio) = source.probe().await?;
    if start >= duration {
        return Err(ReviewError::Invalid(format!(
            "This recording ends at {duration:.3}s. Choose an earlier position."
        )));
    }
    let end = (start + options.window_sec).min(duration);
    out.extractor = "ffmpeg".into();
    out.duration_seconds = Some(duration);
    out.has_audio = audio;
    out.start_sec = start;
    out.end_sec = end;
    out.next_start_sec = (end < duration).then_some(end);
    if video {
        for index in 0..options.max_frames {
            let t = start + (end - start) * index as f64 / options.max_frames as f64;
            match source.sample(t).await {
                Ok(frame) => out.keyframes.push(frame),
                Err(e) if !out.keyframes.is_empty() => {
                    out.warnings.push(format!("No image at {t:.3}s. {e}"));
                    break;
                }
                Err(e) => return Err(e),
            }
        }
    }
    if audio && options.transcribe {
        transcript(&source, data_dir, masker, &mut out).await;
        if out.transcript_status == "unavailable" {
            out.transcript_segments.clear();
        }
    } else if audio {
        out.transcript_status = "disabled".into();
    }
    if version(root, &rel, &open_media(root, &rel)?.1)? != out.source_version {
        return Err(ReviewError::Conflict(CHANGED.into()));
    }
    Ok(out)
}
