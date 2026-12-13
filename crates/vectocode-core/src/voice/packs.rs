//! Key-free speech in a per-user directory. The worker receives a lock embedded
//! in this executable. Only an explicit install can download models or libraries.
use crate::adapters::{is_test_adapter_mode, no_window_tokio, resolve_bin_path};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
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
const REQUIRES: &str = "Requires 64-bit CPython 3.10–3.14 on PATH (Windows ARM64 needs 3.11+) and 450 MiB free during setup.";
const OFFLINE: &str = "Install or verify this pack in Settings → Voice. No audio was sent online.";
const FILES: &str = "Cannot access this computer’s local voice pack directory.";
const ENGINE: &str = "The local speech engine failed. Verify the pack and check available memory.";
const UNSUPPORTED: &str = "Use standard 64-bit CPython 3.10–3.14 on Windows, Linux or macOS, on x64 or ARM64. Windows ARM64 needs 3.11+.";
const MAX_PCM: usize = 16 * 1024 * 1024;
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
    if !matches!(pack, "whisper" | "kokoro" | "piper" | "kitten") {
        return Err("Choose Whisper or Kokoro.".into());
    }
    let root = dir.join("speech-v1");
    let path = root.join(pack);
    if root.is_symlink() || path.is_symlink() {
        return Err(FILES.into());
    }
    Ok(path)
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

pub fn status(dir: &Path) -> Value {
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
    json!({
        "whisper":entry("whisper","Whisper (MIT), sherpa-onnx (Apache 2.0) and ONNX Runtime (MIT).","Whisper tiny · multilingual dictation on CPU."),
        "kokoro":entry("kokoro","Kokoro and sherpa-onnx (Apache 2.0), eSpeak NG (GPLv3+) and ONNX Runtime (MIT).","Kokoro 1.0 · English (US) on CPU."),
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
        let _ = fs::remove_dir_all(&self.0);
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
        let mut data = Vec::new();
        let send = async move {
            stdin.write_all(&header).await?;
            stdin.write_all(input).await?;
            stdin.shutdown().await
        };
        let (sent, read) = tokio::join!(send, stdout.read_to_end(&mut data));
        if data.len() > cap {
            return Err("Local speech output exceeded the supported size.".to_string());
        }
        let exit = job.wait().await.map_err(|_| ENGINE)?;
        if !exit.success() {
            let msg = match exit.code() {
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
            if matches!(exit.code(), Some(65 | 67)) {
                let _ = fs::remove_file(root.join("verified"));
            }
            return Err(msg.to_owned());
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
    drop(take_reader(&root));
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
            write_new(&staging.0.join("verified"), lock(pack).1)?;
            fs::rename(&staging.0, &root).map_err(|_| FILES)?;
        }
        "verify" if installed(&root) => {
            let marker = root.join("verified");
            if marker.exists() {
                fs::remove_file(&marker).map_err(|_| FILES)?;
            }
            worker(&root, pack, "verify", "", &[]).await?;
            write_new(&marker, lock(pack).1)?;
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
    let root = directory(dir, pack)?;
    let _lease = Lease::get(&root)?;
    if !matches!(pack, "kokoro" | "kitten" | "piper") || !ready(dir, pack) {
        return Err(OFFLINE.into());
    }
    tokio::time::timeout(
        Duration::from_secs(75),
        read_pcm(&root, pack, voices(pack)[0].0, ""),
    )
    .await
    .map_err(|_| ENGINE)??;
    Ok(())
}

pub async fn synthesize(dir: &Path, text: &str, speaker: &str) -> Result<Vec<u8>, String> {
    let _turn = SERIAL.lock().await;
    let pack = ["kokoro", "piper", "kitten"]
        .into_iter()
        .find(|p| voices(p).iter().any(|(id, _)| *id == speaker))
        .ok_or("Choose an installed voice and enter up to 1,200 characters.")?;
    if text.trim().is_empty() || text.chars().count() > 1200 {
        return Err("Choose an installed voice and enter up to 1,200 characters.".into());
    }
    let root = directory(dir, pack)?;
    let _lease = Lease::get(&root)?;
    if !ready(dir, pack) {
        return Err(OFFLINE.into());
    }
    let pcm = tokio::time::timeout(
        Duration::from_secs(240),
        read_pcm(&root, pack, speaker, text),
    )
    .await
    .map_err(|_| ENGINE)??;
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
        return Err(ENGINE.into());
    }
    Ok(pcm)
}

fn command(
    root: &Path,
    pack: &str,
    action: &str,
    speaker: &str,
) -> Result<(Command, Scratch, Vec<u8>), String> {
    let runtime = python().ok_or(UNSUPPORTED)?;
    let scratch = Scratch::create(root.parent().ok_or(FILES)?)?;
    let mut cmd = Command::new(runtime);
    cmd.args(["-I", "-B", "-S", "-c", WORKER])
        .current_dir(&scratch.0)
        .env_clear()
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for key in [
        "SystemRoot",
        "WINDIR",
        "PROCESSOR_ARCHITECTURE",
        "PROCESSOR_ARCHITEW6432",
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
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
    }
    no_window_tokio(&mut cmd);
    let cfg = json!({"action":action,"pack":pack,"speaker":speaker,"lock":lock(pack).0,
        "root":root.canonicalize().map_err(|_| FILES)?});
    let mut header = cfg.to_string().into_bytes();
    header.push(b'\n');
    Ok((cmd, scratch, header))
}

// Keep one verified local model warm across phrases. The job is taken out
// of the cache while in flight, so failure or cancellation drops the pipes.
struct Reader {
    job: tokio::process::Child,
    _scratch: Scratch,
    root: PathBuf,
    last: tokio::time::Instant,
}
static READER: Mutex<Option<Reader>> = Mutex::new(None);
fn take_reader(root: &Path) -> Option<Reader> {
    let mut slot = READER.lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_some_and(|r| r.root == root) {
        slot.take()
    } else {
        None
    }
}
async fn read_pcm(root: &Path, pack: &str, speaker: &str, text: &str) -> Result<Vec<u8>, String> {
    let mut reader = match take_reader(root) {
        Some(r) => r,
        None => {
            let (mut cmd, scratch, header) = command(root, pack, "reader", "")?;
            let mut job = cmd.spawn().map_err(|_| UNSUPPORTED)?;
            job.stdin
                .as_mut()
                .ok_or(ENGINE)?
                .write_all(&header)
                .await
                .map_err(|_| ENGINE)?;
            Reader {
                job,
                _scratch: scratch,
                root: root.to_owned(),
                last: tokio::time::Instant::now(),
            }
        }
    };
    let mut line = json!({"text":text,"speaker":speaker})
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
    reader.last = tokio::time::Instant::now();
    let last = reader.last;
    *READER.lock().unwrap_or_else(|e| e.into_inner()) = Some(reader);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(300)).await;
        let mut slot = READER.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref().is_some_and(|r| r.last == last) {
            slot.take();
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
