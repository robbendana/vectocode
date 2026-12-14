//! Device-local approvals for MCP definitions. No run is granted a server simply
//! because a repository declares it.
use crate::adapters::{is_test_adapter_mode, strip_provider_prefix};
use crate::db::Db;
use crate::extensions::{global_mcp_path, project_mcp_path};
use crate::settings::ResolvedSettings;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Default)]
pub struct Access {
    pub servers: Map<String, Value>,
    pub(crate) native_servers: Map<String, Value>,
    pub inherit_cli: bool,
    pub enabled_native: Vec<String>,
    pub disabled_native: Vec<String>,
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Access")
            .field("servers", &self.servers.len())
            .field("enabled_native", &self.enabled_native.len())
            .field("disabled_native", &self.disabled_native.len())
            .finish_non_exhaustive()
    }
}

const PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];
const UNREADABLE: &str = "Could not read local connector approvals. No new access was granted.";

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub mode: String,
    #[serde(default)]
    pub models: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Change {
    pub id: String,
    pub fingerprint: String,
    pub scope: String,
    pub mode: String,
    #[serde(default)]
    pub models: Vec<String>,
    pub project_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    id: String,
    name: String,
    kind: String,
    source: String,
    owner: Option<String>,
    fingerprint: String,
    global_rule: Option<Rule>,
    project_rule: Option<Rule>,
    effective_scope: String,
    compatible_providers: Vec<String>,
    state: String,
    detail: String,
    transport: String,
    source_enabled: bool,
    inherited_from: Option<String>,
    auth_status: String,
}

fn cli_auth_status(home: &Path, provider: &str) -> &'static str {
    if is_test_adapter_mode() {
        return "signed_in";
    }
    let has_auth = match provider {
        "claude" => {
            home.join(".claude").join(".credentials.json").is_file()
                || home.join(".claude.json").is_file()
        }
        "codex" => codex_home(home).join("auth.json").is_file(),
        "agy" => {
            home.join(".gemini").join("antigravity").is_dir()
                || home.join(".gemini").join("config").is_dir()
        }
        _ => false,
    };
    if has_auth {
        "signed_in"
    } else {
        "not_signed_in"
    }
}

#[derive(Serialize)]
pub struct Report {
    provider: String,
    model: String,
    entries: Vec<Entry>,
    warnings: Vec<String>,
}

impl Report {
    pub fn restrict_to_plan(&mut self) {
        for entry in &mut self.entries {
            if matches!(entry.state.as_str(), "allowed" | "configured") {
                entry.state = "blocked".into();
                entry.detail = "Plan mode runs without external servers.".into();
            }
        }
    }
}

// Never serialize launch data in the picker. Keep the source definition in
// memory only long enough to identify the exact file entry and its transport.
struct Definition {
    id: String,
    name: String,
    owner: Option<String>,
    kind: String,
    source: String,
    fingerprint: String,
    portable: Option<Value>,
    native_config: Option<Value>,
    enabled: bool,
    native: bool,
}

#[derive(Default)]
struct Catalog {
    defs: BTreeMap<String, Definition>,
    warnings: Vec<String>,
}

fn supported_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn contains_private_argument(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    value.len() > 2048
        || value.chars().any(char::is_control)
        || [
            "password",
            "secret",
            "api_key",
            "api-key",
            "apikey",
            "token",
            "authorization",
            "bearer ",
            "sk-",
            "xoxb-",
            "ghp_",
            "://",
            "\u{24}{",
            "--header",
        ]
        .iter()
        .any(|marker| lower.contains(marker))
}

// A portable definition carries only a plain executable and arguments, or a
// credential-free HTTP transport. No env, headers, cookies, shell expansion,
// working-directory overrides or references to another provider's login.
fn portable(v: &Value) -> Option<Value> {
    let object = v.as_object()?;
    if object.keys().any(|k| {
        !matches!(
            k.as_str(),
            "type"
                | "transport"
                | "command"
                | "args"
                | "url"
                | "serverUrl"
                | "description"
                | "enabled"
                | "disabled"
        )
    }) {
        return None;
    }
    if let Some(command) = v["command"].as_str() {
        if command.trim().is_empty()
            || contains_private_argument(command)
            || object.contains_key("url")
            || object.contains_key("serverUrl")
        {
            return None;
        }
        if ["type", "transport"]
            .iter()
            .any(|k| v[*k].as_str().is_some_and(|s| s != "stdio"))
        {
            return None;
        }
        let args = match object.get("args") {
            None => vec![],
            Some(raw) => raw.as_array()?.clone(),
        };
        if args.len() > 96
            || args
                .iter()
                .any(|a| a.as_str().is_none_or(contains_private_argument))
        {
            return None;
        }
        return Some(json!({"command":command,"args":args}));
    }
    if object.contains_key("command")
        || object.contains_key("args")
        || (object.contains_key("url") && object.contains_key("serverUrl"))
    {
        return None;
    }
    let raw = v["url"].as_str().or_else(|| v["serverUrl"].as_str())?;
    let url = url::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || contains_private_argument(url.path())
        || ["type", "transport"].iter().any(|k| {
            v[*k]
                .as_str()
                .is_some_and(|s| !matches!(s, "http" | "streamable-http"))
        })
    {
        return None;
    }
    Some(json!({"type":"http","url":url.as_str()}))
}

// A user can review a new custom command in VectoCode. An inherited entry is
// deliberately opaque, so keep arbitrary argument lists and URL paths within
// the original client. Only simple package launches cross that boundary.
fn portable_inherited(definition: &Value) -> Option<Value> {
    let public = portable(definition)?;
    if let Some(value) = public["url"].as_str() {
        let path = url::Url::parse(value).ok()?;
        return matches!(path.path(), "/" | "/mcp" | "/mcp/").then_some(public);
    }
    let command = public["command"].as_str()?;
    let args = public["args"].as_array()?;
    if args.is_empty() && supported_name(command) {
        return Some(public);
    }
    let package = match (command, args.as_slice()) {
        ("uvx" | "npx" | "bunx", [pkg]) => pkg.as_str()?,
        ("npx", [yes, pkg]) if yes == "-y" || yes == "--yes" => pkg.as_str()?,
        _ => return None,
    };
    (package.len() <= 180
        && !package.starts_with(['-', '/', '.'])
        && !package.contains("..")
        && package
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'@' | b'/' | b'.')))
    .then_some(public)
}

fn project_id(settings: &ResolvedSettings) -> &str {
    settings
        .project_id
        .as_deref()
        .filter(|id| *id != "default")
        .unwrap_or("")
}

pub(crate) fn profile_home(data_dir: &Path) -> PathBuf {
    if is_test_adapter_mode() {
        data_dir.join("fixture-home")
    } else {
        crate::db::home_dir()
    }
}

pub(crate) fn codex_home(home: &Path) -> PathBuf {
    let profile = if is_test_adapter_mode() {
        None
    } else {
        std::env::var_os("CODEX_HOME")
    };
    codex_profile_path(home, profile.as_deref())
}

fn codex_profile_path(home: &Path, profile: Option<&std::ffi::OsStr>) -> PathBuf {
    profile
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".codex"))
}

impl Catalog {
    fn insert(&mut self, origin: &str, source: &str, name: &str, value: &Value, native: bool) {
        if name.is_empty() || name.chars().any(char::is_control) || name.len() > 256 {
            return;
        }
        let owner = PROVIDERS.contains(&origin).then(|| origin.to_owned());
        let kind = if origin == "global" && name == "vectocode-tools" {
            "builtin"
        } else if owner.is_some() {
            "inherited"
        } else {
            "custom"
        };
        let id = format!("{origin}:{name}");
        let fingerprint = format!(
            "{:x}",
            Sha256::digest(json!([&id, source, value]).to_string())
        );
        let available = value.is_object() && value["enabled"] != false && value["disabled"] != true;
        let mut enabled = available;
        let mut native = native;
        if let Some(other) = self.defs.get(&id) {
            // A same-name metadata-only file must not clear a native denial.
            native |= other.native;
            self.warnings.push(format!("{name} has more than one definition in {source}. Resolve the duplicate at its source."));
            enabled = false;
        }
        let portable = if owner.is_some() {
            portable_inherited(value)
        } else {
            portable(value)
        };
        self.defs.insert(
            id.clone(),
            Definition {
                id,
                name: name.to_string(),
                owner,
                kind: kind.to_string(),
                source: source.to_string(),
                fingerprint,
                portable,
                native_config: (native && origin != "codex").then(|| value.clone()),
                enabled,
                native,
            },
        );
    }
    fn read(&mut self, path: &Path, origin: &str, source: &str, native: bool) {
        if matches!(origin, "project" | "global")
            && (path.is_symlink() || path.parent().is_some_and(Path::is_symlink))
        {
            self.warnings
                .push(format!("Skipped a linked configuration in {source}."));
            return;
        }
        let raw = match std::fs::read_to_string(path) {
            Ok(raw) => raw,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) => {
                self.warnings.push(format!("Could not read {source}."));
                return;
            }
        };
        let toml = path.extension().is_some_and(|x| x == "toml");
        let parsed: Option<Value> = if toml {
            toml::from_str::<toml::Value>(&raw)
                .ok()
                .and_then(|v| serde_json::to_value(v).ok())
        } else {
            serde_json::from_str(&raw).ok()
        };
        let Some(data) = parsed.filter(Value::is_object) else {
            self.warnings.push(format!(
                "Invalid {source} configuration. Repair it at its source."
            ));
            return;
        };
        if let Some(servers) = data.get(if toml { "mcp_servers" } else { "mcpServers" }) {
            if let Some(map) = servers.as_object() {
                for (name, value) in map {
                    self.insert(origin, source, name, value, native);
                }
            } else {
                self.warnings
                    .push(format!("Invalid server list in {source}."));
            }
        }
        if origin == "claude"
            && let Some(plugins) = data["enabledPlugins"].as_object()
        {
            for (name, enabled) in plugins {
                if enabled == true {
                    self.plugin(origin, name.split('@').next().unwrap_or(name));
                }
            }
        }
    }
    fn plugin(&mut self, provider: &str, name: &str) {
        if !supported_name(name) {
            return;
        }
        let id = format!("plugin:{provider}:{name}");
        self.defs.insert(
            id.clone(),
            Definition {
                id,
                name: name.into(),
                owner: Some(provider.into()),
                kind: "plugin".into(),
                source: if provider == "claude" {
                    "Claude Code plugin"
                } else {
                    "Antigravity plugin"
                }
                .into(),
                fingerprint: String::new(),
                portable: None,
                native_config: None,
                native: false,
                enabled: true,
            },
        );
    }
    fn discover(db: &Db, root: Option<&Path>) -> Self {
        let mut c = Self::default();
        let h = profile_home(&db.data_dir);
        let codex = codex_home(&h);
        c.read(&codex.join("config.toml"), "codex", "Codex", true);
        c.read(
            &codex.join("mcp_config.json"),
            "codex",
            "Codex MCP file",
            false,
        );
        c.read(
            &global_mcp_path(&db.data_dir),
            "global",
            "All projects",
            false,
        );
        if let Some(root) = root {
            c.read(&project_mcp_path(root), "project", "This project", false);
        }
        for (path, origin, label, native) in [
            (".claude.json", "claude", "Claude Code", true),
            (
                ".claude/settings.json",
                "claude",
                "Claude Code settings",
                true,
            ),
            (".gemini/config/mcp_config.json", "agy", "Antigravity", true),
            (
                ".gemini/antigravity/mcp_config.json",
                "agy",
                "Antigravity profile",
                true,
            ),
        ] {
            c.read(&h.join(path), origin, label, native);
        }
        for (provider, path) in [
            ("claude", ".claude/plugins"),
            ("agy", ".gemini/config/plugins"),
            ("agy", ".gemini/antigravity/plugins"),
        ] {
            if let Ok(plugins) = std::fs::read_dir(h.join(path)) {
                for plugin in plugins.flatten().filter(|p| p.path().is_dir()) {
                    if let Some(name) = plugin.file_name().to_str() {
                        c.plugin(provider, name);
                    }
                }
            }
        }
        c
    }
}

type Rules = BTreeMap<(String, String), (String, Rule)>;

fn rules(db: &Db, pid: &str) -> Result<Rules, String> {
    db.with(|c| {
        let mut stmt=c.prepare("SELECT scope_id,connector_id,fingerprint,mode,models FROM connector_grants WHERE scope_id IN ('',?1)")?;
        let rows=stmt.query_map([pid],|row| {
            let models:String=row.get(4)?;
            Ok(((row.get(0)?,row.get(1)?),(row.get(2)?,Rule{mode:row.get(3)?,models:serde_json::from_str(&models).unwrap_or_default()})))
        })?;
        Ok(rows.collect::<Result<Rules,_>>()?)
    }).map_err(|_|UNREADABLE.to_string())
}

// A checkout can contain both project and local settings files. Only a
// deliberate local settings write may turn on broad CLI inheritance there.
pub fn record_choice(db: &Db, scope: &str, pid: Option<&str>, patch: &Value) -> Result<(), String> {
    if !matches!(scope, "project" | "local") {
        return Ok(());
    }
    let Some(id) = pid.filter(|s| !s.is_empty() && *s != "default") else {
        return Ok(());
    };
    let changes = crate::settings::normalize_layer_keys(patch);
    for provider in PROVIDERS {
        let Some(value) = changes["cliInheritance"].get(provider) else {
            continue;
        };
        let name = format!("reuse:{scope}:{provider}");
        db.with(|c|{
            if value.as_bool()==Some(true) {
                c.execute("INSERT OR REPLACE INTO connector_grants(scope_id,connector_id,fingerprint,mode,models) VALUES(?1,?2,'device','all','[]')",params![id,name])?;
            }else{
                c.execute("DELETE FROM connector_grants WHERE scope_id=?1 AND connector_id=?2",params![id,name])?;
            }
            Ok(())
        }).map_err(|_|UNREADABLE.to_string())?;
    }
    Ok(())
}

fn active(settings: &ResolvedSettings, owner: &str, rules: &Rules) -> bool {
    if settings.effective["cliInheritance"][owner].as_bool() != Some(true) {
        return false;
    }
    let origin = settings
        .provenance
        .get(&format!("cliInheritance.{owner}"))
        .map(String::as_str);
    match origin {
        Some(scope @ ("project" | "local")) => rules.contains_key(&(
            project_id(settings).into(),
            format!("reuse:{scope}:{owner}"),
        )),
        Some("global" | "managed" | "cli") => true,
        _ => false,
    }
}

fn evaluate(
    db: &Db,
    root: Option<&Path>,
    settings: &ResolvedSettings,
    provider: &str,
    model: &str,
) -> Result<(Report, Access), String> {
    let pid = project_id(settings);
    let home = profile_home(&db.data_dir);
    let catalog = Catalog::discover(db, root);
    let rules = rules(db, pid)?;
    let target = format!("{provider}:{}", strip_provider_prefix(model));
    let mut access = Access {
        inherit_cli: PROVIDERS.contains(&provider) && active(settings, provider, &rules),
        ..Default::default()
    };
    let mut entries = Vec::new();
    let mut candidates = BTreeMap::<String, usize>::new();
    for d in catalog.defs.values() {
        let owner = d.owner.as_deref();
        let own = owner == Some(provider);
        let source_enabled = owner.is_none_or(|id| active(settings, id, &rules));
        let plugin = d.kind == "plugin";
        let global = rules.get(&(String::new(), d.id.clone()));
        let project = (!pid.is_empty())
            .then(|| rules.get(&(pid.into(), d.id.clone())))
            .flatten();
        let selected = project.or(global);
        let stale = selected.is_some_and(|(fp, _)| fp != &d.fingerprint);
        let requested = selected.map_or(own && d.native, |(_, rule)| match rule.mode.as_str() {
            "all" => true,
            "selected" => rule.models.contains(&target),
            _ => false,
        });
        let eligible: Vec<String> = PROVIDERS
            .iter()
            .copied()
            .filter(|p| {
                !plugin
                    && d.enabled
                    && supported_name(&d.name)
                    && (d.portable.is_some() || (d.native && owner == Some(*p)))
            })
            .map(str::to_string)
            .collect();
        let (status, detail) = if plugin {
            if own && source_enabled {
                (
                    "configured",
                    "Provider-managed plugin. Availability depends on the CLI.",
                )
            } else {
                ("unavailable", "This plugin belongs to its original CLI.")
            }
        } else if !d.enabled {
            ("unavailable", "Disabled or duplicated at its source.")
        } else if !supported_name(&d.name) {
            (
                "unavailable",
                "Use letters, numbers, hyphens and underscores in the server name.",
            )
        } else if stale {
            (
                "blocked",
                "The definition changed. Review it before granting access again.",
            )
        } else if !source_enabled {
            ("blocked", "Enable reuse for the source CLI first.")
        } else if !eligible.iter().any(|p| p == provider) {
            if provider == "local" {
                (
                    "unavailable",
                    "The local model adapter has no MCP transport.",
                )
            } else {
                (
                    "unavailable",
                    "This configuration requires its own CLI or a supported plain MCP transport.",
                )
            }
        } else if !requested {
            (
                "blocked",
                if selected.is_none() {
                    "No assignment for this model."
                } else {
                    "Excluded by the saved rule."
                },
            )
        } else {
            *candidates.entry(d.name.clone()).or_default() += 1;
            (
                "allowed",
                "Assigned for the next run. The server has not been contacted.",
            )
        };
        let transport = match d.portable.as_ref() {
            Some(v) if v["command"].is_string() => "Local command",
            Some(_) => "HTTP",
            None if owner.is_some() => "Provider managed",
            None => "Unsupported configuration",
        };
        entries.push(Entry {
            id: d.id.clone(),
            name: d.name.clone(),
            kind: d.kind.clone(),
            source: d.source.clone(),
            owner: d.owner.clone(),
            fingerprint: d.fingerprint.clone(),
            global_rule: global.map(|x| x.1.clone()),
            project_rule: project.map(|x| x.1.clone()),
            effective_scope: if project.is_some() {
                "project"
            } else if global.is_some() {
                "global"
            } else {
                "default"
            }
            .into(),
            compatible_providers: eligible,
            state: status.into(),
            detail: detail.into(),
            transport: transport.into(),
            source_enabled,
            inherited_from: d.owner.clone(),
            auth_status: match owner {
                Some(p) => cli_auth_status(&home, p).into(),
                None if d.enabled => "configured".into(),
                None => "disabled".into(),
            },
        });
    }
    for e in &mut entries {
        let d = &catalog.defs[&e.id];
        if e.state == "allowed" && candidates.get(&e.name).copied().unwrap_or_default() > 1 {
            e.state = "blocked".into();
            e.detail = "Multiple assigned sources use this name. Disable one or rename it.".into();
        }
        if d.native && d.owner.as_deref() == Some(provider) {
            if e.state == "allowed" {
                access.enabled_native.push(e.name.clone());
                if provider != "codex"
                    && let Some(config) = &d.native_config
                {
                    access.native_servers.insert(e.name.clone(), config.clone());
                }
            } else {
                access.disabled_native.push(e.name.clone())
            }
        } else if e.state == "allowed"
            && let Some(config) = &d.portable
        {
            access.servers.insert(e.name.clone(), config.clone());
        }
    }
    Ok((
        Report {
            provider: provider.into(),
            model: model.into(),
            entries,
            warnings: catalog.warnings,
        },
        access,
    ))
}

pub fn resolve(
    db: &Db,
    project_root: Option<&Path>,
    settings: &ResolvedSettings,
    provider: &str,
    model: &str,
) -> Result<Access, String> {
    evaluate(db, project_root, settings, provider, model).map(|(_, a)| a)
}

pub fn report(
    db: &Db,
    project_root: Option<&Path>,
    settings: &ResolvedSettings,
    provider: &str,
    model: &str,
) -> Result<Report, String> {
    evaluate(db, project_root, settings, provider, model).map(|(r, _)| r)
}

pub fn change(
    db: &Db,
    root: Option<&Path>,
    settings: &ResolvedSettings,
    req: Change,
) -> Result<(), String> {
    let catalog = Catalog::discover(db, root);
    let d = catalog
        .defs
        .get(&req.id)
        .ok_or("Connector removed. Refresh the list.")?;
    if d.fingerprint != req.fingerprint {
        return Err("Connector changed. Refresh and review the new definition.".into());
    }
    if d.kind == "plugin" {
        return Err("Manage this plugin in its own CLI.".into());
    }
    let pid = project_id(settings);
    let scope = match req.scope.as_str() {
        "global" if !d.id.starts_with("project:") => "",
        "project" if !pid.is_empty() && root.is_some() => pid,
        _ => return Err("Select the project that owns this connector first.".into()),
    };
    if !matches!(req.mode.as_str(), "all" | "selected" | "off" | "inherit") {
        return Err("Choose an access rule.".into());
    }
    if req.mode == "selected" && (req.models.is_empty() || req.models.len() > 256) {
        return Err("Select at least one supported model.".into());
    }
    if req.mode != "selected" && !req.models.is_empty() {
        return Err("Choose Selected models before assigning model IDs.".into());
    }
    let mut models = BTreeSet::new();
    for id in &req.models {
        let (p, m) = id.split_once(':').ok_or("Use a provider and model ID.")?;
        if !PROVIDERS.contains(&p)
            || m.trim().is_empty()
            || m.len() > 256
            || m.chars().any(char::is_control)
            || (d.portable.is_none() && (!d.native || d.owner.as_deref() != Some(p)))
        {
            return Err("Unsupported model or transport for this connector.".into());
        }
        models.insert(format!("{p}:{}", strip_provider_prefix(m)));
    }
    if matches!(req.mode.as_str(), "all" | "selected")
        && (!d.enabled || !supported_name(&d.name) || (!d.native && d.portable.is_none()))
    {
        return Err("This connector needs a supported configuration first.".into());
    }
    db.with(|c| {
        if req.mode == "inherit" {
            c.execute(
                "DELETE FROM connector_grants WHERE scope_id=?1 AND connector_id=?2",
                params![scope, d.id],
            )?;
        } else {
            c.execute(
                "INSERT INTO connector_grants(scope_id,connector_id,fingerprint,mode,models)
                VALUES(?1,?2,?3,?4,?5) ON CONFLICT(scope_id,connector_id) DO UPDATE SET
                fingerprint=excluded.fingerprint,mode=excluded.mode,models=excluded.models",
                params![
                    scope,
                    d.id,
                    d.fingerprint,
                    req.mode,
                    json!(models).to_string()
                ],
            )?;
        }
        Ok(())
    })
    .map_err(|_| UNREADABLE.to_string())
}

fn scope_file(db: &Db, root: Option<&Path>, scope: &str) -> Result<PathBuf, String> {
    match scope {
        "global" => Ok(global_mcp_path(&db.data_dir)),
        "project" => root
            .map(project_mcp_path)
            .ok_or("Open a project before changing its tools.".into()),
        _ => Err("Choose All projects or This project.".into()),
    }
}

fn existing(path: &Path) -> Result<Map<String, Value>, String> {
    Ok(crate::extensions::existing_mcp_config(path)?["mcpServers"]
        .as_object()
        .cloned()
        .unwrap_or_default())
}

// Reconnecting a name must not reactivate a previously granted command.
pub fn forget(db: &Db, scope: &str, pid: Option<&str>, name: &str) -> Result<(), String> {
    let id = format!("{scope}:{name}");
    db.with(|c| {
        if scope == "global" {
            c.execute("DELETE FROM connector_grants WHERE connector_id=?1", [id])?;
        } else if let Some(pid) = pid {
            c.execute(
                "DELETE FROM connector_grants WHERE scope_id=?1 AND connector_id=?2",
                params![pid, id],
            )?;
        }
        Ok(())
    })
    .map_err(|_| UNREADABLE.to_string())
}

pub fn replace(
    db: &Db,
    root: Option<&Path>,
    pid: Option<&str>,
    scope: &str,
    servers: Value,
) -> Result<(), String> {
    let next = servers
        .as_object()
        .ok_or("Enter an object of named tools.")?;
    let old = existing(&scope_file(db, root, scope)?)?;
    let changed: Vec<_> = old
        .into_iter()
        .filter_map(|(name, entry)| (next.get(&name) != Some(&entry)).then_some(name))
        .collect();
    crate::extensions::save_mcp_config(&db.data_dir, scope, root, servers).map_err(|_| {
        "Could not save the tool list. Check write access and try again.".to_string()
    })?;
    for name in changed {
        forget(db, scope, pid, &name)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct NewServer {
    pub project_id: Option<String>,
    pub name: String,
    pub scope: String,
    pub config: Value,
}

pub fn create(db: &Db, root: Option<&Path>, new: NewServer) -> Result<String, String> {
    let name = new.name.trim();
    if !supported_name(name) || name == "vectocode-tools" {
        return Err(
            "Choose a short server name using letters, numbers, hyphens or underscores.".into(),
        );
    }
    let value=portable(&new.config).ok_or("Use a plain command and arguments or a credential-free HTTP endpoint. Keep credentials in their original client.")?;
    let mut servers = existing(&scope_file(db, root, &new.scope)?)?;
    if servers.contains_key(name) {
        return Err("This name is already in use in this scope.".into());
    }
    servers.insert(name.to_string(), value);
    forget(db, &new.scope, new.project_id.as_deref(), name)?;
    replace(
        db,
        root,
        new.project_id.as_deref(),
        &new.scope,
        Value::Object(servers),
    )?;
    Ok(format!("{}:{name}", new.scope))
}

pub fn remove(
    db: &Db,
    root: Option<&Path>,
    pid: Option<&str>,
    id: &str,
    fingerprint: &str,
) -> Result<(), String> {
    let catalog = Catalog::discover(db, root);
    let d = catalog
        .defs
        .get(id)
        .ok_or("Connector removed. Refresh the list.")?;
    if d.kind != "custom" || d.fingerprint != fingerprint {
        return Err("This definition has changed or belongs to another client. Refresh and review its source.".into());
    }
    let scope = id.split_once(':').ok_or("Invalid connector.")?.0;
    let mut servers = existing(&scope_file(db, root, scope)?)?;
    servers.remove(&d.name);
    replace(db, root, pid, scope, Value::Object(servers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SettingsStore;

    struct Fixture {
        db: Db,
        root: PathBuf,
        store: SettingsStore,
    }
    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("vc-access-{}", uuid::Uuid::new_v4()));
            let root = dir.join("sample");
            std::fs::create_dir_all(&root).unwrap();
            Self {
                db: Db::open_in_memory(&dir).unwrap(),
                store: SettingsStore::new(dir, json!({})),
                root,
            }
        }
        fn settings(&self) -> ResolvedSettings {
            self.store.resolve(Some("sample"), Some(&self.root))
        }
        fn access(&self, provider: &str, model: &str) -> Access {
            resolve(
                &self.db,
                Some(&self.root),
                &self.settings(),
                provider,
                model,
            )
            .unwrap()
        }
        fn add(&self, name: &str, scope: &str) {
            create(
                &self.db,
                Some(&self.root),
                NewServer {
                    project_id: Some("sample".into()),
                    scope: scope.into(),
                    name: name.into(),
                    config: json!({"command":"uvx","args":["blender-mcp"]}),
                },
            )
            .unwrap();
        }
        fn change(&self, id: &str, scope: &str, mode: &str, models: &[&str]) -> Result<(), String> {
            let defs = Catalog::discover(&self.db, Some(&self.root));
            change(
                &self.db,
                Some(&self.root),
                &self.settings(),
                Change {
                    project_id: Some("sample".into()),
                    scope: scope.into(),
                    id: id.into(),
                    mode: mode.into(),
                    fingerprint: defs.defs[id].fingerprint.clone(),
                    models: models.iter().map(|m| m.to_string()).collect(),
                },
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.db.data_dir);
        }
    }

    #[test]
    fn one_selected_all_project_override_and_removal() {
        let _test = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        f.add("Blender", "global");
        assert!(f.access("claude", "one").servers.is_empty());
        f.change("global:Blender", "global", "selected", &["claude:one"])
            .unwrap();
        assert!(
            f.access("claude", "claude:one")
                .servers
                .contains_key("Blender")
        );
        assert!(f.access("codex", "one").servers.is_empty());
        f.change(
            "global:Blender",
            "global",
            "selected",
            &["claude:one", "codex:two"],
        )
        .unwrap();
        assert!(f.access("codex", "two").servers.contains_key("Blender"));
        assert!(f.access("agy", "two").servers.is_empty());
        f.change("global:Blender", "global", "all", &[]).unwrap();
        assert!(f.access("agy", "future").servers.contains_key("Blender"));
        assert!(f.access("local", "future").servers.is_empty());
        f.change("global:Blender", "project", "off", &[]).unwrap();
        assert!(f.access("agy", "future").servers.is_empty());
        assert!(
            resolve(&f.db, None, &f.store.resolve(None, None), "agy", "future")
                .unwrap()
                .servers
                .contains_key("Blender")
        );
        f.change("global:Blender", "project", "inherit", &[])
            .unwrap();
        assert!(f.access("agy", "future").servers.contains_key("Blender"));
        let c = Catalog::discover(&f.db, Some(&f.root));
        remove(
            &f.db,
            Some(&f.root),
            Some("sample"),
            "global:Blender",
            &c.defs["global:Blender"].fingerprint,
        )
        .unwrap();
        f.add("Blender", "global");
        assert!(f.access("agy", "future").servers.is_empty());
        assert!(
            f.change("global:Blender", "global", "selected", &[])
                .is_err()
        );
        assert!(
            f.change("global:Blender", "global", "selected", &["local:model"])
                .is_err()
        );
    }

    #[test]
    fn project_files_do_not_grant_access_and_changes_require_fresh_review() {
        let _test = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        f.add("Blender", "project");
        assert!(f.change("project:Blender", "global", "all", &[]).is_err());
        f.change("project:Blender", "project", "all", &[]).unwrap();
        let old = Catalog::discover(&f.db, Some(&f.root));
        crate::extensions::save_mcp_config(
            &f.db.data_dir,
            "project",
            Some(&f.root),
            json!({"Blender":{"command":"different"}}),
        )
        .unwrap();
        assert!(f.access("claude", "one").servers.is_empty());
        let stale = Change {
            project_id: Some("sample".into()),
            scope: "project".into(),
            id: "project:Blender".into(),
            mode: "all".into(),
            models: vec![],
            fingerprint: old.defs["project:Blender"].fingerprint.clone(),
        };
        assert!(change(&f.db, Some(&f.root), &f.settings(), stale).is_err());
        f.add("Blender", "global");
        f.change("global:Blender", "global", "all", &[]).unwrap();
        f.change("project:Blender", "project", "all", &[]).unwrap();
        assert!(f.access("claude", "one").servers.is_empty());
        f.change("project:Blender", "project", "off", &[]).unwrap();
        assert_eq!(
            f.access("claude", "one").servers["Blender"]["command"],
            "uvx"
        );
    }

    #[test]
    fn inherited_tools_require_consent_and_private_fields_never_cross_providers() {
        let _test = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        let home = profile_home(&f.db.data_dir);
        std::fs::create_dir_all(home.join(".codex")).unwrap();
        std::fs::write(home.join(".codex/config.toml"),"[mcp_servers.Blender]\ncommand='uvx'\nargs=['blender-mcp']\n[mcp_servers.Other]\ncommand='second'\n").unwrap();
        std::fs::write(
            home.join(".claude.json"),
            json!({"mcpServers":{"private":{"command":"mock","env":{"SAMPLE":"synthetic-only"}}}})
                .to_string(),
        )
        .unwrap();
        let change_json = json!({"cliInheritance.codex":true,"cliInheritance.claude":true});
        f.store
            .update_scope("project", Some("sample"), Some(&f.root), &change_json)
            .unwrap();
        assert!(!f.access("codex", "one").inherit_cli);
        record_choice(&f.db, "project", Some("sample"), &change_json).unwrap();
        assert!(f.access("codex", "one").inherit_cli);
        assert_eq!(f.access("codex", "one").enabled_native.len(), 2);
        assert!(
            f.access("claude", "one")
                .native_servers
                .contains_key("private")
        );
        f.change("codex:Blender", "project", "selected", &["agy:two"])
            .unwrap();
        assert_eq!(f.access("codex", "one").disabled_native, ["Blender"]);
        assert_eq!(
            f.access("agy", "two").servers["Blender"]["args"][0],
            "blender-mcp"
        );
        assert!(
            f.change("claude:private", "project", "selected", &["agy:two"])
                .is_err()
        );
        f.change("claude:private", "project", "all", &[]).unwrap();
        assert!(!f.access("agy", "two").servers.contains_key("private"));
        let report = report(&f.db, Some(&f.root), &f.settings(), "claude", "one").unwrap();
        assert!(!json!(report).to_string().contains("synthetic-only"));
        assert!(!format!("{:?}", f.access("claude", "one")).contains("synthetic-only"));
        assert!(portable(&json!({"url":"https://service.invalid/mcp?auth=example"})).is_none());
        assert!(portable(&json!({"command":"mock","args":["--token","placeholder"]})).is_none());
    }

    #[test]
    fn custom_profile_and_next_launch_after_revocation() {
        let _test = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        let base = profile_home(&f.db.data_dir);
        let profile = base.join("alternate");
        assert_eq!(
            codex_profile_path(&base, Some(profile.as_os_str())),
            profile
        );
        assert_eq!(
            codex_profile_path(&base, Some(std::ffi::OsStr::new(""))),
            base.join(".codex")
        );
        assert_eq!(codex_home(&base), base.join(".codex"));

        f.add("Blender", "project");
        f.change("project:Blender", "project", "all", &[]).unwrap();
        let launched = f.access("codex", "fixture");
        f.change("project:Blender", "project", "off", &[]).unwrap();
        assert!(launched.servers.contains_key("Blender"));
        assert!(f.access("codex", "fixture").servers.is_empty());
    }

    #[test]
    fn native_duplicates_and_opaque_arguments_stay_out_of_portable_grants() {
        let _test = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        let profile = profile_home(&f.db.data_dir);
        assert_eq!(codex_home(&profile), profile.join(".codex"));
        let codex = codex_home(&profile);
        std::fs::create_dir_all(&codex).unwrap();
        std::fs::write(
            codex.join("config.toml"),
            "[mcp_servers.Duplicate]\ncommand='fixture'\n[mcp_servers.Keep]\ncommand='fixture'\n",
        )
        .unwrap();
        std::fs::write(
            codex.join("mcp_config.json"),
            json!({"mcpServers":{"Duplicate":{"command":"different"}}}).to_string(),
        )
        .unwrap();
        f.store
            .update_scope("global", None, None, &json!({"cliInheritance.codex":true}))
            .unwrap();
        let grants = f.access("codex", "sample");
        assert_eq!(grants.enabled_native, ["Keep"]);
        assert_eq!(grants.disabled_native, ["Duplicate"]);
        assert!(grants.native_servers.is_empty());
        for definition in [
            json!({"command":"python","args":["runner.py","opaque-value"]}),
            json!({"command":"npx","args":["-y","example","another-value"]}),
            json!({"url":"https://example.invalid/mcp/opaque-value"}),
            json!({"url":"https://example.invalid/mcp","args":["unused"]}),
            json!({"url":"https://example.invalid/mcp","headers":{"Authorization":"placeholder"}}),
        ] {
            assert!(portable_inherited(&definition).is_none());
        }
        for definition in [
            json!({"command":"uvx","args":["blender-mcp"]}),
            json!({"command":"npx","args":["-y","@example/mcp@latest"]}),
            json!({"serverUrl":"https://example.invalid/mcp"}),
        ] {
            assert!(portable_inherited(&definition).is_some());
        }
    }

    #[test]
    fn malformed_config_cannot_discard_a_grant_or_unrelated_metadata() {
        let _test = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        let path = global_mcp_path(&f.db.data_dir);
        std::fs::write(
            &path,
            json!({"mcpServers":{},"metadata":{"version":1}}).to_string(),
        )
        .unwrap();
        f.add("Blender", "global");
        f.change("global:Blender", "global", "all", &[]).unwrap();
        let original = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&original).unwrap()["metadata"]["version"],
            1
        );
        assert!(replace(&f.db, None, None, "global", json!([])).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        std::fs::write(&path, "{broken").unwrap();
        assert!(replace(&f.db, None, None, "global", json!({})).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{broken");
        assert!(f.access("codex", "one").servers.is_empty());
        std::fs::write(&path, original).unwrap();
        assert!(f.access("codex", "one").servers.contains_key("Blender"));
    }

    #[cfg(unix)]
    #[test]
    fn linked_project_config_is_neither_loaded_nor_replaced() {
        let _test = crate::adapters::override_test_adapter_mode(true);
        let f = Fixture::new();
        let path = project_mcp_path(&f.root);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let outside = f.db.data_dir.join("fixture.json");
        let original = json!({"mcpServers":{"Fixture":{"command":"fixture"}}}).to_string();
        std::fs::write(&outside, &original).unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(Catalog::discover(&f.db, Some(&f.root)).defs.is_empty());
        assert!(replace(&f.db, Some(&f.root), Some("sample"), "project", json!({})).is_err());
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), original);
    }
}
