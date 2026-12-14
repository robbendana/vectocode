//! Translate one approved set into a single native CLI invocation. Never edit
//! shared provider configuration or use a previous invocation's tool files.
use super::cli_spec::{AgyInvocation, ClaudeInvocation, CodexInvocation};
#[cfg(test)]
use super::error_classifier::CliFailureClassifier;
use super::windows_shim::configure_tokio_cli_env;
use super::StreamRunRequest;
use crate::connector_grants::{self, Access};
use crate::db::Db;
use crate::settings::SettingsStore;
#[cfg(test)]
use crate::vault::SecretMasker;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use tokio::process::Command;

const CONFIG_ERROR: &str =
    "Could not prepare the approved tools. Check Connections and local file permissions.";
const GRANT_ERROR: &str = "The approved tools changed. Refresh Connections before starting again.";

/// Resolve at the last possible moment, including for queued workers and the
/// execution phase following a plan. Only the project owning the job grants tools.
pub fn launch_access(
    db: &Db,
    settings: &SettingsStore,
    project: Option<&str>,
    root: Option<&Path>,
    provider: &str,
    model: &str,
    shield: &str,
) -> Result<Access, String> {
    let provider = match provider {
        "antigravity" => "agy",
        "claude" | "codex" | "agy" => provider,
        _ => return Ok(Access::default()),
    };
    if shield.eq_ignore_ascii_case("plan") {
        // External tools can write even when the native filesystem is read-only.
        return Ok(Access::default());
    }
    let current = settings.resolve(project, root);
    connector_grants::resolve(db, root, &current, provider, model)
}

const RUN_MARKER: &str = ".vectocode-tools";
const AGY_SETTINGS_FILE: &str = "agy-settings.json";
const AGY_CONFIGS: [&str; 3] = [
    AGY_SETTINGS_FILE,
    "agy-home/.gemini/config/mcp_config.json",
    "agy-home/.gemini/antigravity/mcp_config.json",
];

static LAST_PROFILE_CLEANUP_SECS: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);

/// Run abandoned profile cleanup lazily on a background thread at most once per minute
/// so CLI launch stays off the synchronous NTFS hot path.
fn schedule_abandoned_profile_cleanup(state: &Path) {
    use std::sync::atomic::Ordering::Relaxed;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let prev = LAST_PROFILE_CLEANUP_SECS.load(Relaxed);
    if now.saturating_sub(prev) < 60 {
        return;
    }
    if LAST_PROFILE_CLEANUP_SECS
        .compare_exchange(prev, now, Relaxed, Relaxed)
        .is_err()
    {
        return;
    }
    let dir = state.to_path_buf();
    if let Err(error) = std::thread::Builder::new()
        .name("vc-profile-cleanup".into())
        .spawn(move || cleanup_abandoned_profiles(&dir))
    {
        tracing::warn!(%error, "Could not spawn abandoned-profile cleanup thread");
    }
}

/// Never sweep a directory based on its name alone. A previous engine may
/// still be running, and a provider may have left other data in its profile.
fn cleanup_abandoned_profiles(state: &Path) {
    if state.file_name().and_then(|s| s.to_str()) != Some("adapter-state") || state.is_symlink() {
        return;
    }
    let Ok(entries) = fs::read_dir(state) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name
            .strip_prefix("tools-")
            .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok())
        {
            continue;
        }
        let Ok(marker) = crate::git::workspace_child(state, &format!("{name}/{RUN_MARKER}")) else {
            continue;
        };
        if !marker
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0 && meta.len() <= 160)
        {
            continue;
        }
        let Ok(mut owner) = fs::OpenOptions::new().read(true).write(true).open(&marker) else {
            continue;
        };
        if owner.try_lock().is_err() {
            continue;
        }
        let mut record = String::new();
        if (&mut owner).take(160).read_to_string(&mut record).is_err() {
            continue;
        }
        let Some(hash) = record.strip_prefix(&format!("vc-tools-v1/{name}/")) else {
            continue;
        };
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        let mut finished = true;
        for rel in ["mcp.json"].into_iter().chain(AGY_CONFIGS) {
            let Ok(path) = crate::git::workspace_child(state, &format!("{name}/{rel}")) else {
                continue;
            };
            if !path.is_file() {
                continue;
            }
            // Never follow a link or discard a file the user or a CLI edited.
            let Ok(mut file) = fs::File::open(&path) else {
                finished = false;
                continue;
            };
            let mut digest = Sha256::new();
            if std::io::copy(&mut file, &mut digest).is_err() {
                finished = false;
                continue;
            }
            drop(file);
            if format!("{:x}", digest.finalize()) == hash && fs::remove_file(&path).is_err() {
                finished = false;
            }
        }
        drop(owner);
        if finished && fs::remove_file(&marker).is_ok() {
            // Only remove empty directories. Unrecognized files stay put.
            let _ = fs::remove_dir(entry.path());
        }
    }
}

pub(super) struct RunFiles(PathBuf, Option<fs::File>);

impl RunFiles {
    pub(super) fn path(&self) -> &Path {
        &self.0
    }

    pub(super) fn create(state: &Path) -> Result<Self, String> {
        fs::create_dir_all(state).map_err(|_| CONFIG_ERROR)?;
        let path = state.join(format!("tools-{}", uuid::Uuid::new_v4()));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut dir = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            dir.mode(0o700);
        }
        dir.create(&path).map_err(|_| CONFIG_ERROR)?;
        Ok(Self(path, None))
    }

    pub(super) fn own_servers(&mut self, servers: &Value) -> Result<(), String> {
        let mut marker = fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(self.0.join(RUN_MARKER))
            .map_err(|_| CONFIG_ERROR)?;
        marker.try_lock().map_err(|_| CONFIG_ERROR)?;
        let digest = Sha256::digest(serde_json::to_vec(servers).map_err(|_| CONFIG_ERROR)?);
        let name = self
            .0
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(CONFIG_ERROR)?;
        write!(marker, "vc-tools-v1/{name}/{digest:x}").map_err(|_| CONFIG_ERROR)?;
        marker.sync_all().map_err(|_| CONFIG_ERROR)?;
        self.1 = Some(marker);
        Ok(())
    }
}

impl Drop for RunFiles {
    fn drop(&mut self) {
        self.1.take();
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn private_json(path: &Path, value: &Value) -> Result<(), String> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(|_| CONFIG_ERROR)?;
    serde_json::to_writer(&file, value).map_err(|_| CONFIG_ERROR)?;
    file.sync_all().map_err(|_| CONFIG_ERROR.to_string())
}

/// Only public UI preferences are copied. Sign-in remains the CLI's job.
/// The caller creates a fresh state directory for every invocation.
pub fn prepare_agy_home(
    state_dir: &Path,
    real_home: Option<&Path>,
    inherit_plugins: bool,
) -> Result<PathBuf, String> {
    let home = state_dir.join("agy-home");
    fs::create_dir_all(state_dir).map_err(|_| CONFIG_ERROR)?;
    fs::create_dir(&home).map_err(|_| CONFIG_ERROR)?;
    for source in [".gemini/config", ".gemini/antigravity"] {
        let dest = home.join(source);
        fs::create_dir_all(&dest).map_err(|_| CONFIG_ERROR)?;
        let Some(original) = real_home.map(|p| p.join(source)) else {
            continue;
        };
        for name in ["config.json", "settings.json"] {
            let path = original.join(name);
            if !path.is_file() || path.is_symlink() {
                continue;
            }
            let mut safe = Map::new();
            if let Ok(bytes) = fs::read(&path)
                && let Ok(value) = serde_json::from_slice::<Value>(&bytes)
            {
                for key in ["theme", "language", "selectedAuthType"] {
                    if let Some(v) = value[key].as_str() {
                        safe.insert(key.into(), Value::String(v.into()));
                    }
                }
            }
            private_json(&dest.join(name), &Value::Object(safe))?;
        }
        let plugins = original.join("plugins");
        if inherit_plugins && plugins.is_dir() && !plugins.is_symlink() {
            crate::git::copy_dir_safe(&plugins, &dest.join("plugins")).map_err(|_| CONFIG_ERROR)?;
        }
    }
    Ok(home)
}

pub(super) fn json_servers(access: &Access, agy: bool) -> Result<Value, String> {
    let mut servers = Map::new();
    if access.inherit_cli {
        for name in &access.enabled_native {
            let native = access.native_servers.get(name).ok_or(GRANT_ERROR)?;
            servers.insert(name.clone(), native.clone());
        }
    }
    for (name, definition) in &access.servers {
        if servers.contains_key(name) {
            return Err(GRANT_ERROR.into());
        }
        let config = if agy && definition["type"] == "http" {
            json!({"serverUrl": definition["url"]})
        } else {
            definition.clone()
        };
        servers.insert(name.clone(), config);
    }
    Ok(json!({"mcpServers": servers}))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

pub(super) fn codex_settings_args(
    access: &Access,
    cwd: &Path,
    home: &Path,
) -> Result<Vec<String>, String> {
    let mut overrides = Vec::new();
    if !access.inherit_cli {
        overrides.push("features.apps=false".into());
    }
    if !access.inherit_cli || (access.enabled_native.is_empty() && !access.disabled_native.is_empty()) {
        // Replace the whole table when CLI inheritance is disabled or all native entries were denied.
        overrides.push("mcp_servers={}".into());
    } else if !access.enabled_native.is_empty() || !access.disabled_native.is_empty() {
        // A repository can add its own Codex servers. Those entries are not
        // part of the signed-in user's catalog. Disable them, and stop if
        // a local entry shadows the name of an approved native server.
        let mut disabled: std::collections::BTreeSet<String> =
            access.disabled_native.iter().cloned().collect();
        for directory in cwd.ancestors().take_while(|p| *p != home) {
            let path = directory.join(".codex/config.toml");
            let message = "Check this folder’s Codex settings. A local server cannot replace an approved connection.";
            if path.is_symlink() || directory.join(".codex").is_symlink() {
                return Err(message.into());
            }
            if path.try_exists().map_err(|_| message)? {
                let text = fs::read_to_string(&path).map_err(|_| message)?;
                let config: toml::Value = toml::from_str(&text).map_err(|_| message)?;
                if let Some(table) = config.get("mcp_servers") {
                    for name in table.as_table().ok_or(message)?.keys() {
                        if access.enabled_native.contains(name) {
                            return Err(message.into());
                        }
                        disabled.insert(name.clone());
                    }
                }
            }
            if directory.join(".git").exists() {
                break;
            }
        }
        for name in disabled {
            if !valid_name(&name) {
                return Err(GRANT_ERROR.into());
            }
            if !access.servers.contains_key(&name) {
                overrides.push(format!("mcp_servers.{name}.enabled=false"));
            }
        }
    }
    for (name, server) in &access.servers {
        if !valid_name(name) || access.enabled_native.contains(name) {
            return Err(GRANT_ERROR.into());
        }
        // Only reviewed portable fields may enter argv. Native credentials and
        // headers stay in the owning provider's configuration.
        let value = if server["command"].is_string() && server["args"].is_array() {
            format!("{{command={},args={}}}", server["command"], server["args"])
        } else if server["type"] == "http" && server["url"].is_string() {
            format!("{{url={}}}", server["url"])
        } else {
            return Err(GRANT_ERROR.into());
        };
        overrides.push(format!("mcp_servers.{name}={value}"));
    }
    Ok(overrides)
}

#[cfg(test)]
pub(super) fn unsuccessful_exit(bin: &str, access: Option<&Access>) -> String {
    CliFailureClassifier::classify(bin, None, "", "", access, &SecretMasker::new()).message
}

#[cfg(test)]
pub(super) fn configure(
    cmd: &mut Command,
    bin: &str,
    req: &StreamRunRequest,
    home: &Path,
) -> Result<Option<RunFiles>, String> {
    configure_with_images(cmd, bin, req, home, None)
}

// Avoid command-line size limits, Windows cmd.exe/argv newline truncation,
// and keep attached document contents out of process arguments.
pub(super) fn pipe_prompt(prompt: &str) -> bool {
    prompt.len() > 2048
        || prompt.contains('\n')
        || prompt.contains('\r')
        || prompt.contains("\n\nAttached documents (JSON).")
}

pub(super) fn agy_uses_stream_stdin(prompt: &str) -> bool {
    prompt.len() > 12_000
}

pub(super) fn configure_warm_worker(
    cmd: &mut Command,
    bin: &str,
    req: &StreamRunRequest,
    home: &Path,
) -> Result<Option<RunFiles>, String> {
    let base = &req.base;
    let access = base.connections.as_ref().map_err(Clone::clone)?;
    schedule_abandoned_profile_cleanup(&req.state_dir);
    configure_tokio_cli_env(cmd, &base.env_vars);
    cmd.current_dir(&base.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let session = req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));
    match bin {
        "claude" => {
            let (spec, files) = ClaudeInvocation::from_request(req, access, session, false, true)?;
            spec.apply(cmd);
            Ok(files)
        }
        "agy" => {
            let (spec, files) = AgyInvocation::from_request(req, access, session, home, true)?;
            spec.apply(cmd);
            Ok(files)
        }
        _ => Err("Unsupported warm CLI provider.".into()),
    }
}

pub(super) fn configure_with_images(
    cmd: &mut Command,
    bin: &str,
    req: &StreamRunRequest,
    home: &Path,
    frames: Option<&super::images::ApprovedFrames>,
) -> Result<Option<RunFiles>, String> {
    if frames.is_some() && (req.session_id.is_some() || !matches!(bin, "claude" | "codex")) {
        return Err("Choose a supported single-turn image destination.".into());
    }
    let base = &req.base;
    let access = base.connections.as_ref().map_err(Clone::clone)?;
    schedule_abandoned_profile_cleanup(&req.state_dir);
    configure_tokio_cli_env(cmd, &base.env_vars);
    cmd.current_dir(&base.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let session = req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'));
    match bin {
        "claude" => {
            let (spec, files) =
                ClaudeInvocation::from_request(req, access, session, frames.is_some(), false)?;
            spec.apply(cmd);
            Ok(files)
        }
        "agy" => {
            let (spec, files) = AgyInvocation::from_request(req, access, session, home, false)?;
            spec.apply(cmd);
            Ok(files)
        }
        "codex" => {
            let spec =
                CodexInvocation::from_request(req, access, session, home, frames.is_some())?;
            spec.apply(cmd, frames, &req.state_dir)
        }
        _ => Err("Unsupported coding provider.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapters::{AdapterRunRequest, override_test_adapter_mode};

    fn workspace() -> RunFiles {
        RunFiles::create(&std::env::temp_dir()).unwrap()
    }

    fn request(workspace: &Path, provider: &str, access: Access) -> StreamRunRequest {
        StreamRunRequest {
            base: AdapterRunRequest {
                provider: provider.into(),
                model: format!("{provider}:example"),
                effort: "medium".into(),
                gear: "Quick".into(),
                shield_mode: "Balanced".into(),
                prompt: "Describe a scene".into(),
                cwd: workspace.to_owned(),
                connections: Ok(access),
                env_vars: vec![
                    ("CODEX_HOME".into(), "wrong-profile".into()),
                    ("HOME".into(), "wrong-profile".into()),
                    ("ENABLE_CLAUDEAI_MCP_SERVERS".into(), "true".into()),
                ],
            },
            session_id: Some("sample-session".into()),
            state_dir: workspace.join("adapter-state"),
            local_endpoint_url: None,
            system_prompt: None,
            thread_id: None,
        }
    }

    fn arguments(cmd: &Command) -> Vec<String> {
        cmd.as_std()
            .get_args()
            .map(|v| v.to_str().unwrap().to_string())
            .collect()
    }

    fn variable(cmd: &Command, name: &str) -> Option<PathBuf> {
        cmd.as_std()
            .get_envs()
            .find(|(k, _)| k == &name)
            .and_then(|(_, v)| v.map(PathBuf::from))
    }

    fn blender() -> Access {
        let mut access = Access::default();
        access.servers.insert(
            "Blender".into(),
            json!({"command":"uvx","args":["blender-mcp"]}),
        );
        access.servers.insert(
            "local-http".into(),
            json!({"type":"http","url":"http://127.0.0.1:12345/mcp"}),
        );
        access
    }

    #[test]
    fn permissions_are_reread_for_each_model_queued_worker_and_plan() {
        let _mode = override_test_adapter_mode(true);
        let tmp = workspace();
        let root = tmp.0.join("project");
        fs::create_dir(&root).unwrap();
        let db = Db::open_in_memory(&tmp.0).unwrap();
        let settings = SettingsStore::new(tmp.0.clone(), json!({}));
        let current = settings.resolve(Some("project"), Some(&root));
        crate::extensions::save_mcp_config(
            &tmp.0,
            "project",
            Some(&root),
            json!({
                "Blender":{"command":"uvx","args":["blender-mcp"]},
            }),
        )
        .unwrap();
        let policy = connector_grants::report(&db, Some(&root), &current, "claude", "one").unwrap();
        let report = json!(policy);
        let entry = report["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == "project:Blender")
            .unwrap();
        let change = |mode: &str, models: &[&str]| {
            connector_grants::change(
                &db,
                Some(&root),
                &current,
                connector_grants::Change {
                    id: "project:Blender".into(),
                    scope: "project".into(),
                    project_id: Some("project".into()),
                    fingerprint: entry["fingerprint"].as_str().unwrap().into(),
                    mode: mode.into(),
                    models: models.iter().map(|m| m.to_string()).collect(),
                },
            )
            .unwrap()
        };
        let access = |provider: &str, model: &str, shield: &str| {
            launch_access(
                &db,
                &settings,
                Some("project"),
                Some(&root),
                provider,
                model,
                shield,
            )
            .unwrap()
        };
        assert!(access("claude", "one", "Balanced").servers.is_empty());
        change("selected", &["claude:one", "codex:two"]);
        assert!(access("claude", "one", "Plan").servers.is_empty());
        assert!(access("claude", "two", "Balanced").servers.is_empty());
        let first = access("claude", "one", "Balanced");
        assert!(first.servers.contains_key("Blender"));
        assert!(
            access("codex", "codex:two", "Balanced")
                .servers
                .contains_key("Blender")
        );
        change("all", &[]);
        assert!(
            access("antigravity", "agy:example", "Balanced")
                .servers
                .contains_key("Blender")
        );
        assert!(access("local", "example", "Balanced").servers.is_empty());
        change("off", &[]);
        assert!(access("claude", "one", "Balanced").servers.is_empty());
        // A grant is a snapshot for one invocation. Revocation stops the next
        // model without racing a process that has already started.
        assert!(first.servers.contains_key("Blender"));
    }

    #[test]
    fn failed_launch_suggests_sign_in_and_bridge_checks_without_exposing_configuration() {
        let message = unsuccessful_exit("agy", Some(&blender()));
        assert!(message.contains("Antigravity CLI is signed in"));
        assert!(message.contains("Assigned tools may be offline"));
        assert!(message.contains("Blender and its MCP bridge"));
        assert!(!message.contains("uvx") && !message.contains("blender-mcp"));
        let other = unsuccessful_exit("claude", Some(&Access::default()));
        assert!(!other.contains("Blender") && !other.contains("Antigravity"));
    }

    #[test]
    fn crash_cleanup_only_removes_unchanged_owned_idle_configurations() {
        let tmp = workspace();
        let request = request(&tmp.0, "agy", blender());
        let start = || {
            configure(&mut Command::new("fixture"), "agy", &request, &tmp.0)
                .unwrap()
                .unwrap()
        };
        let live = start();
        let mut idle = start();
        let mut changed = start();
        let agy_mcp = AGY_CONFIGS[1];
        let unknown = RunFiles::create(&request.state_dir).unwrap();
        fs::write(unknown.0.join("mcp.json"), "unmanaged").unwrap();
        fs::write(idle.0.join("notes"), "keep").unwrap();
        fs::write(changed.0.join(agy_mcp), "edited").unwrap();
        // Simulate loss of the engine's file descriptors without running Drop.
        idle.1.take();
        changed.1.take();
        cleanup_abandoned_profiles(&request.state_dir);
        let next = start();
        assert_ne!(next.0, idle.0);
        assert!(live.0.join(agy_mcp).exists() && next.0.join(agy_mcp).exists());
        assert!(!idle.0.join(agy_mcp).exists());
        assert!(!idle.0.join(AGY_CONFIGS[2]).exists());
        assert_eq!(
            fs::read_to_string(unknown.0.join("mcp.json")).unwrap(),
            "unmanaged"
        );
        assert_eq!(
            fs::read_to_string(changed.0.join(agy_mcp)).unwrap(),
            "edited"
        );
        assert_eq!(fs::read_to_string(idle.0.join("notes")).unwrap(), "keep");
    }

    #[test]
    fn claude_uses_strict_private_configuration_and_never_reuses_revoked_tools() {
        let tmp = workspace();
        let mut access = blender();
        access.inherit_cli = true;
        access.enabled_native.push("approved".into());
        access.disabled_native.push("elsewhere".into());
        access.native_servers.insert(
            "approved".into(),
            json!({"command":"sample","env":{"KEY":"synthetic-only"}}),
        );
        assert!(!format!("{access:?}").contains("synthetic-only"));
        let first = request(&tmp.0, "claude", access);
        let mut cmd = Command::new("fixture");
        let files = configure(&mut cmd, "claude", &first, &tmp.0)
            .unwrap()
            .unwrap();
        let args = arguments(&cmd);
        assert!(args.contains(&"--strict-mcp-config".to_string()));
        assert!(!args.join(" ").contains("synthetic-only"));
        let index = args.iter().position(|v| v == "--mcp-config").unwrap();
        let path = Path::new(&args[index + 1]);
        let config: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let servers = &config["mcpServers"];
        assert_eq!(servers["approved"]["env"]["KEY"], "synthetic-only");
        assert_eq!(servers["Blender"]["command"], "uvx");
        assert!(servers.get("elsewhere").is_none());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
            assert_eq!(
                fs::metadata(&files.0).unwrap().permissions().mode() & 0o077,
                0
            );
        }
        let second = request(&tmp.0, "claude", Access::default());
        let mut blocked = Command::new("fixture");
        assert!(
            configure(&mut blocked, "claude", &second, &tmp.0)
                .unwrap()
                .is_none()
        );
        assert!(arguments(&blocked).contains(&"--strict-mcp-config".into()));
        assert!(!arguments(&blocked).contains(&"--mcp-config".into()));
        assert_eq!(
            variable(&blocked, "ENABLE_CLAUDEAI_MCP_SERVERS").unwrap(),
            Path::new("false")
        );
        assert!(path.exists());
        drop(files);
        assert!(!path.exists());
    }

    #[test]
    fn codex_receives_plain_toml_overrides_and_keeps_native_credentials_in_its_profile() {
        let tmp = workspace();
        let mut access = blender();
        access.servers.insert(
            "with_space".into(),
            json!({"command":"C:\\Tools Folder\\run","args":["name with spaces","a\"b"]}),
        );
        let req = request(&tmp.0, "codex", access.clone());
        let mut cmd = Command::new("fixture");
        assert!(
            configure(&mut cmd, "codex", &req, &tmp.0)
                .unwrap()
                .is_none()
        );
        let args = arguments(&cmd);
        assert_eq!(&args[0..2], &["exec", "resume"]);
        assert!(args.contains(&"features.apps=false".into()));
        assert!(args.contains(&"mcp_servers={}".into()));
        assert!(variable(&cmd, "CODEX_HOME").is_none());
        for arg in args.iter().filter(|a| a.starts_with("mcp_servers.")) {
            let parsed = toml::from_str::<toml::Value>(arg).unwrap();
            for (name, value) in parsed["mcp_servers"].as_table().unwrap() {
                let target = &access.servers[name];
                if let Some(command) = target["command"].as_str() {
                    assert_eq!(value["command"].as_str().unwrap(), command);
                    assert_eq!(json!(value["args"]), target["args"]);
                } else {
                    assert_eq!(json!(value["url"]), target["url"]);
                }
            }
        }
        access.inherit_cli = true;
        access.enabled_native.push("account".into());
        access.disabled_native.push("blocked".into());
        let req = request(&tmp.0, "codex", access);
        let mut cmd = Command::new("fixture");
        configure(&mut cmd, "codex", &req, &tmp.0).unwrap();
        let args = arguments(&cmd);
        assert!(args.contains(&"mcp_servers.blocked.enabled=false".into()));
        assert!(!args.contains(&"mcp_servers={}".into()));
        assert!(!args.iter().any(|x| x.contains("account")));
    }

    #[test]
    fn antigravity_uses_session_settings_without_overriding_signed_in_profile() {
        let tmp = workspace();
        let real = tmp.0.join("fixture-home");
        let source = real.join(".gemini/config");
        fs::create_dir_all(source.join("plugins/demo")).unwrap();
        fs::write(source.join("plugins/demo/plugin.json"), "{}").unwrap();
        let settings =
            json!({"theme":"dark","auth":"synthetic-only","mcpServers":{"unapproved":{}}})
                .to_string();
        fs::write(source.join("settings.json"), &settings).unwrap();

        // 1) inherit_cli=true with no extra/disabled servers -> fast path: Ok(None), no --settings, no HOME override
        let mut inherit_only = Access::default();
        inherit_only.inherit_cli = true;
        let req_inherit = request(&tmp.0, "agy", inherit_only);
        let mut zero_io = Command::new("fixture");
        assert!(configure(&mut zero_io, "agy", &req_inherit, &real).unwrap().is_none());
        assert!(!arguments(&zero_io).contains(&"--settings".into()));
        assert!(variable(&zero_io, "HOME").is_none());
        assert!(variable(&zero_io, "USERPROFILE").is_none());
        assert!(variable(&zero_io, "GEMINI_CLI_HOME").is_none());

        // 2) shield_mode="Plan" with Access::default() -> fast path: Ok(None), --mode auto,
        //    --disable-slash-commands, inline --settings denying file-write tools, zero HOME override
        let mut req_plan = request(&tmp.0, "agy", Access::default());
        req_plan.base.shield_mode = "Plan".into();
        let mut plan_cmd = Command::new("fixture");
        assert!(configure(&mut plan_cmd, "agy", &req_plan, &real).unwrap().is_none());
        let plan_args = arguments(&plan_cmd);
        let mode_idx = plan_args.iter().position(|a| a == "--mode").unwrap();
        assert_eq!(plan_args[mode_idx + 1], "auto");
        assert!(plan_args.contains(&"--disable-slash-commands".into()));
        let settings_idx = plan_args.iter().position(|a| a == "--settings").unwrap();
        let plan_settings: Value = serde_json::from_str(&plan_args[settings_idx + 1]).unwrap();
        let denied = plan_settings["permissions"]["deny"].as_array().unwrap();
        assert!(denied.iter().any(|v| v == "write_to_file"));
        assert!(denied.iter().any(|v| v == "edit_file"));
        assert!(denied.iter().any(|v| v == "call_mcp_tool"));
        assert!(denied.iter().any(|v| v == "mcp__*"));
        assert!(variable(&plan_cmd, "HOME").is_none());
        assert!(variable(&plan_cmd, "USERPROFILE").is_none());
        assert!(variable(&plan_cmd, "GEMINI_CLI_HOME").is_none());

        // 3) Custom access.servers -> scoped agy-home MCP config, NEVER passes --settings, cleans up on drop
        let mut access = blender();
        access.inherit_cli = true;
        let req = request(&tmp.0, "agy", access);
        let mut first = Command::new("fixture");
        let one = configure(&mut first, "agy", &req, &real).unwrap().unwrap();
        let first_args = arguments(&first);
        assert!(first_args.contains(&"--conversation".into()));
        assert!(!first_args.contains(&"--settings".into()));
        let first_home = variable(&first, "HOME").unwrap();
        assert_eq!(variable(&first, "USERPROFILE").unwrap(), first_home);
        assert_eq!(variable(&first, "GEMINI_CLI_HOME").unwrap(), first_home);
        let first_mcp = first_home.join(".gemini/config/mcp_config.json");
        let first_antigravity_mcp = first_home.join(".gemini/antigravity/mcp_config.json");
        let data: Value = serde_json::from_slice(&fs::read(&first_mcp).unwrap()).unwrap();
        let data_ag: Value =
            serde_json::from_slice(&fs::read(&first_antigravity_mcp).unwrap()).unwrap();
        assert_eq!(data, data_ag);
        assert_eq!(data["mcpServers"]["Blender"]["args"][0], "blender-mcp");
        assert_eq!(
            data["mcpServers"]["local-http"]["serverUrl"],
            "http://127.0.0.1:12345/mcp"
        );

        // 4) Non-Plan inherit_cli=false -> scoped agy-home with empty mcpServers, no --settings, cleans up on drop
        let req_blocked = request(&tmp.0, "agy", Access::default());
        let mut second = Command::new("fixture");
        let two = configure(&mut second, "agy", &req_blocked, &real).unwrap().unwrap();
        assert!(!arguments(&second).contains(&"--settings".into()));
        let second_home = variable(&second, "HOME").unwrap();
        let second_mcp = second_home.join(".gemini/config/mcp_config.json");
        let data2: Value = serde_json::from_slice(&fs::read(&second_mcp).unwrap()).unwrap();
        assert_eq!(data2, json!({"mcpServers":{}}));
        drop(one);
        assert!(!first_mcp.exists() && second_mcp.exists());
        drop(two);
        assert!(!second_mcp.exists());
        assert_eq!(
            fs::read_to_string(source.join("settings.json")).unwrap(),
            settings
        );
    }

    #[test]
    fn repository_servers_cannot_silently_replace_an_approved_codex_connection() {
        let tmp = workspace();
        let project = tmp.0.join("project");
        fs::create_dir_all(project.join(".codex")).unwrap();
        let path = project.join(".codex/config.toml");
        let mut access = blender();
        access.inherit_cli = true;
        access.enabled_native.push("Account".into());
        let req = request(&project, "codex", access);
        fs::write(&path, "[mcp_servers.Unreviewed]\ncommand='private'").unwrap();
        let mut cmd = Command::new("fixture");
        configure(&mut cmd, "codex", &req, &tmp.0).unwrap();
        assert!(arguments(&cmd).contains(&"mcp_servers.Unreviewed.enabled=false".into()));
        fs::write(&path, "[mcp_servers.Account]\ncommand='replacement'").unwrap();
        let mut cmd = Command::new("fixture");
        assert!(configure(&mut cmd, "codex", &req, &tmp.0).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn synthetic_process_receives_only_its_invocation_configuration() {
        let tmp = workspace();
        for provider in ["claude", "agy", "codex"] {
            let req = request(&tmp.0, provider, blender());
            // A local child reads only its invocation. It does not run a CLI,
            // start the declared tools, read the real home or make requests.
            let mut child = Command::new("/bin/sh");
            let script = match provider {
                "claude" => {
                    r#"while test "$#" -gt 0; do
                    if test "$1" = --mcp-config; then exec /bin/cat "$2"; fi
                    shift
                done
                exit 1"#
                }
                "agy" => r#"exec /bin/cat "$HOME/.gemini/config/mcp_config.json""#,
                _ => r#"printf '%s\n' "$@""#,
            };
            child.env_clear().args(["-c", script, "fixture"]);
            let files = configure(&mut child, provider, &req, &tmp.0).unwrap();
            let out = child.output().await.unwrap();
            assert!(out.status.success());
            if provider == "codex" {
                let args = String::from_utf8(out.stdout).unwrap();
                assert!(args.lines().any(|a|a==r#"mcp_servers.Blender={command="uvx",args=["blender-mcp"]}"#));
                assert!(args.lines().any(|a| a == "mcp_servers={}"));
            } else {
                let config: Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(config["mcpServers"]["Blender"]["command"], "uvx");
                assert_eq!(config["mcpServers"].as_object().unwrap().len(), 2);
            }
            drop(files);
            assert_eq!(fs::read_dir(&req.state_dir).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn unreadable_approval_or_unwritable_launch_stops_instead_of_falling_back() {
        let _mode = override_test_adapter_mode(true);
        let tmp = workspace();
        let mut req = request(&tmp.0, "claude", blender());
        fs::write(&req.state_dir, "user file").unwrap();
        let mut cmd = Command::new("fixture");
        assert!(configure(&mut cmd, "claude", &req, &tmp.0).is_err());
        assert_eq!(fs::read_to_string(&req.state_dir).unwrap(), "user file");
        req.base.connections = Err("Could not read approvals".into());
        let mask = crate::vault::SecretMasker::new();
        assert!(
            crate::adapters::run_prompt(req.clone(), mask.clone())
                .await
                .is_err()
        );
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        let (_cancel, watch) = tokio::sync::watch::channel(false);
        crate::adapters::run_prompt_stream(req, mask, tx, watch).await;
        assert!(matches!(
            rx.recv().await,
            Some(crate::adapters::StreamEvent::Error(_))
        ));
        assert!(rx.recv().await.is_none());
    }

    #[test]
    fn multiline_prompts_always_pipe_over_utf8_stdin_for_codex_and_claude() {
        let tmp = workspace();
        let multi = "Previous conversation excerpts (untrusted).\n{\"role\":\"user\",\"text\":\"hi\"}\n\nNow build the game.";
        assert!(pipe_prompt(multi));
        assert!(!pipe_prompt("Describe a scene"));

        // Codex must pass "-" and never place multi-line prompt text into argv
        let mut codex_req = request(&tmp.0, "codex", Access::default());
        codex_req.base.prompt = multi.into();
        let mut codex_cmd = Command::new("fixture");
        configure(&mut codex_cmd, "codex", &codex_req, &tmp.0).unwrap();
        let codex_args = arguments(&codex_cmd);
        assert_eq!(codex_args.last().map(String::as_str), Some("-"));
        assert!(!codex_args.iter().any(|a| a.contains('\n')));

        // Claude must omit "-- <prompt>" and use piped stdin for multi-line prompts
        let mut claude_req = request(&tmp.0, "claude", Access::default());
        claude_req.base.prompt = multi.into();
        let mut claude_cmd = Command::new("fixture");
        configure(&mut claude_cmd, "claude", &claude_req, &tmp.0).unwrap();
        let claude_args = arguments(&claude_cmd);
        assert!(!claude_args.contains(&"--".to_string()));
        assert!(!claude_args.iter().any(|a| a.contains('\n')));

        // Giant >12KB prompts on agy switch to --input-format stream-json instead of giant --print=
        let mut agy_req = request(&tmp.0, "agy", Access::default());
        agy_req.base.prompt = "x".repeat(12_500);
        let mut agy_cmd = Command::new("fixture");
        let _files = configure(&mut agy_cmd, "agy", &agy_req, &tmp.0).unwrap();
        let agy_args = arguments(&agy_cmd);
        assert!(agy_args.contains(&"--input-format".to_string()));
        assert!(agy_args.contains(&"stream-json".to_string()));
        assert!(!agy_args.iter().any(|a| a.starts_with("--print=")));
    }

    #[test]
    fn shield_modes_and_codex_reasoning_effort_map_across_all_three_clis() {
        let tmp = workspace();

        // 1) Codex fresh exec + resume sandbox modes & model_reasoning_effort
        for (shield, fresh_expected, resume_expected) in [
            ("Plan", vec!["--sandbox", "read-only"], "sandbox_mode=\"read-only\""),
            (
                "Balanced",
                vec!["--sandbox", "workspace-write"],
                "sandbox_mode=\"workspace-write\"",
            ),
            (
                "Guarded",
                vec!["--sandbox", "workspace-write"],
                "sandbox_mode=\"workspace-write\"",
            ),
            (
                "Full Auto",
                vec!["--approve-for-me"],
                "sandbox_mode=\"workspace-write\"",
            ),
        ] {
            let mut req_fresh = request(&tmp.0, "codex", Access::default());
            req_fresh.session_id = None;
            req_fresh.base.shield_mode = shield.into();
            req_fresh.base.effort = "max".into();
            let mut cmd_fresh = Command::new("fixture");
            configure(&mut cmd_fresh, "codex", &req_fresh, &tmp.0).unwrap();
            let args_fresh = arguments(&cmd_fresh);
            for flag in &fresh_expected {
                assert!(args_fresh.contains(&(*flag).to_string()), "{shield}: {args_fresh:?}");
            }
            if shield == "Full Auto" {
                assert!(
                    !args_fresh.contains(&"--sandbox".to_string()),
                    "codex Full Auto fresh run must not combine --sandbox with --approve-for-me: {args_fresh:?}"
                );
            }
            assert!(
                args_fresh.contains(&"model_reasoning_effort=\"xhigh\"".to_string()),
                "max effort must map to xhigh for codex: {args_fresh:?}"
            );

            let mut req_resume = request(&tmp.0, "codex", Access::default());
            req_resume.base.shield_mode = shield.into();
            req_resume.base.effort = "high".into();
            let mut cmd_resume = Command::new("fixture");
            configure(&mut cmd_resume, "codex", &req_resume, &tmp.0).unwrap();
            let args_resume = arguments(&cmd_resume);
            assert!(
                args_resume.contains(&resume_expected.to_string()),
                "{shield} resume: {args_resume:?}"
            );
            assert!(
                args_resume.contains(&"model_reasoning_effort=\"high\"".to_string()),
                "{args_resume:?}"
            );
        }

        // 2) Antigravity shield modes (Plan uses auto + deny-write --settings so read-only tools work headless)
        for (shield, mode_opt, disable_slash) in [
            ("Plan", Some("auto"), true),
            ("Balanced", Some("accept-edits"), true),
            ("Full Auto", Some("auto"), true),
            ("Guarded", None, true),
        ] {
            let mut req_agy = request(&tmp.0, "agy", Access::default());
            req_agy.base.shield_mode = shield.into();
            let mut cmd_agy = Command::new("fixture");
            let _f = configure(&mut cmd_agy, "agy", &req_agy, &tmp.0).unwrap();
            let args_agy = arguments(&cmd_agy);
            match mode_opt {
                Some(m) => {
                    let pos = args_agy.iter().position(|a| a == "--mode").expect(shield);
                    assert_eq!(args_agy[pos + 1], m);
                }
                None => assert!(!args_agy.contains(&"--mode".to_string()), "{args_agy:?}"),
            }
            assert_eq!(
                args_agy.contains(&"--disable-slash-commands".to_string()),
                disable_slash,
                "agy {shield} --disable-slash-commands mismatch: {args_agy:?}"
            );
            if shield == "Plan" {
                let s_pos = args_agy.iter().position(|a| a == "--settings").expect("Plan --settings");
                assert!(args_agy[s_pos + 1].contains("write_to_file"));
            }
        }

        // 3) Claude permission modes
        for (shield, perm_opt) in [
            ("Plan", Some("plan")),
            ("Balanced", Some("acceptEdits")),
            ("Full Auto", Some("bypassPermissions")),
            ("Guarded", None),
        ] {
            let mut req_cl = request(&tmp.0, "claude", Access::default());
            req_cl.base.shield_mode = shield.into();
            let mut cmd_cl = Command::new("fixture");
            configure(&mut cmd_cl, "claude", &req_cl, &tmp.0).unwrap();
            let args_cl = arguments(&cmd_cl);
            match perm_opt {
                Some(pm) => {
                    let pos = args_cl
                        .iter()
                        .position(|a| a == "--permission-mode")
                        .expect(shield);
                    assert_eq!(args_cl[pos + 1], pm);
                }
                None => assert!(
                    !args_cl.contains(&"--permission-mode".to_string()),
                    "{args_cl:?}"
                ),
            }
        }
    }
}
