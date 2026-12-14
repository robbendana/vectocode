//! Key-free speech in a per-user directory. The worker receives a lock embedded
//! in this executable. Only an explicit install can download models or libraries.
use crate::adapters::{is_test_adapter_mode, no_window_tokio, resolve_bin_path};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use uuid::Uuid;

/// English voices exposed for the installed Kokoro model. HTTP services
/// provide their own catalog and keep an independent speaker preference.
pub const PACK_VOICES: &[(&str, &str)] = &[
    ("af_heart", "Heart"),
    ("af_bella", "Bella"),
    ("af_nicole", "Nicole"),
    ("af_sarah", "Sarah"),
    ("am_adam", "Adam"),
    ("am_michael", "Michael"),
    ("am_onyx", "Onyx"),
];

pub const KOKORO_HQ_EXTRA_VOICES: &[(&str, &str)] = &[("ef_dora", "Dora · Spanish")];

pub const KITTEN: &[(&str, &str)] = &[
    ("kitten_1", "Kitten 1"),
    ("kitten_2", "Kitten 2"),
    ("kitten_3", "Kitten 3"),
    ("kitten_4", "Kitten 4"),
    ("kitten_5", "Kitten 5"),
    ("kitten_6", "Kitten 6"),
    ("kitten_7", "Kitten 7"),
    ("kitten_8", "Kitten 8"),
];
pub const PIPER: &[(&str, &str)] = &[("es_MX-claude-high", "Claude · Mexico")];

pub fn voices(pack: &str) -> &'static [(&'static str, &'static str)] {
    match pack {
        "kitten" => KITTEN,
        "piper" => PIPER,
        "kokoro" => PACK_VOICES,
        "kokoro-hq" => &[
            ("af_heart", "Heart"),
            ("af_bella", "Bella"),
            ("af_nicole", "Nicole"),
            ("af_sarah", "Sarah"),
            ("am_adam", "Adam"),
            ("am_michael", "Michael"),
            ("am_onyx", "Onyx"),
            ("ef_dora", "Dora · Spanish"),
        ],
        _ => &[],
    }
}

// These two models require the eSpeak frontend present in 1.13.8. Keep
// existing Whisper and Kokoro installations on their original verified lock.
const EXTRA_LOCK: &str = include_str!("speech-extra.lock.json");
static EXTRA: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(EXTRA_LOCK).expect("local TTS lock"));
static EXTRA_DIGEST: LazyLock<Vec<u8>> =
    LazyLock::new(|| Sha256::digest(EXTRA_LOCK.as_bytes()).to_vec());
fn lock(pack: &str) -> (&'static Value, &'static [u8]) {
    if matches!(pack, "kitten" | "piper") {
        (&EXTRA, &EXTRA_DIGEST)
    } else {
        (&SPEC, &VERIFIED)
    }
}

const LOCK: &str = include_str!("speech.lock.json");
const WORKER: &str = include_str!("pack_runner.py");
const KOKORO_HQ_WORKER: &str = include_str!("kokoro_runner.py");
static KOKORO_HQ_VERIFIED: LazyLock<Vec<u8>> = LazyLock::new(|| {
    Sha256::digest(concat!(
        "kokoro-hq-v1:",
        "6e742170d309016e5891a994e1ce1559c702a2ccd0075e67ef7157974f6406cb:",
        "bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d"
    ))
    .to_vec()
});
const KOKORO_HQ_DOWNLOAD_BYTES: u64 = 128 * 1024 * 1024;
const REQUIRES: &str = "Requires 64-bit CPython 3.10–3.14 on PATH (Windows ARM64 needs 3.11+) and 450 MiB free during setup.";
const OFFLINE: &str = "Install or verify this pack in Settings → Voice. No audio was sent online.";
const FILES: &str = "Cannot access this computer’s local voice pack directory.";
const ENGINE: &str = "The local speech engine failed. Verify the pack and check available memory.";
const UNSUPPORTED: &str = "Use standard 64-bit CPython 3.10–3.14 on Windows, Linux or macOS, on x64 or ARM64. Windows ARM64 needs 3.11+.";
const MAX_PCM: usize = 16 * 1024 * 1024;
const SPEECH_IDLE_SECS: u64 = 600;
const OWNER: &[u8] = b"VectoCode local speech v1\n";
static SPEC: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(LOCK).expect("embedded speech lock"));
static VERIFIED: LazyLock<Vec<u8>> = LazyLock::new(|| Sha256::digest(LOCK.as_bytes()).to_vec());

fn python() -> Option<PathBuf> {
    let candidates = if cfg!(windows) {
        ["python.exe", "python3.exe"]
    } else {
        ["python3", "python"]
    };
    candidates
        .into_iter()
        .filter_map(resolve_bin_path)
        .find(|p| {
            p.is_absolute()
                && !p.components().any(|part| {
                    part.as_os_str()
                        .to_string_lossy()
                        .eq_ignore_ascii_case("WindowsApps")
                })
        })
}

fn directory(dir: &Path, pack: &str) -> Result<PathBuf, String> {
    if !matches!(pack, "whisper" | "kokoro" | "kokoro-hq" | "piper" | "kitten") {
        return Err("Choose Whisper or Kokoro.".into());
    }
    let root = dir.join("speech-v1");
    let path = root.join(pack);
    if root.is_symlink() || path.is_symlink() {
        return Err(FILES.into());
    }
    Ok(path)
}

fn kokoro_hq_venv_python(root: &Path) -> PathBuf {
    if cfg!(windows) {
        root.join("venv").join("Scripts").join("python.exe")
    } else {
        root.join("venv").join("bin").join("python")
    }
}

fn matches_file(path: &Path, bytes: &[u8]) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == bytes.len() as u64)
        && fs::read(path).is_ok_and(|x| x == bytes)
}

fn installed(root: &Path) -> bool {
    matches_file(&root.join("owner"), OWNER)
}

/// Cheap preflight. The worker verifies the full model and both pinned runtime
/// archives immediately before importing code or using a model.
pub fn ready(dir: &Path, pack: &str) -> bool {
    if pack == "kokoro-hq" {
        return directory(dir, "kokoro-hq").is_ok_and(|root| {
            installed(&root)
                && matches_file(&root.join("verified"), &KOKORO_HQ_VERIFIED)
                && root.join("model").join("kokoro-v1.0.int8.onnx").is_file()
                && root.join("model").join("voices-v1.0.bin").is_file()
                && kokoro_hq_venv_python(&root).is_file()
        });
    }
    directory(dir, pack).is_ok_and(|root| {
        let model = if pack == "whisper" {
            "tiny-decoder.int8.onnx"
        } else if pack == "piper" {
            "es_MX-claude-high.onnx"
        } else {
            "model.int8.onnx"
        };
        installed(&root)
            && matches_file(&root.join("verified"), lock(pack).1)
            && root.join("model").join(model).is_file()
            && root.join("core.whl").is_file()
            && root.join("binding.whl").is_file()
            && python().is_some()
    })
}

/// Unified Kokoro quality tier reported across `/api/voice/packs` and `/api/voice/status`.
pub fn kokoro_tier(dir: &Path) -> &'static str {
    if ready(dir, "kokoro-hq") {
        "hd_onnx"
    } else if ready(dir, "kokoro") {
        "standard_int8"
    } else {
        "none"
    }
}

pub fn status(dir: &Path) -> Value {
    maybe_schedule_orphan_sweep(dir);
    let runtime = |spec: &Value| {
        spec["platforms"]
            .as_object()
            .unwrap()
            .values()
            .map(|t| {
                let core = t["core"]["size"].as_u64().unwrap();
                core + t
                    .as_object()
                    .unwrap()
                    .iter()
                    .filter(|(k, _)| *k != "core")
                    .filter_map(|(_, v)| v["size"].as_u64())
                    .max()
                    .unwrap()
            })
            .max()
            .unwrap()
    };
    let entry = |pack: &str, license: &str, description: &str| {
        let present = directory(dir, pack).is_ok_and(|p| installed(&p));
        let usable = ready(dir, pack);
        let detail = if python().is_none() {
            "Python was not found. Install 64-bit CPython 3.10–3.14 on PATH and restart VectoCode."
        } else if present && !usable {
            "Verify this pack or remove it and install it again."
        } else {
            description
        };
        json!({"installed":present, "ready":usable, "detail":detail,
            "downloadBytes":lock(pack).0["models"][pack]["size"].as_u64().unwrap()+runtime(lock(pack).0),
            "license":license, "requires":REQUIRES})
    };
    let voices = PACK_VOICES
        .iter()
        .map(|(id, name)| json!({"id":id,"label":name,"language":"English (US)"}))
        .collect::<Vec<_>>();
    let hq_present = directory(dir, "kokoro-hq").is_ok_and(|p| installed(&p));
    let hq_ready = ready(dir, "kokoro-hq");
    let hq_detail = if python().is_none() {
        "Python was not found. Install 64-bit CPython 3.10–3.14 on PATH and restart VectoCode."
    } else if hq_present && !hq_ready {
        "Verify Kokoro HQ or remove it and install it again."
    } else {
        "Kokoro 1.0 Hi-Fi (kokoro-onnx) · English (US) + Spanish (ef_dora) on CPU."
    };
    let kokoro_hq = json!({
        "installed": hq_present,
        "ready": hq_ready,
        "detail": hq_detail,
        "downloadBytes": KOKORO_HQ_DOWNLOAD_BYTES,
        "license": "Kokoro 1.0 (Apache 2.0), kokoro-onnx (MIT), ONNX Runtime (MIT), eSpeak NG (GPLv3+).",
        "requires": REQUIRES,
    });
    let tier = kokoro_tier(dir);
    json!({
        "whisper":entry("whisper","Whisper (MIT), sherpa-onnx (Apache 2.0) and ONNX Runtime (MIT).","Whisper tiny · multilingual dictation on CPU."),
        "kokoro":entry("kokoro","Kokoro and sherpa-onnx (Apache 2.0), eSpeak NG (GPLv3+) and ONNX Runtime (MIT).","Kokoro 1.0 · English (US) on CPU."),
        "kokoroHq":kokoro_hq,
        "kokoroHqReady":hq_ready,
        "kokoroTier":tier,
        "piper":entry("piper","Piper es_MX Claude (dataset Apache 2.0), sherpa-onnx (Apache 2.0), eSpeak NG (GPLv3+) and ONNX Runtime (MIT).","Piper · Spanish (Mexico) on CPU."),
        "kitten":entry("kitten","Kitten Nano 0.8 and sherpa-onnx (Apache 2.0), eSpeak NG (GPLv3+) and ONNX Runtime (MIT).","Kitten Nano 0.8 · English on CPU."),
        "voices":voices
    })
}

// Reserve a pack through the operation, including cancellation and filesystem
// cleanup. A long installation never blocks the other pack's normal use.
static BUSY: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);
struct Lease(PathBuf);
impl Lease {
    fn get(path: &Path) -> Result<Self, String> {
        if !BUSY.lock().map_err(|_| ENGINE)?.insert(path.to_owned()) {
            return Err("This speech pack is in use. Try again once it finishes.".into());
        }
        Ok(Self(path.to_owned()))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Ok(mut busy) = BUSY.lock() {
            busy.remove(&self.0);
        }
    }
}

struct Scratch(PathBuf);
impl Scratch {
    fn create(parent: &Path) -> Result<Self, String> {
        let path = parent.join(format!(".voice-{}", Uuid::new_v4()));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(|_| FILES)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        if let Err(err) = fs::remove_dir_all(&self.0) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(error = %err, "failed to remove temporary voice scratch directory");
            }
        }
    }
}

const ORPHAN_SCRATCH_MAX_AGE: Duration = Duration::from_secs(15 * 60);
static SWEPT_DIRS: LazyLock<Mutex<HashSet<PathBuf>>> = LazyLock::new(Mutex::default);

fn maybe_schedule_orphan_sweep(dir: &Path) {
    let target = dir.to_path_buf();
    let should_sweep = SWEPT_DIRS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(target.clone());
    if !should_sweep {
        return;
    }
    std::thread::spawn(move || {
        sweep_orphaned_scratch_dirs(&target);
    });
}

/// Remove orphaned `.voice-*` temporary directories older than 15 minutes.
pub fn sweep_orphaned_scratch_dirs(dir: &Path) -> usize {
    sweep_orphaned_scratch_dirs_older_than(dir, ORPHAN_SCRATCH_MAX_AGE)
}

fn sweep_orphaned_scratch_dirs_older_than(dir: &Path, max_age: Duration) -> usize {
    let active_scratches: HashSet<PathBuf> = READERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .values()
        .map(|r| r.scratch.0.clone())
        .collect();
    let now = SystemTime::now();
    let mut removed = 0usize;
    for container in [dir.join("speech-v1"), dir.to_path_buf()] {
        let Ok(entries) = fs::read_dir(&container) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.starts_with(".voice-") || active_scratches.contains(&path) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let age = meta
                .modified()
                .ok()
                .and_then(|m| now.duration_since(m).ok())
                .unwrap_or_default();
            if age < max_age {
                continue;
            }
            match fs::remove_dir_all(&path) {
                Ok(()) => removed += 1,
                Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                    tracing::warn!(error = %err, "failed to sweep orphaned voice scratch directory");
                }
                Err(_) => {}
            }
        }
    }
    removed
}

fn sanitize_worker_stderr(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let line = text
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())?;
    let trimmed: String = line.chars().take(240).collect();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn write_new(path: &Path, data: &[u8]) -> Result<(), String> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(data))
        .map_err(|_| FILES.into())
}

async fn worker(
    root: &Path,
    pack: &str,
    action: &str,
    speaker: &str,
    input: &[u8],
) -> Result<Vec<u8>, String> {
    let (mut cmd, _scratch, header) = command(root, pack, action, speaker)?;
    let cap = match action {
        "synthesize" => MAX_PCM,
        "transcribe" => 65536,
        _ => 0,
    };
    let limit = match action {
        "install" => 900,
        "synthesize" => 240,
        _ => 120,
    };
    let operation = async {
        let mut job = cmd.spawn().map_err(|_| UNSUPPORTED)?;
        let mut stdin = job.stdin.take().ok_or(ENGINE)?;
        let mut stdout = job.stdout.take().ok_or(ENGINE)?.take((cap + 1) as u64);
        let stderr_pipe = job.stderr.take();
        let mut data = Vec::new();
        let send = async move {
            stdin.write_all(&header).await?;
            stdin.write_all(input).await?;
            stdin.shutdown().await
        };
        let read_stderr = async move {
            let mut buf = Vec::new();
            if let Some(err_stream) = stderr_pipe {
                let _ = err_stream.take(4096).read_to_end(&mut buf).await;
            }
            buf
        };
        let (sent, read, err_bytes) = tokio::join!(send, stdout.read_to_end(&mut data), read_stderr);
        if data.len() > cap {
            return Err("Local speech output exceeded the supported size.".to_string());
        }
        let exit = job.wait().await.map_err(|_| ENGINE)?;
        if !exit.success() {
            let base = match exit.code() {
                Some(65) => UNSUPPORTED,
                Some(66) => {
                    "Download failed. Check access to GitHub Releases and files.pythonhosted.org, then try Install again."
                }
                Some(67) => {
                    "Voice pack integrity check failed. Remove this pack and install it again."
                }
                Some(68) => {
                    "Use a supported speaker, readable text or a mono 16-bit PCM recording up to two minutes long."
                }
                Some(70) => "Free at least 450 MiB on the local data drive, then retry setup.",
                _ => ENGINE,
            };
            if matches!(exit.code(), Some(65 | 67))
                && let Err(err) = fs::remove_file(root.join("verified"))
                && err.kind() != std::io::ErrorKind::NotFound
            {
                tracing::warn!(error = %err, "failed to clear invalid voice pack verified marker");
            }
            let detail = sanitize_worker_stderr(&err_bytes);
            return Err(match detail {
                Some(extra) => format!("{base} ({extra})"),
                None => base.to_owned(),
            });
        }
        sent.and(read).map_err(|_| ENGINE)?;
        Ok(data)
    };
    tokio::time::timeout(Duration::from_secs(limit), operation)
        .await
        .map_err(|_| "Local speech timed out. Check the pack or try a shorter request.")?
}

pub async fn manage(dir: &Path, pack: &str, action: &str) -> Result<Value, String> {
    let root = directory(dir, pack)?;
    let _lease = Lease::get(&root)?;
    evict_readers(&root);
    match action {
        "install" => {
            if is_test_adapter_mode() {
                return Err("Voice downloads are unavailable in demo mode.".into());
            }
            if root.exists() {
                return Err("Verify or remove the installed pack first.".into());
            }
            let parent = root.parent().ok_or(FILES)?;
            fs::create_dir_all(parent).map_err(|_| FILES)?;
            let staging = Scratch::create(parent)?;
            worker(&staging.0, pack, "install", "", &[]).await?;
            write_new(&staging.0.join("owner"), OWNER)?;
            let digest: &[u8] = if pack == "kokoro-hq" {
                &KOKORO_HQ_VERIFIED
            } else {
                lock(pack).1
            };
            write_new(&staging.0.join("verified"), digest)?;
            fs::rename(&staging.0, &root).map_err(|_| FILES)?;
        }
        "verify" if installed(&root) => {
            let marker = root.join("verified");
            if marker.exists() {
                fs::remove_file(&marker).map_err(|_| FILES)?;
            }
            worker(&root, pack, "verify", "", &[]).await?;
            let digest: &[u8] = if pack == "kokoro-hq" {
                &KOKORO_HQ_VERIFIED
            } else {
                lock(pack).1
            };
            write_new(&marker, digest)?;
        }
        "remove" if installed(&root) => fs::remove_dir_all(&root).map_err(|_| FILES)?,
        "verify" | "remove" => return Err(OFFLINE.into()),
        _ => return Err("Select Install, Verify or Remove.".into()),
    }
    Ok(status(dir))
}

pub async fn transcribe(dir: &Path, wav: &[u8]) -> Result<String, String> {
    if !(44..=12 * 1024 * 1024).contains(&wav.len())
        || &wav[..4] != b"RIFF"
        || &wav[8..12] != b"WAVE"
    {
        return Err("Record mono 16-bit WAV audio up to two minutes long.".into());
    }
    let root = directory(dir, "whisper")?;
    let _lease = Lease::get(&root)?;
    if !ready(dir, "whisper") {
        return Err(OFFLINE.into());
    }
    let bytes = worker(&root, "whisper", "transcribe", "", wav).await?;
    String::from_utf8(bytes).map_err(|_| ENGINE.into())
}

static SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Only prime an installed, selected voice. No downloads, audio or user text.
pub async fn prepare(dir: &Path, pack: &str) -> Result<(), String> {
    let _turn = SERIAL.lock().await;
    let effective = if pack == "kokoro" && ready(dir, "kokoro-hq") {
        "kokoro-hq"
    } else {
        pack
    };
    let root = directory(dir, effective)?;
    let _lease = Lease::get(&root)?;
    if !matches!(effective, "kokoro" | "kokoro-hq" | "kitten" | "piper") || !ready(dir, effective) {
        return Err(OFFLINE.into());
    }
    tokio::time::timeout(
        Duration::from_secs(75),
        read_pcm(&root, effective, voices(effective)[0].0, ""),
    )
    .await
    .map_err(|_| ENGINE)??;
    Ok(())
}

pub async fn synthesize(dir: &Path, text: &str, speaker: &str) -> Result<Vec<u8>, String> {
    let _turn = SERIAL.lock().await;
    let pack = if speaker == "ef_dora" {
        "kokoro-hq"
    } else {
        ["kokoro", "piper", "kitten"]
            .into_iter()
            .find(|p| voices(p).iter().any(|(id, _)| *id == speaker))
            .ok_or("Choose an installed voice and enter up to 1,200 characters.")?
    };
    if text.trim().is_empty() || text.chars().count() > 1200 {
        return Err("Choose an installed voice and enter up to 1,200 characters.".into());
    }
    // Prefer warm Hi-Fi kokoro-onnx engine whenever kokoro-hq is ready.
    let effective = if pack == "kokoro" && ready(dir, "kokoro-hq") {
        "kokoro-hq"
    } else {
        pack
    };
    let root = directory(dir, effective)?;
    let _lease = Lease::get(&root)?;
    if !ready(dir, effective) {
        return Err(OFFLINE.into());
    }
    let pcm = tokio::time::timeout(
        Duration::from_secs(240),
        read_pcm(&root, effective, speaker, text),
    )
    .await
    .map_err(|_| ENGINE)??;
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
        return Err(ENGINE.into());
    }
    Ok(pcm)
}

/// Strip Windows extended-length verbatim path prefixes (`\\?\C:\...`, `\\?\UNC\...`)
/// before passing paths to Python `venv.EnvBuilder` / `ensurepip`, which fails on `\\?\`.
pub(crate) fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix("//?/UNC/"))
    {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
    {
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

fn command(
    root: &Path,
    pack: &str,
    action: &str,
    speaker: &str,
) -> Result<(Command, Scratch, Vec<u8>), String> {
    let is_hq = pack == "kokoro-hq";
    let runtime = if is_hq && action != "install" {
        let venv_py = kokoro_hq_venv_python(root);
        if !venv_py.is_file() {
            return Err(OFFLINE.into());
        }
        venv_py
    } else {
        python().ok_or(UNSUPPORTED)?
    };
    let scratch = Scratch::create(root.parent().ok_or(FILES)?)?;
    let mut cmd = Command::new(runtime);
    if is_hq {
        // Venv Python needs site-packages enabled (no -S) for isolated kokoro-onnx.
        cmd.args(["-B", "-c", KOKORO_HQ_WORKER]);
    } else {
        cmd.args(["-I", "-B", "-S", "-c", WORKER]);
    }
    cmd.current_dir(&scratch.0)
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(if matches!(action, "install" | "verify") {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    for key in [
        "SystemRoot",
        "WINDIR",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_ARCHITEW6432",
        "TEMP",
        "TMP",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    // Only the installer needs the system HTTPS proxy and enterprise CA.
    // Recognition, verification and synthesis keep the isolated environment.
    if action == "install" {
        for key in [
            "HTTPS_PROXY",
            "https_proxy",
            "NO_PROXY",
            "no_proxy",
            "SSL_CERT_FILE",
            "SSL_CERT_DIR",
            "PATH",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    no_window_tokio(&mut cmd);
    let canonical_root = strip_windows_verbatim_prefix(&root.canonicalize().map_err(|_| FILES)?);
    let cfg = if is_hq {
        json!({
            "action": action,
            "pack": pack,
            "speaker": speaker,
            "root": canonical_root
        })
    } else {
        json!({
            "action": action,
            "pack": pack,
            "speaker": speaker,
            "lock": lock(pack).0,
            "root": canonical_root
        })
    };
    let mut header = cfg.to_string().into_bytes();
    header.push(b'\n');
    Ok((cmd, scratch, header))
}

// Keep verified local TTS workers warm in RAM per (pack, root) with a 10-minute
// idle auto-unload timer so load_runtime() + ONNX model load runs once per session.
// A worker is taken out of the pool while in flight so failure/cancellation drops it cleanly.
struct Reader {
    job: tokio::process::Child,
    scratch: Scratch,
    last: tokio::time::Instant,
}
static READERS: LazyLock<Mutex<HashMap<(String, PathBuf), Reader>>> = LazyLock::new(Mutex::default);

/// Gracefully terminate and drop all pooled warm TTS reader workers and remove
/// their temporary `.voice-*` scratch directories. Safe to call on server/desktop shutdown.
pub fn shutdown_readers() {
    let drained: Vec<Reader> = {
        let mut pool = READERS.lock().unwrap_or_else(|e| e.into_inner());
        pool.drain().map(|(_, r)| r).collect()
    };
    for mut reader in drained {
        if let Err(err) = reader.job.start_kill() {
            tracing::warn!(error = %err, "failed to terminate pooled voice reader during shutdown");
        }
        drop(reader);
    }
}

fn take_reader(pack: &str, root: &Path) -> Option<Reader> {
    let key = (pack.to_string(), root.to_path_buf());
    let mut pool = READERS.lock().unwrap_or_else(|e| e.into_inner());
    let mut reader = pool.remove(&key)?;
    match reader.job.try_wait() {
        Ok(None) => Some(reader),
        _ => None,
    }
}

fn evict_readers(root: &Path) {
    let mut pool = READERS.lock().unwrap_or_else(|e| e.into_inner());
    pool.retain(|(_, path), _| path != root);
}

async fn spawn_reader(root: &Path, pack: &str) -> Result<Reader, String> {
    let (mut cmd, scratch, header) = command(root, pack, "reader", "")?;
    let mut job = cmd.spawn().map_err(|_| UNSUPPORTED)?;
    job.stdin
        .as_mut()
        .ok_or(ENGINE)?
        .write_all(&header)
        .await
        .map_err(|_| ENGINE)?;
    Ok(Reader {
        job,
        scratch,
        last: tokio::time::Instant::now(),
    })
}

async fn exchange_reader_pcm(
    reader: &mut Reader,
    speaker: &str,
    text: &str,
) -> Result<Vec<u8>, String> {
    let mut line = json!({"text": text, "speaker": speaker})
        .to_string()
        .into_bytes();
    line.push(10);
    reader
        .job
        .stdin
        .as_mut()
        .ok_or(ENGINE)?
        .write_all(&line)
        .await
        .map_err(|_| ENGINE)?;
    let out = reader.job.stdout.as_mut().ok_or(ENGINE)?;
    let size = out.read_u32_le().await.map_err(|_| ENGINE)? as usize;
    if (size == 0 && !text.is_empty()) || size > MAX_PCM {
        return Err(ENGINE.into());
    }
    let mut data = vec![0; size];
    out.read_exact(&mut data).await.map_err(|_| ENGINE)?;
    Ok(data)
}

async fn read_pcm(root: &Path, pack: &str, speaker: &str, text: &str) -> Result<Vec<u8>, String> {
    let (mut reader, reused) = match take_reader(pack, root) {
        Some(r) => (r, true),
        None => (spawn_reader(root, pack).await?, false),
    };
    let data = match exchange_reader_pcm(&mut reader, speaker, text).await {
        Ok(pcm) => pcm,
        Err(_) if reused => {
            // Warm worker exited or broke pipe while idle: cleanly restart once.
            drop(reader);
            reader = spawn_reader(root, pack).await?;
            exchange_reader_pcm(&mut reader, speaker, text).await?
        }
        Err(err) => return Err(err),
    };
    let last = tokio::time::Instant::now();
    reader.last = last;
    let key = (pack.to_string(), root.to_path_buf());
    READERS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key.clone(), reader);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(SPEECH_IDLE_SECS)).await;
        let mut pool = READERS.lock().unwrap_or_else(|e| e.into_inner());
        if pool.get(&key).is_some_and(|r| r.last == last) {
            pool.remove(&key);
        }
    });
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_speech_sources_are_pinned_and_the_picker_matches_the_model() {
        let fixture = Scratch::create(&std::env::temp_dir()).unwrap();
        let status = status(&fixture.0);
        for pack in ["whisper", "kokoro", "kitten", "piper"] {
            let source = &lock(pack).0["models"][pack];
            assert!(
                source["url"]
                    .as_str()
                    .unwrap()
                    .starts_with("https://github.com/k2-fsa/sherpa-onnx/releases/download/")
            );
            assert_eq!(source["sha256"].as_str().unwrap().len(), 64);
            assert_eq!(source["modelDigest"].as_str().unwrap().len(), 64);
            assert_eq!(status[pack]["installed"], false);
            assert_eq!(status[pack]["ready"], false);
            assert!(
                status[pack]["downloadBytes"].as_u64().unwrap() > source["size"].as_u64().unwrap()
            );
        }
        let voices = status["voices"].as_array().unwrap();
        assert_eq!(voices[0]["id"], "af_heart");
        assert_eq!(voices.len(), SPEC["voices"].as_object().unwrap().len());
        for voice in voices {
            assert!(SPEC["voices"][voice["id"].as_str().unwrap()].is_number());
        }
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn local_only_rejects_uninstalled_models_unknown_actions_and_input_paths() {
        let home = Scratch::create(&std::env::temp_dir()).unwrap();
        let dir = &home.0;
        let mut wav = vec![0; 44];
        wav[..4].copy_from_slice(b"RIFF");
        wav[8..12].copy_from_slice(b"WAVE");
        assert_eq!(transcribe(dir, &wav).await.unwrap_err(), OFFLINE);
        assert_eq!(
            synthesize(dir, "Read this.", "af_heart").await.unwrap_err(),
            OFFLINE
        );
        assert!(
            synthesize(dir, "Read this.", "../../speaker")
                .await
                .is_err()
        );
        assert!(manage(dir, "../whisper", "remove").await.is_err());
        assert!(manage(dir, "whisper", "download").await.is_err());
        assert!(manage(dir, "kokoro", "verify").await.is_err());
        assert!(!dir.join("speech-v1").exists());
    }

    #[tokio::test]
    async fn only_a_verified_owned_pack_can_be_used_and_only_owned_files_removed() {
        let home = Scratch::create(&std::env::temp_dir()).unwrap();
        let dir = &home.0;
        let root = directory(dir, "kokoro").unwrap();
        fs::create_dir_all(&root).unwrap();
        assert!(manage(dir, "kokoro", "remove").await.is_err());
        assert!(root.exists());
        write_new(&root.join("owner"), OWNER).unwrap();
        assert!(!ready(dir, "kokoro"));
        let lease = Lease::get(&root).unwrap();
        assert!(manage(dir, "kokoro", "remove").await.is_err());
        drop(lease);
        fs::write(dir.join("unrelated"), b"keep").unwrap();
        manage(dir, "kokoro", "remove").await.unwrap();
        assert!(!root.exists());
        assert_eq!(fs::read(dir.join("unrelated")).unwrap(), b"keep");
    }

    #[test]
    fn pack_runner_hifi_sentence_split_cubic_resample_and_edge_fade_work() {
        assert_eq!(SPEECH_IDLE_SECS, 600);
        let Some(py) = python() else {
            return;
        };
        let probe = format!(
            concat!(
                "import json, math\n",
                "src = open({runner:?}, encoding='utf-8').read()\n",
                "ns = {{'__name__': 'pack_runner_test'}}\n",
                "exec(compile(src, 'pack_runner.py', 'exec'), ns)\n",
                "threads = ns['cpu_threads']()\n",
                "assert 2 <= threads <= 4, threads\n",
                "short = 'Hello world. This is a clean sentence.'\n",
                "assert ns['split_speech_chunks'](short) == [short]\n",
                "long_text = ' '.join(['Sentence number %d stays intact.' % i for i in range(18)])\n",
                "chunks = ns['split_speech_chunks'](long_text)\n",
                "assert len(chunks) >= 2\n",
                "assert all(len(c) <= 360 and c.endswith('.') for c in chunks), chunks\n",
                "tone_22k = [0.6 * math.sin(2.0 * math.pi * 440.0 * i / 22050.0) for i in range(2205)]\n",
                "res = ns['resample_to_24k'](tone_22k, 22050)\n",
                "assert len(res) == 2400, len(res)\n",
                "polished = ns['polish_pcm_samples']([1.4] * 600, 24000)\n",
                "assert abs(polished[0]) < 100 and abs(polished[-1]) < 100\n",
                "assert max(abs(x) for x in polished) <= int(0.96 * 32767)\n",
                "# Constant studio loudness: quiet 0.25 audio must NOT be pumped up 1.8x\n",
                "quiet = ns['polish_pcm_samples']([0.25] * 600, 24000)\n",
                "mid = quiet[300]\n",
                "assert abs(mid - int(round(0.25 * 32767))) <= 2, mid\n",
                "# Universal punctuation sanitizer prevents OOV drops on em-dash and quotes\n",
                "cleaned = ns['sanitize_speech_text']('\"Hey Rob\\u2014hope you\\u2019re ready!\"')\n",
                "assert cleaned == \"Hey Rob, hope you're ready!\", cleaned\n",
                "print(json.dumps({{'ok': True, 'threads': threads, 'chunks': len(chunks)}}))\n",
            ),
            runner = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join("voice")
                .join("pack_runner.py")
                .to_string_lossy()
        );
        let out = std::process::Command::new(&py)
            .args(["-I", "-B", "-S", "-c", &probe])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "pack_runner.py helper check failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(String::from_utf8_lossy(&out.stdout).contains("\"ok\": true"));

        // Verify kokoro_runner.py pinned SHA-256s, EN+ES voices, sanitizer, and constant loudness
        let fixture = Scratch::create(&std::env::temp_dir()).unwrap();
        let st = status(&fixture.0);
        assert_eq!(st["kokoroHqReady"], false);
        assert_eq!(st["kokoroHq"]["installed"], false);
        assert_eq!(st["kokoroTier"], "none");
        assert_eq!(kokoro_tier(&fixture.0), "none");
        assert!(KOKORO_HQ_WORKER.contains("6e742170d309016e5891a994e1ce1559c702a2ccd0075e67ef7157974f6406cb"));
        assert!(KOKORO_HQ_WORKER.contains("bca610b8308e8d99f32e6fe4197e7ec01679264efed0cac9140fe9c29f1fbf7d"));
        assert!(KOKORO_HQ_WORKER.contains("ef_dora"));
        let hq_probe = format!(
            concat!(
                "import json\n",
                "src = open({runner:?}, encoding='utf-8').read()\n",
                "ns = {{'__name__': 'kokoro_runner_test'}}\n",
                "exec(compile(src, 'kokoro_runner.py', 'exec'), ns)\n",
                "cleaned = ns['sanitize_speech_text']('\"Hey Rob\\u2014hope you\\u2019re ready!\"')\n",
                "assert cleaned == \"Hey Rob, hope you're ready!\", cleaned\n",
                "quiet = ns['polish_pcm_samples']([0.25] * 600, 24000)\n",
                "assert abs(quiet[300] - int(round(0.25 * 32767))) <= 2\n",
                "assert 'ef_dora' in ns['ALLOWED_VOICES'] and ns['ALLOWED_VOICES']['ef_dora'] == 'es'\n",
                "assert ns['_summarize_stderr']('line1\\nERROR: no matching dist\\n') == 'line1 | ERROR: no matching dist'\n",
                "print(json.dumps({{'ok': True}}))\n",
            ),
            runner = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join("voice")
                .join("kokoro_runner.py")
                .to_string_lossy()
        );
        let hq_out = std::process::Command::new(py)
            .args(["-I", "-B", "-S", "-c", &hq_probe])
            .output()
            .unwrap();
        assert!(
            hq_out.status.success(),
            "kokoro_runner.py helper check failed: {}",
            String::from_utf8_lossy(&hq_out.stderr)
        );
    }

    #[test]
    fn strip_windows_verbatim_prefix_handles_extended_unc_and_regular_paths() {
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\D:\app\speech-v1\kokoro-hq")),
            PathBuf::from(r"D:\app\speech-v1\kokoro-hq")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\UNC\fileserver\share\speech")),
            PathBuf::from(r"\\fileserver\share\speech")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"D:\app\speech-v1\kokoro-hq")),
            PathBuf::from(r"D:\app\speech-v1\kokoro-hq")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new("/tmp/speech-v1/kokoro-hq")),
            PathBuf::from("/tmp/speech-v1/kokoro-hq")
        );
    }

    #[test]
    fn orphaned_voice_scratch_sweep_and_shutdown_readers_are_safe() {
        let home = Scratch::create(&std::env::temp_dir()).unwrap();
        let speech = home.0.join("speech-v1");
        fs::create_dir_all(&speech).unwrap();
        let orphan_a = speech.join(".voice-orphan-1");
        let orphan_b = home.0.join(".voice-orphan-2");
        let keep_dir = speech.join("kokoro");
        fs::create_dir_all(&orphan_a).unwrap();
        fs::create_dir_all(&orphan_b).unwrap();
        fs::create_dir_all(&keep_dir).unwrap();
        fs::write(orphan_a.join("tmp.txt"), b"x").unwrap();
        // With 15-minute threshold, brand-new scratch dirs stay untouched.
        assert_eq!(sweep_orphaned_scratch_dirs(&home.0), 0);
        assert!(orphan_a.exists() && orphan_b.exists());
        // With 0-second threshold, orphaned `.voice-*` dirs are swept while `kokoro` stays intact.
        assert_eq!(sweep_orphaned_scratch_dirs_older_than(&home.0, Duration::ZERO), 2);
        assert!(!orphan_a.exists() && !orphan_b.exists());
        assert!(keep_dir.is_dir());
        shutdown_readers();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn linked_pack_root_is_never_a_remove_target() {
        let home = Scratch::create(&std::env::temp_dir()).unwrap();
        let path = home.0.join("speech-v1");
        fs::create_dir(&path).unwrap();
        std::os::unix::fs::symlink(&home.0, path.join("kokoro")).unwrap();
        fs::write(home.0.join("owner"), OWNER).unwrap();
        assert!(manage(&home.0, "kokoro", "remove").await.is_err());
        assert!(home.0.join("owner").is_file());
    }
}
