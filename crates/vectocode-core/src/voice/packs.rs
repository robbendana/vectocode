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
    if !matches!(pack, "whisper" | "kokoro") {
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
        } else {
            "model.int8.onnx"
        };
        installed(&root)
            && matches_file(&root.join("verified"), &VERIFIED)
            && root.join("model").join(model).is_file()
            && root.join("core.whl").is_file()
            && root.join("binding.whl").is_file()
            && python().is_some()
    })
}

pub fn status(dir: &Path) -> Value {
    let runtime = SPEC["platforms"]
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
        .unwrap();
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
            "downloadBytes":SPEC["models"][pack]["size"].as_u64().unwrap()+runtime,
            "license":license, "requires":REQUIRES})
    };
    let voices = PACK_VOICES
        .iter()
        .map(|(id, name)| json!({"id":id,"label":name,"language":"English (US)"}))
        .collect::<Vec<_>>();
    json!({
        "whisper":entry("whisper","Whisper (MIT), sherpa-onnx (Apache 2.0) and ONNX Runtime (MIT).","Whisper tiny · multilingual dictation on CPU."),
        "kokoro":entry("kokoro","Kokoro and sherpa-onnx (Apache 2.0), eSpeak NG (GPLv3+) and ONNX Runtime (MIT).","Kokoro 1.0 · English (US) on CPU."),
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
    no_window_tokio(&mut cmd);
    let cfg = json!({"action":action,"pack":pack,"speaker":speaker,"lock":&*SPEC,
        "root":root.canonicalize().map_err(|_| FILES)?});
    let mut header = cfg.to_string().into_bytes();
    header.push(b'\n');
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
            write_new(&staging.0.join("verified"), &VERIFIED)?;
            fs::rename(&staging.0, &root).map_err(|_| FILES)?;
        }
        "verify" if installed(&root) => {
            let marker = root.join("verified");
            if marker.exists() {
                fs::remove_file(&marker).map_err(|_| FILES)?;
            }
            worker(&root, pack, "verify", "", &[]).await?;
            write_new(&marker, &VERIFIED)?;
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

pub async fn synthesize(dir: &Path, text: &str, speaker: &str) -> Result<Vec<u8>, String> {
    if text.trim().is_empty() || text.chars().count() > 1200 || !SPEC["voices"][speaker].is_number()
    {
        return Err("Choose an installed Kokoro voice and enter up to 1,200 characters.".into());
    }
    let root = directory(dir, "kokoro")?;
    let _lease = Lease::get(&root)?;
    if !ready(dir, "kokoro") {
        return Err(OFFLINE.into());
    }
    let pcm = worker(&root, "kokoro", "synthesize", speaker, text.as_bytes()).await?;
    if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
        return Err(ENGINE.into());
    }
    Ok(pcm)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_speech_sources_are_pinned_and_the_picker_matches_the_model() {
        let fixture = Scratch::create(&std::env::temp_dir()).unwrap();
        let status = status(&fixture.0);
        for pack in ["whisper", "kokoro"] {
            let source = &SPEC["models"][pack];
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
