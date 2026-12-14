use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use sysinfo::System;
use thiserror::Error;

// Upper bound for explicitly configured concurrency. Defaults still follow RAM.
pub const MAX_HEAVY_TASKS: u32 = 64;

pub const PARITY_SCHEMA_RAW: &str = include_str!("../../../docs/PARITY-SCHEMA.json");

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("{0}")]
    Invalid(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type SettingsResult<T> = Result<T, SettingsError>;

pub const HOOK_EVENTS: [&str; 10] = [
    "WorktreeCreate",
    "WorktreeRemove",
    "Setup",
    "SessionStart",
    "PreToolUse",
    "PostToolUse",
    "PreInvocation",
    "PostInvocation",
    "Stop",
    "CwdChanged",
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct HookDefinition {
    #[serde(default = "default_matcher")]
    pub matcher: String,
    pub command: String,
    #[serde(default = "default_hook_timeout")]
    pub timeout_secs: u64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_matcher() -> String {
    "*".to_string()
}

fn default_hook_timeout() -> u64 {
    60
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemRamInfo {
    pub total_ram_gb: f64,
    pub available_ram_gb: f64,
    pub recommended_heavy_build_cap: u32,
    pub cpu_count: usize,
}

pub fn detect_system_ram() -> SystemRamInfo {
    let mut sys = System::new();
    sys.refresh_memory();
    let mut total = sys.total_memory();
    let mut available = sys.available_memory();
    // A container can see more host memory than its workers may use.
    if let Some(group) = sys.cgroup_limits()
        && group.total_memory > 0
        && group.total_memory < total
    {
        total = group.total_memory;
        available = available.min(group.free_memory);
    }
    let total_gb = total as f64 / 1_073_741_824.0;
    let avail_gb = available as f64 / 1_073_741_824.0;
    let cap = ram_gb_to_build_cap(total_gb);
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    SystemRamInfo {
        total_ram_gb: (total_gb * 10.0).round() / 10.0,
        available_ram_gb: (avail_gb * 10.0).round() / 10.0,
        recommended_heavy_build_cap: cap,
        cpu_count: cpus,
    }
}

impl SystemRamInfo {
    /// Estimate *additional* parallel workers. This is advisory. A compiler,
    /// a remote model client and a local model have different memory costs.
    pub fn suggested_fleet_slots(&self, busy: u32) -> Option<u32> {
        let total = self.total_ram_gb;
        let available = self.available_ram_gb;
        if !total.is_finite()
            || total <= 0.
            || !available.is_finite()
            || available < 0.
            || self.cpu_count == 0
        {
            return None;
        }
        // Leave one CPU thread for the UI where possible. Allow a worker per
        // 6 GiB installed, with 2 GiB free per new worker after OS headroom.
        let cpu = self
            .cpu_count
            .saturating_sub(1)
            .clamp(1, MAX_HEAVY_TASKS as usize) as u32;
        let installed = ((total / 6.).floor() as u32).max(1);
        let reserve = (total / 4.).min(2.);
        let memory = ((available.min(total) - reserve).max(0.) / 2.).floor() as u32;
        Some(cpu.min(installed).saturating_sub(busy).min(memory))
    }
}

/// Auto-scales concurrent heavy build/test cap based on host RAM:
/// <= 18 GB -> 2 (e.g. 16 GB laptop), <= 34 GB -> 4, <= 66 GB -> 6, > 66 GB -> 8.
pub fn ram_gb_to_build_cap(total_ram_gb: f64) -> u32 {
    if total_ram_gb <= 18.0 {
        2
    } else if total_ram_gb <= 34.0 {
        4
    } else if total_ram_gb <= 66.0 {
        6
    } else {
        8
    }
}

pub fn parity_schema_json() -> Value {
    serde_json::from_str(PARITY_SCHEMA_RAW).unwrap_or_else(|_| json!({ "settings": [] }))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSettings {
    pub project_id: Option<String>,
    pub effective: Value,
    pub layers: SettingsLayers,
    pub provenance: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsLayers {
    pub global: Value,
    pub project: Value,
    pub local: Value,
}

#[derive(Clone)]
pub struct SettingsStore {
    data_dir: PathBuf,
    cli_overrides: Value,
}

impl SettingsStore {
    pub fn new(data_dir: PathBuf, cli_overrides: Value) -> Self {
        Self {
            data_dir,
            cli_overrides: if cli_overrides.is_object() {
                cli_overrides
            } else {
                json!({})
            },
        }
    }

    pub fn global_path(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    pub fn managed_path(&self) -> PathBuf {
        self.data_dir.join("managed-settings.json")
    }

    pub fn project_path(project_root: &Path) -> PathBuf {
        project_root.join(".vectocode").join("settings.json")
    }

    pub fn local_path(project_root: &Path) -> PathBuf {
        project_root.join(".vectocode").join("settings.local.json")
    }

    pub fn defaults_object() -> Map<String, Value> {
        let ram = detect_system_ram();
        let mut root = json!({
            "model": "claude-sonnet-4-6",
            "effort": "medium",
            "shieldMode": "Balanced",
            "permissions": {
                "allow": [],
                "ask": [],
                "deny": ["Read(**/.env)", "Read(**/.env.*)", "Bash(rm -rf /*)"]
            },
            "sandbox": {
                "enabled": true,
                "allowWrite": [],
                "allowedDomains": []
            },
            "nonWorkspaceFileAccess": "ask",
            "internetAccess": "ask",
            "browser": {
                "allowlist": ["localhost", "127.0.0.1"],
                "downloadsPath": "",
                "linkHandling": "internal",
                "saveHistory": true
            },
            "env": {},
            "worktreeInclude": [".env.example", ".nvmrc", ".node-version", ".tool-versions"],
            "sharedCachePaths": [],
            "hooks": {
                "WorktreeCreate": [],
                "WorktreeRemove": [],
                "Setup": [],
                "SessionStart": [],
                "PreToolUse": [],
                "PostToolUse": [],
                "PreInvocation": [],
                "PostInvocation": [],
                "Stop": [],
                "CwdChanged": [],
                "disableAllHooks": false
            },
            "autoCompact": {
                "enabled": true,
                "windowPercent": 80,
                "windowTokens": null
            },
            "gitAttribution": {
                "enabled": true,
                "commitTrailer": "Generated-by: VectoCode",
                "prFooter": "Prepared locally with VectoCode"
            },
            "respectGitignore": true,
            "autoMemoryEnabled": true,
            "includeGitInstructions": true,
            "injectWorkbenchContext": true,
            "runSendMode": "steer",
            "cleanupPeriodDays": 30,
            "workspaceDensity": "engineering",
            "keepAwake": false,
            "runInBackground": false,
            "notifications": true,
            "statusLine": "{branch} | {gear} | {shield} | {contextPct}%",
            "cronTz": "UTC",
            "ramHeavyBuildCap": ram.recommended_heavy_build_cap,
            "cliInheritance": {
                "claude": false,
                "agy": false,
                "codex": false,
                "strictMcpConfig": true
            }
        });
        root.as_object_mut().cloned().unwrap_or_default()
    }

    pub fn load_layer_file(path: &Path) -> Value {
        if !path.exists() {
            return json!({});
        }
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .filter(|v| v.is_object())
            .unwrap_or_else(|| json!({}))
    }

    pub fn resolve(
        &self,
        project_id: Option<&str>,
        project_root: Option<&Path>,
    ) -> ResolvedSettings {
        let defaults = Value::Object(Self::defaults_object());
        let global = normalize_layer_keys(&Self::load_layer_file(&self.global_path()));
        let project = project_root
            .map(|p| normalize_layer_keys(&Self::load_layer_file(&Self::project_path(p))))
            .unwrap_or_else(|| json!({}));
        let local = project_root
            .map(|p| normalize_layer_keys(&Self::load_layer_file(&Self::local_path(p))))
            .unwrap_or_else(|| json!({}));
        let cli = normalize_layer_keys(&self.cli_overrides);
        let managed = normalize_layer_keys(&Self::load_layer_file(&self.managed_path()));

        let mut effective = defaults.clone();
        let mut provenance: BTreeMap<String, String> = BTreeMap::new();
        for key in all_schema_keys() {
            provenance.insert(key, "default".to_string());
        }

        // Apply from lowest to highest: global -> project -> local -> cli -> managed
        let ordered: [(&str, &Value); 5] = [
            ("global", &global),
            ("project", &project),
            ("local", &local),
            ("cli", &cli),
            ("managed", &managed),
        ];

        for (layer_name, layer_val) in ordered {
            apply_layer(&mut effective, layer_val, layer_name, &mut provenance);
        }

        // Apply VECTOCODE_AUTO_COMPACT_WINDOW env override if set
        if let Ok(raw_env) = std::env::var("VECTOCODE_AUTO_COMPACT_WINDOW") {
            let trimmed = raw_env.trim();
            if !trimmed.is_empty() {
                apply_autocompact_override(trimmed, &mut effective, &mut provenance, "cli");
            }
        }

        // Managed guardrail: always keep base .env deny protections in permissions.deny
        ensure_managed_guardrails(&mut effective);

        ResolvedSettings {
            project_id: project_id.map(str::to_string),
            effective,
            layers: SettingsLayers {
                global,
                project,
                local,
            },
            provenance,
        }
    }

    pub fn update_scope(
        &self,
        scope: &str,
        project_id: Option<&str>,
        project_root: Option<&Path>,
        incoming: &Value,
    ) -> SettingsResult<ResolvedSettings> {
        let target_path = match scope {
            "global" => self.global_path(),
            "project" => {
                let root = project_root.ok_or_else(|| {
                    SettingsError::Invalid(
                        "Open a project folder first to change settings for this project.".into(),
                    )
                })?;
                Self::project_path(root)
            }
            "local" => {
                let root = project_root.ok_or_else(|| {
                    SettingsError::Invalid(
                        "Open a project folder first to change settings just for this PC.".into(),
                    )
                })?;
                Self::local_path(root)
            }
            other => {
                return Err(SettingsError::Invalid(format!(
                    "Unsupported settings scope '{other}'. Expected global, project, or local."
                )));
            }
        };

        let normalized = normalize_layer_keys(incoming);
        validate_settings_patch(&normalized)?;

        let mut existing = normalize_layer_keys(&Self::load_layer_file(&target_path));
        deep_patch(&mut existing, &normalized);

        if let Some(parent) = target_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let body = serde_json::to_string_pretty(&existing)?;
        std::fs::write(&target_path, body)?;

        Ok(self.resolve(project_id, project_root))
    }

    /// Returns merged env vars with their provenance layer (`global` / `project` / `local` / `cli` / `managed`).
    pub fn env_with_provenance(
        &self,
        project_root: Option<&Path>,
    ) -> Vec<(String, String, String)> {
        let global = normalize_layer_keys(&Self::load_layer_file(&self.global_path()));
        let project = project_root
            .map(|p| normalize_layer_keys(&Self::load_layer_file(&Self::project_path(p))))
            .unwrap_or_else(|| json!({}));
        let local = project_root
            .map(|p| normalize_layer_keys(&Self::load_layer_file(&Self::local_path(p))))
            .unwrap_or_else(|| json!({}));
        let cli = normalize_layer_keys(&self.cli_overrides);
        let managed = normalize_layer_keys(&Self::load_layer_file(&self.managed_path()));

        let mut map: BTreeMap<String, (String, String)> = BTreeMap::new();
        for (layer, val) in [
            ("global", &global),
            ("project", &project),
            ("local", &local),
            ("cli", &cli),
            ("managed", &managed),
        ] {
            if let Some(obj) = val.get("env").and_then(Value::as_object) {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        map.insert(k.clone(), (s.to_string(), layer.to_string()));
                    }
                }
            }
        }
        map.into_iter().map(|(k, (v, l))| (k, v, l)).collect()
    }
}

pub fn parse_autocompact_spec(spec: &str) -> Result<AutoCompactSpec, String> {
    let s = spec.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err(
            "Provide a percent (e.g. 80%), token count (e.g. 120000 or 1M), or off.".into(),
        );
    }
    if s == "off" || s == "false" || s == "disabled" {
        return Ok(AutoCompactSpec::Off);
    }
    if s == "on" || s == "true" {
        return Ok(AutoCompactSpec::Percent(80));
    }
    if let Some(pct_str) = s.strip_suffix('%') {
        let pct: u64 = pct_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid auto-compact percentage: '{spec}'"))?;
        if !(10..=98).contains(&pct) {
            return Err("Auto-compact percentage must be between 10% and 98%.".into());
        }
        return Ok(AutoCompactSpec::Percent(pct));
    }
    if let Some(m_str) = s.strip_suffix('m') {
        let m: f64 = m_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid auto-compact token value: '{spec}'"))?;
        let tokens = (m * 1_000_000.0).round() as u64;
        if tokens < 4000 {
            return Err("Auto-compact token ceiling must be at least 4000 tokens.".into());
        }
        return Ok(AutoCompactSpec::Tokens(tokens));
    }
    if let Some(k_str) = s.strip_suffix('k') {
        let k: f64 = k_str
            .trim()
            .parse()
            .map_err(|_| format!("Invalid auto-compact token value: '{spec}'"))?;
        let tokens = (k * 1_000.0).round() as u64;
        if tokens < 4000 {
            return Err("Auto-compact token ceiling must be at least 4000 tokens.".into());
        }
        return Ok(AutoCompactSpec::Tokens(tokens));
    }
    let num: u64 = s
        .parse()
        .map_err(|_| format!("Invalid auto-compact value: '{spec}'"))?;
    if (10..=98).contains(&num) {
        Ok(AutoCompactSpec::Percent(num))
    } else if num >= 4000 {
        Ok(AutoCompactSpec::Tokens(num))
    } else {
        Err("Use a percentage between 10 and 98, or a token ceiling of at least 4000.".into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoCompactSpec {
    Off,
    Percent(u64),
    Tokens(u64),
}

fn apply_autocompact_override(
    raw: &str,
    effective: &mut Value,
    provenance: &mut BTreeMap<String, String>,
    source: &str,
) {
    if let Ok(parsed) = parse_autocompact_spec(raw) {
        let ac = effective.as_object_mut().and_then(|o| {
            o.entry("autoCompact")
                .or_insert_with(|| json!({}))
                .as_object_mut()
        });
        if let Some(ac) = ac {
            match parsed {
                AutoCompactSpec::Off => {
                    ac.insert("enabled".into(), json!(false));
                    provenance.insert("autoCompact.enabled".into(), source.into());
                }
                AutoCompactSpec::Percent(p) => {
                    ac.insert("enabled".into(), json!(true));
                    ac.insert("windowPercent".into(), json!(p));
                    ac.insert("windowTokens".into(), Value::Null);
                    provenance.insert("autoCompact.enabled".into(), source.into());
                    provenance.insert("autoCompact.windowPercent".into(), source.into());
                    provenance.insert("autoCompact.windowTokens".into(), source.into());
                }
                AutoCompactSpec::Tokens(t) => {
                    ac.insert("enabled".into(), json!(true));
                    ac.insert("windowTokens".into(), json!(t));
                    provenance.insert("autoCompact.enabled".into(), source.into());
                    provenance.insert("autoCompact.windowTokens".into(), source.into());
                }
            }
        }
    }
}

/// Converts any dotted keys (e.g. `"permissions.allow": [...]`) into nested JSON objects
/// so both nested and dotted updates behave identically.
pub fn normalize_layer_keys(val: &Value) -> Value {
    let Some(obj) = val.as_object() else {
        return json!({});
    };
    let mut out = Map::new();
    for (k, v) in obj {
        if k.contains('.') {
            insert_dotted(&mut out, k, v.clone());
        } else if let Some(sub) = v.as_object() {
            let norm_sub = normalize_layer_keys(&Value::Object(sub.clone()));
            if let Some(existing) = out.get_mut(k) {
                deep_patch(existing, &norm_sub);
            } else {
                out.insert(k.clone(), norm_sub);
            }
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

fn insert_dotted(root: &mut Map<String, Value>, dotted: &str, value: Value) {
    let parts: Vec<&str> = dotted.split('.').collect();
    if parts.is_empty() {
        return;
    }
    let mut cur = root;
    for part in &parts[..parts.len() - 1] {
        let entry = cur
            .entry((*part).to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(Map::new());
        }
        let Some(next) = entry.as_object_mut() else {
            return;
        };
        cur = next;
    }
    if let Some(last) = parts.last() {
        cur.insert((*last).to_string(), value);
    }
}

pub fn parse_hook_definitions(val: &Value) -> Vec<HookDefinition> {
    let mut out = Vec::new();
    for item in val.as_array().into_iter().flatten() {
        if let Some(cmd) = item.as_str() {
            let trimmed = cmd.trim();
            if !trimmed.is_empty() {
                out.push(HookDefinition {
                    matcher: "*".to_string(),
                    command: trimmed.to_string(),
                    timeout_secs: 60,
                    enabled: true,
                });
            }
        } else if let Ok(def) = serde_json::from_value::<HookDefinition>(item.clone())
            && !def.command.trim().is_empty()
        {
            out.push(def);
        }
    }
    out
}

fn deep_patch(dst: &mut Value, src: &Value) {
    if let (Some(d), Some(s)) = (dst.as_object_mut(), src.as_object()) {
        for (k, v) in s {
            if v.is_null() {
                d.remove(k);
                continue;
            }
            if k == "env" && v.is_object() {
                let target = d.entry(k.clone()).or_insert_with(|| json!({}));
                if !target.is_object() {
                    *target = json!({});
                }
                if let (Some(tobj), Some(sobj)) = (target.as_object_mut(), v.as_object()) {
                    for (ek, ev) in sobj {
                        if ev.is_null() {
                            tobj.remove(ek);
                        } else {
                            tobj.insert(ek.clone(), ev.clone());
                        }
                    }
                }
            } else if v.is_object() && d.get(k).is_some_and(Value::is_object) {
                if let Some(target) = d.get_mut(k) {
                    deep_patch(target, v);
                }
                if d.get(k)
                    .and_then(Value::as_object)
                    .is_some_and(|m| m.is_empty())
                {
                    d.remove(k);
                }
            } else {
                d.insert(k.clone(), v.clone());
            }
        }
    } else {
        *dst = src.clone();
    }
}

pub fn validate_settings_patch(patch: &Value) -> SettingsResult<()> {
    let Some(obj) = patch.as_object() else {
        return Err(SettingsError::Invalid(
            "Settings payload must be a JSON object.".into(),
        ));
    };

    if let Some(days) = obj.get("cleanupPeriodDays")
        && !days.is_null()
    {
        let Some(n) = days.as_i64() else {
            return Err(SettingsError::Invalid(
                "Keep old history for at least 1 day (enter a whole number).".into(),
            ));
        };
        if n <= 0 {
            return Err(SettingsError::Invalid(
                "Keep old history for at least 1 day (0 days is not allowed).".into(),
            ));
        }
    }

    if let Some(effort) = obj.get("effort").and_then(Value::as_str)
        && !matches!(effort, "low" | "medium" | "high" | "max")
    {
        return Err(SettingsError::Invalid(format!(
            "Unknown thinking depth '{effort}'. Choose low, medium, high, or max."
        )));
    }

    if let Some(run_mode) = obj.get("runSendMode")
        && !run_mode.is_null()
        && !matches!(run_mode.as_str(), Some("steer" | "queue"))
    {
        return Err(SettingsError::Invalid(
            "Choose either 'steer' or 'queue' for While a model is working.".into(),
        ));
    }

    if let Some(shield) = obj.get("shieldMode").and_then(Value::as_str)
        && !matches!(shield, "Guarded" | "Balanced" | "Full Auto" | "Plan")
    {
        return Err(SettingsError::Invalid(format!(
            "Unknown safety mode '{shield}'. Choose Guarded, Balanced, Full Auto, or Plan."
        )));
    }

    if let Some(cap) = obj.get("ramHeavyBuildCap")
        && !cap.is_null()
    {
        let Some(n) = cap.as_i64() else {
            return Err(SettingsError::Invalid(
                "Heavy builds at once must be a number between 1 and 64.".into(),
            ));
        };
        if !(1..=i64::from(MAX_HEAVY_TASKS)).contains(&n) {
            return Err(SettingsError::Invalid(
                "Heavy builds at once must be between 1 and 64.".into(),
            ));
        }
    }

    if let Some(ac) = obj.get("autoCompact").and_then(Value::as_object) {
        if let Some(pct) = ac.get("windowPercent").and_then(Value::as_i64)
            && !(10..=98).contains(&pct)
        {
            return Err(SettingsError::Invalid(
                "Auto-summary trigger must be between 10% and 98%.".into(),
            ));
        }
        if let Some(tok) = ac.get("windowTokens")
            && !tok.is_null()
            && tok.as_i64().is_none_or(|v| v < 4000)
        {
            return Err(SettingsError::Invalid(
                "Custom chat memory limit must be blank or at least 4000 tokens.".into(),
            ));
        }
    }

    if let Some(tz) = obj.get("cronTz").and_then(Value::as_str)
        && !tz.trim().is_empty()
        && tz.parse::<chrono_tz::Tz>().is_err()
    {
        return Err(SettingsError::Invalid(format!(
            "Unknown time zone '{tz}'. Use a standard name like UTC or America/New_York."
        )));
    }

    Ok(())
}

fn concat_dedup_keys() -> HashSet<&'static str> {
    HashSet::from([
        "permissions.allow",
        "permissions.ask",
        "permissions.deny",
        "sandbox.allowWrite",
        "sandbox.allowedDomains",
        "browser.allowlist",
        "worktreeInclude",
        "sharedCachePaths",
        "hooks.WorktreeCreate",
        "hooks.WorktreeRemove",
        "hooks.Setup",
        "hooks.SessionStart",
        "hooks.PreToolUse",
        "hooks.PostToolUse",
        "hooks.PreInvocation",
        "hooks.PostInvocation",
        "hooks.Stop",
        "hooks.CwdChanged",
    ])
}

fn all_schema_keys() -> Vec<String> {
    let schema = parity_schema_json();
    schema["settings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s["key"].as_str().map(str::to_string))
        .collect()
}

fn apply_layer(
    effective: &mut Value,
    layer: &Value,
    layer_name: &str,
    provenance: &mut BTreeMap<String, String>,
) {
    let concat_keys = concat_dedup_keys();
    apply_layer_rec(effective, layer, "", layer_name, &concat_keys, provenance);
}

fn apply_layer_rec(
    effective: &mut Value,
    layer: &Value,
    prefix: &str,
    layer_name: &str,
    concat_keys: &HashSet<&str>,
    provenance: &mut BTreeMap<String, String>,
) {
    let Some(layer_obj) = layer.as_object() else {
        return;
    };
    let Some(eff_obj) = effective.as_object_mut() else {
        return;
    };

    for (k, v) in layer_obj {
        let full_key = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };

        if full_key == "env" && v.is_object() {
            let entry = eff_obj.entry(k.clone()).or_insert_with(|| json!({}));
            if !entry.is_object() {
                *entry = json!({});
            }
            if let (Some(e_map), Some(l_map)) = (entry.as_object_mut(), v.as_object()) {
                for (ek, ev) in l_map {
                    if !ev.is_null() {
                        e_map.insert(ek.clone(), ev.clone());
                    }
                }
                if !l_map.is_empty() {
                    provenance.insert(full_key, layer_name.to_string());
                }
            }
            continue;
        }

        if concat_keys.contains(full_key.as_str()) && v.is_array() {
            let entry = eff_obj.entry(k.clone()).or_insert_with(|| json!([]));
            let mut merged = entry.as_array().cloned().unwrap_or_default();
            let incoming = v.as_array().cloned().unwrap_or_default();
            let mut changed = false;
            for item in incoming {
                if !merged.contains(&item) {
                    merged.push(item);
                    changed = true;
                }
            }
            *entry = Value::Array(merged);
            if changed || !v.as_array().is_none_or(Vec::is_empty) {
                provenance.insert(full_key, layer_name.to_string());
            }
            continue;
        }

        if v.is_object() && eff_obj.get(k).is_some_and(Value::is_object) {
            if let Some(target) = eff_obj.get_mut(k) {
                apply_layer_rec(target, v, &full_key, layer_name, concat_keys, provenance);
            }
        } else {
            eff_obj.insert(k.clone(), v.clone());
            provenance.insert(full_key, layer_name.to_string());
        }
    }
}

fn ensure_managed_guardrails(effective: &mut Value) {
    if let Some(deny) = effective
        .pointer_mut("/permissions/deny")
        .and_then(Value::as_array_mut)
    {
        for required in ["Read(**/.env)", "Read(**/.env.*)", "Bash(rm -rf /*)"] {
            let item = Value::String(required.to_string());
            if !deny.contains(&item) {
                deny.push(item);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_tier_precedence_and_concat_dedup_and_validation() {
        let dir = std::env::temp_dir().join(format!("vc-settings-test-{}", uuid::Uuid::new_v4()));
        let data_dir = dir.join("data");
        let project_dir = dir.join("repo");
        std::fs::create_dir_all(&data_dir).unwrap();
        std::fs::create_dir_all(&project_dir).unwrap();

        let store = SettingsStore::new(data_dir.clone(), json!({ "effort": "high" }));

        // Reject cleanupPeriodDays = 0
        let err = store
            .update_scope("global", None, None, &json!({ "cleanupPeriodDays": 0 }))
            .unwrap_err();
        assert!(err.to_string().contains("0"));

        // Global sets model, cleanupPeriodDays, env, permissions.allow
        store
            .update_scope(
                "global",
                None,
                None,
                &json!({
                    "model": "claude-haiku-4-5",
                    "cleanupPeriodDays": 45,
                    "env": { "FOO": "global", "BAR": "keep" },
                    "permissions.allow": ["Bash(cargo test *)", "Bash(git status)"]
                }),
            )
            .unwrap();

        // Project overrides model and FOO, adds another permission
        store
            .update_scope(
                "project",
                Some("proj_1"),
                Some(&project_dir),
                &json!({
                    "model": "claude-sonnet-4-6",
                    "env": { "FOO": "project" },
                    "permissions.allow": ["Bash(git status)", "Bash(npm test)"]
                }),
            )
            .unwrap();

        // Local overrides FOO again
        store
            .update_scope(
                "local",
                Some("proj_1"),
                Some(&project_dir),
                &json!({
                    "env": { "FOO": "local" }
                }),
            )
            .unwrap();

        // Managed overrides shieldMode
        std::fs::write(
            store.managed_path(),
            serde_json::to_string(&json!({ "shieldMode": "Guarded" })).unwrap(),
        )
        .unwrap();

        let res = store.resolve(Some("proj_1"), Some(&project_dir));
        assert_eq!(res.effective["model"], "claude-sonnet-4-6");
        assert_eq!(
            res.provenance.get("model").map(String::as_str),
            Some("project")
        );
        assert_eq!(res.effective["effort"], "high");
        assert_eq!(
            res.provenance.get("effort").map(String::as_str),
            Some("cli")
        );
        assert_eq!(res.effective["shieldMode"], "Guarded");
        assert_eq!(
            res.provenance.get("shieldMode").map(String::as_str),
            Some("managed")
        );
        assert_eq!(res.effective["cleanupPeriodDays"], 45);
        assert_eq!(res.effective["env"]["FOO"], "local");
        assert_eq!(res.effective["env"]["BAR"], "keep");

        // permissions.allow concatenated + deduped
        let allow: Vec<&str> = res.effective["permissions"]["allow"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            allow,
            vec!["Bash(cargo test *)", "Bash(git status)", "Bash(npm test)"]
        );

        // Reject invalid runSendMode and accept steer/queue
        assert!(
            store
                .update_scope("global", None, None, &json!({ "runSendMode": "invalid" }))
                .is_err()
        );
        let with_queue = store
            .update_scope("global", None, None, &json!({ "runSendMode": "queue" }))
            .unwrap();
        assert_eq!(with_queue.effective["runSendMode"], "queue");
        assert_eq!(
            with_queue.provenance.get("runSendMode").map(String::as_str),
            Some("global")
        );

        // RAM scaling check
        assert_eq!(ram_gb_to_build_cap(16.0), 2);
        assert_eq!(ram_gb_to_build_cap(32.0), 4);
        assert_eq!(ram_gb_to_build_cap(64.0), 6);
        assert_eq!(ram_gb_to_build_cap(128.0), 8);

        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod fleet_capacity_tests {
    use super::*;

    #[test]
    fn worker_estimate_reserves_resources_and_never_invents_missing_capacity() {
        let estimate = |cpu, total, available, busy| {
            SystemRamInfo {
                total_ram_gb: total,
                available_ram_gb: available,
                recommended_heavy_build_cap: 4,
                cpu_count: cpu,
            }
            .suggested_fleet_slots(busy)
        };
        assert_eq!(estimate(8, 16., 11., 0), Some(2));
        assert_eq!(estimate(8, 16., 11., 1), Some(1));
        assert_eq!(estimate(8, 16., 11., 9), Some(0));
        assert_eq!(estimate(2, 128., 50., 0), Some(1));
        assert_eq!(estimate(16, 128., 6., 0), Some(2));
        assert_eq!(estimate(16, 128., 1., 0), Some(0));
        assert_eq!(estimate(80, 512., 230., 0), Some(64));
        assert_eq!(estimate(80, 0., 0., 0), None);
    }
}
