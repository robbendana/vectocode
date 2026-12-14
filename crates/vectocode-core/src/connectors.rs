//! Encrypted Connectors Hub managing Workspace and Automation integrations:
//! `github`, `notion`, `slack`, `linear`, `web_search`, `webhooks`, `google_workspace`, `mcp_builtin`.
//!
//! All tokens and sensitive URLs are sealed strictly inside `SecretVault` internal encrypted storage
//! (never written to plaintext config files or returned in list responses). Live checks use fixed
//! official HTTPS endpoints with redirects disabled (`Policy::none()`) and short timeouts.

use crate::adapters::{is_test_adapter_mode, vectocode_api_url};
use crate::browser::is_blocked_web_fetch;
use crate::db::Db;
use crate::extensions::{get_mcp_config, global_mcp_path, save_mcp_config, scan_skills};
use crate::github;
use crate::settings::ResolvedSettings;
use crate::vault::SecretVault;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use url::Url;

const NOTION_API_BASE: &str = "https://api.notion.com";
const NOTION_VERSION: &str = "2022-06-28";
const SLACK_API_BASE: &str = "https://slack.com/api";
const LINEAR_GRAPHQL_URL: &str = "https://api.linear.app/graphql";
const BRAVE_SEARCH_URL: &str = "https://api.search.brave.com/res/v1/web/search";
const TAVILY_SEARCH_URL: &str = "https://api.tavily.com/search";
const EXA_SEARCH_URL: &str = "https://api.exa.ai/search";
const PERPLEXITY_SEARCH_URL: &str = "https://api.perplexity.ai/chat/completions";
const GOOGLE_USERINFO_URL: &str = "https://www.googleapis.com/oauth2/v1/userinfo";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorInfo {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub connected: bool,
    pub status: String,
    pub account: Option<String>,
    pub detail: String,
    pub inherited_from: Option<String>,
    pub auth_status: String,
    pub fields: Vec<ConnectorField>,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorField {
    pub key: String,
    pub label: String,
    pub secret: bool,
    pub placeholder: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectConnectorReq {
    #[serde(default)]
    pub fields: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectorTestResult {
    pub ok: bool,
    pub status: String,
    pub account: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredConnectorBlob {
    #[serde(default)]
    fields: HashMap<String, String>,
    account: Option<String>,
    #[serde(default)]
    last_status: String,
    #[serde(default)]
    detail: String,
}

#[derive(Clone, Copy)]
struct ServiceEndpoints<'a> {
    notion_base: &'a str,
    slack_base: &'a str,
    linear_url: &'a str,
    brave_url: &'a str,
    tavily_url: &'a str,
    exa_url: &'a str,
    perplexity_url: &'a str,
    google_userinfo_url: &'a str,
    allow_loopback_webhook: bool,
}

impl Default for ServiceEndpoints<'static> {
    fn default() -> Self {
        Self {
            notion_base: NOTION_API_BASE,
            slack_base: SLACK_API_BASE,
            linear_url: LINEAR_GRAPHQL_URL,
            brave_url: BRAVE_SEARCH_URL,
            tavily_url: TAVILY_SEARCH_URL,
            exa_url: EXA_SEARCH_URL,
            perplexity_url: PERPLEXITY_SEARCH_URL,
            google_userinfo_url: GOOGLE_USERINFO_URL,
            allow_loopback_webhook: false,
        }
    }
}

fn internal_vault_key(id: &str) -> Result<String, String> {
    let clean = match id.trim() {
        "github" => "connector_github",
        "notion" => "connector_notion",
        "slack" => "connector_slack",
        "linear" => "connector_linear",
        "web_search" => "connector_web_search",
        "webhooks" => "connector_webhooks",
        "google_workspace" => "connector_google_workspace",
        "mcp_builtin" => "connector_mcp_builtin",
        other => return Err(format!("Unknown connector '{other}'.")),
    };
    Ok(clean.to_string())
}

fn load_stored(vault: &SecretVault, id: &str) -> Option<StoredConnectorBlob> {
    let key = internal_vault_key(id).ok()?;
    let raw = vault.get_internal_secret(&key).ok().flatten()?;
    let blob: StoredConnectorBlob = serde_json::from_str(&raw).ok()?;
    for val in blob.fields.values() {
        if val.trim().chars().count() >= 6 {
            vault.masker().add_secret(val);
        }
    }
    Some(blob)
}

fn save_stored(vault: &SecretVault, id: &str, blob: &StoredConnectorBlob) -> Result<(), String> {
    let key = internal_vault_key(id)?;
    for val in blob.fields.values() {
        if val.trim().chars().count() >= 6 {
            vault.masker().add_secret(val);
        }
    }
    let body = serde_json::to_string(blob).map_err(|e| e.to_string())?;
    vault
        .set_internal_secret(&key, &body)
        .map_err(|e| format!("Failed to store connector credentials securely: {e}"))
}

fn fixed_http_client(timeout_secs: u64) -> Result<Client, String> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent("VectoCode")
        .build()
        .map_err(|e| format!("Failed to initialize HTTP client: {e}"))
}

fn validate_webhook_url(raw: &str, allow_loopback: bool) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Webhook URL is required.".into());
    }
    let parsed = Url::parse(trimmed).map_err(|_| "Webhook URL format is invalid.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Webhook URL must use http:// or https://.".into());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Webhook URL must not embed username/password credentials.".into());
    }
    let is_loopback_http = parsed
        .host_str()
        .is_some_and(|h| h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "[::1]");
    if is_loopback_http {
        if allow_loopback {
            return Ok(parsed.to_string());
        }
        return Err("Webhook URL cannot target localhost or internal addresses.".into());
    }
    if parsed.scheme() != "https" {
        return Err("External webhook URLs must use https://.".into());
    }
    if is_blocked_web_fetch(trimmed) {
        return Err("Webhook URL points to a blocked private or metadata network.".into());
    }
    Ok(parsed.to_string())
}

fn infer_search_provider(explicit: &str, api_key: &str) -> String {
    let p = explicit.trim().to_ascii_lowercase();
    if matches!(p.as_str(), "brave" | "tavily" | "exa" | "perplexity") {
        return p;
    }
    let k = api_key.trim();
    if k.starts_with("tvly-") {
        "tavily".to_string()
    } else if k.starts_with("pplx-") {
        "perplexity".to_string()
    } else {
        "brave".to_string()
    }
}

fn detect_google_workspace_tools(
    data_dir: &Path,
    project_root: Option<&Path>,
    resolved: &ResolvedSettings,
) -> Vec<String> {
    let mut found = Vec::new();
    let targets = [
        ("gdocs", "Google Docs"),
        ("gdrive", "Google Drive"),
        ("gmail", "Gmail"),
        ("gcalendar", "Google Calendar"),
        ("google-workspace", "Google Workspace"),
        ("google_workspace", "Google Workspace"),
    ];

    for skill in scan_skills(data_dir, project_root) {
        let hay = format!("{} {}", skill.name, skill.description).to_ascii_lowercase();
        for (needle, label) in targets {
            if hay.contains(needle) && !found.contains(&label.to_string()) {
                found.push(label.to_string());
            }
        }
    }

    let mcp = get_mcp_config(data_dir, project_root, resolved);
    for map_val in [&mcp.global["mcpServers"], &mcp.project["mcpServers"]] {
        if let Some(obj) = map_val.as_object() {
            for k in obj.keys() {
                let low = k.to_ascii_lowercase();
                for (needle, label) in targets {
                    if low.contains(needle) && !found.contains(&label.to_string()) {
                        found.push(label.to_string());
                    }
                }
            }
        }
    }
    for name in mcp
        .inherited
        .agy
        .iter()
        .chain(mcp.inherited.claude.iter())
        .chain(mcp.inherited.codex.iter())
    {
        let low = name.to_ascii_lowercase();
        for (needle, label) in targets {
            if low.contains(needle) && !found.contains(&label.to_string()) {
                found.push(label.to_string());
            }
        }
    }

    let home = crate::connector_grants::profile_home(data_dir);
    for dir in [
        home.join(".gemini").join("config").join("plugins"),
        home.join(".gemini").join("antigravity").join("plugins"),
        home.join(".config").join("gws"),
    ] {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                for (needle, label) in targets {
                    if name.contains(needle) && !found.contains(&label.to_string()) {
                        found.push(label.to_string());
                    }
                }
            }
        }
    }

    found
}

fn read_mcp_servers_map(path: &Path) -> Map<String, Value> {
    if !path.is_file() {
        return Map::new();
    }
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get("mcpServers").and_then(Value::as_object).cloned())
        .unwrap_or_default()
}

/// Registers VectoCode's built-in MCP tool server (`vectocode-tools`) into `<data_dir>/mcp_config.json`
/// while preserving any existing user-configured MCP servers.
pub fn builtin_registered(data_dir: &Path) -> bool {
    read_mcp_servers_map(&global_mcp_path(data_dir)).contains_key("vectocode-tools")
}

pub fn register_builtin_mcp(data_dir: &Path, api_base_url: &str) -> Result<Value, String> {
    let base = api_base_url.trim().trim_end_matches('/');
    let effective_base = if base.is_empty() {
        vectocode_api_url()
    } else {
        base.to_string()
    };
    let parsed = Url::parse(&effective_base)
        .map_err(|_| "Built-in MCP API URL is not a valid URL.".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Built-in MCP API URL must use http:// or https://.".into());
    }

    let mcp_url = format!("{}/api/mcp/builtin", effective_base.trim_end_matches('/'));
    let cfg_path = global_mcp_path(data_dir);
    let mut servers = read_mcp_servers_map(&cfg_path);
    servers.insert(
        "vectocode-tools".to_string(),
        json!({
            "type": "http",
            "transport": "http",
            "url": mcp_url,
            "description": "VectoCode built-in Browser, Computer Use, Vault Login, and Connectors MCP server"
        }),
    );

    save_mcp_config(data_dir, "global", None, Value::Object(servers))?;

    Ok(json!({
        "registered": true,
        "server": "vectocode-tools",
        "url": mcp_url,
        "path": cfg_path.to_string_lossy().replace('\\', "/"),
    }))
}

fn detect_inherited_cli_sources(
    data_dir: &Path,
    project_root: Option<&Path>,
    resolved: &ResolvedSettings,
) -> HashMap<&'static str, String> {
    let mut found: HashMap<&'static str, String> = HashMap::new();
    let home = crate::connector_grants::profile_home(data_dir);
    let patterns: [(&str, &[&str]); 5] = [
        ("notion", &["notion"]),
        ("slack", &["slack"]),
        ("linear", &["linear"]),
        (
            "google_workspace",
            &[
                "gdocs",
                "gdrive",
                "gmail",
                "gsheets",
                "gslides",
                "gcalendar",
                "google-workspace",
                "google_workspace",
            ],
        ),
        ("github", &["github"]),
    ];
    let mut record = |provider: &str, name: &str| {
        let low = name.to_ascii_lowercase();
        for (connector_id, needles) in patterns {
            if needles.iter().any(|n| low.contains(n)) {
                found
                    .entry(connector_id)
                    .or_insert_with(|| provider.to_string());
            }
        }
    };

    let mcp = get_mcp_config(data_dir, project_root, resolved);
    for name in &mcp.inherited.agy {
        record("agy", name);
    }
    for name in &mcp.inherited.claude {
        record("claude", name);
    }
    for name in &mcp.inherited.codex {
        record("codex", name);
    }
    for (provider, rel) in [
        ("agy", ".gemini/config/plugins"),
        ("agy", ".gemini/antigravity/plugins"),
        ("claude", ".claude/plugins"),
    ] {
        if let Ok(rd) = std::fs::read_dir(home.join(rel)) {
            for entry in rd.flatten() {
                if let Some(name) = entry.file_name().to_str() {
                    record(provider, name);
                }
            }
        }
    }
    found
}

/// Lists all 8 connectors in the Connectors Hub without ever returning plaintext secrets.
pub fn list_connectors(
    db: &Db,
    vault: &SecretVault,
    data_dir: &Path,
    project_root: Option<&Path>,
    resolved: &ResolvedSettings,
) -> Vec<ConnectorInfo> {
    let inherited_map = detect_inherited_cli_sources(data_dir, project_root, resolved);
    let gh = github::status(db, vault);
    let gh_state = gh["state"].as_str().unwrap_or("not_set_up");
    let gh_connected = gh_state == "connected";
    let gh_login = gh["login"].as_str().map(str::to_string);
    let gh_repos = gh["repos"].as_i64().unwrap_or(0);
    let gh_detail = match gh_state {
        "connected" => format!(
            "Signed in as {} ({} repo(s) synced)",
            gh_login.as_deref().unwrap_or("GitHub user"),
            gh_repos
        ),
        "needs_sign_in" => "GitHub App created; finish signing in under Settings -> GitHub.".into(),
        _ => "One-click private GitHub App connection under Settings -> GitHub.".into(),
    };

    let notion_blob = load_stored(vault, "notion");
    let slack_blob = load_stored(vault, "slack");
    let linear_blob = load_stored(vault, "linear");
    let search_blob = load_stored(vault, "web_search");
    let webhook_blob = load_stored(vault, "webhooks");
    let gws_blob = load_stored(vault, "google_workspace");
    let gws_local = detect_google_workspace_tools(data_dir, project_root, resolved);

    let mcp_cfg = get_mcp_config(data_dir, project_root, resolved);
    let mcp_entry = mcp_cfg.global["mcpServers"].get("vectocode-tools");
    let mcp_connected = mcp_entry.is_some();
    let mcp_url = mcp_entry
        .and_then(|v| v.get("url"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let blob_state = |blob: Option<StoredConnectorBlob>, default_detail: &str| {
        if let Some(b) = blob {
            let status = if b.last_status.is_empty() {
                "connected".to_string()
            } else {
                b.last_status
            };
            let connected = status == "connected";
            let detail = if b.detail.is_empty() {
                default_detail.to_string()
            } else {
                b.detail
            };
            (connected, status, b.account, detail)
        } else {
            (
                false,
                "disconnected".to_string(),
                None,
                default_detail.to_string(),
            )
        }
    };

    let (notion_ok, notion_status, notion_acc, notion_detail) = blob_state(
        notion_blob,
        "Connect an integration token to search Notion pages and databases.",
    );
    let (slack_ok, slack_status, slack_acc, slack_detail) = blob_state(
        slack_blob,
        "Connect a Slack bot token to list channels and post updates.",
    );
    let (linear_ok, linear_status, linear_acc, linear_detail) = blob_state(
        linear_blob,
        "Connect a Linear API key to read and create Linear issues.",
    );
    let (search_ok, search_status, search_acc, search_detail) = blob_state(
        search_blob,
        "Connect Brave, Tavily, Exa, or Perplexity for live web search.",
    );
    let (hook_ok, hook_status, hook_acc, hook_detail) = blob_state(
        webhook_blob,
        "Trigger n8n, Zapier, Make, or custom HTTPS webhooks.",
    );

    let (gws_ok, gws_status, gws_acc, gws_detail) = if let Some(b) = gws_blob {
        let status = if b.last_status.is_empty() {
            "connected".to_string()
        } else {
            b.last_status
        };
        (
            status == "connected",
            status,
            b.account,
            if b.detail.is_empty() {
                "Google Workspace OAuth token sealed in Vault.".into()
            } else {
                b.detail
            },
        )
    } else if !gws_local.is_empty() {
        (
            true,
            "connected".to_string(),
            Some(gws_local.join(", ")),
            format!(
                "Detected local Google Workspace tools: {}.",
                gws_local.join(", ")
            ),
        )
    } else {
        (
            false,
            "disconnected".to_string(),
            None,
            "Install Google Workspace skills/MCP or connect an OAuth token.".into(),
        )
    };

    let auth_state = |connected: bool, inherited: &Option<String>, status: &str| -> String {
        if connected {
            if inherited.is_some() {
                "inherited_cli".into()
            } else {
                "signed_in".into()
            }
        } else if inherited.is_some() {
            "inherited_cli".into()
        } else if status == "needs_sign_in" {
            "needs_sign_in".into()
        } else {
            "disconnected".into()
        }
    };
    let gh_inh = (!gh_connected)
        .then(|| inherited_map.get("github").cloned())
        .flatten();
    let notion_inh = (!notion_ok)
        .then(|| inherited_map.get("notion").cloned())
        .flatten();
    let slack_inh = (!slack_ok)
        .then(|| inherited_map.get("slack").cloned())
        .flatten();
    let linear_inh = (!linear_ok)
        .then(|| inherited_map.get("linear").cloned())
        .flatten();
    let gws_inh = inherited_map.get("google_workspace").cloned();

    vec![
        ConnectorInfo {
            id: "github".into(),
            name: "GitHub".into(),
            category: "Workspace".into(),
            description:
                "Connect repositories, branches, and pull requests via VectoCode's GitHub App."
                    .into(),
            connected: gh_connected,
            status: gh_state.into(),
            account: gh_login,
            detail: gh_detail,
            auth_status: auth_state(gh_connected, &gh_inh, gh_state),
            inherited_from: gh_inh,
            fields: Vec::new(),
            actions: vec!["status".into(), "list_repos".into()],
        },
        ConnectorInfo {
            id: "notion".into(),
            name: "Notion".into(),
            category: "Workspace".into(),
            description: "Search pages and databases in your Notion workspace.".into(),
            connected: notion_ok,
            status: notion_status.clone(),
            account: notion_acc,
            detail: notion_detail,
            auth_status: auth_state(notion_ok, &notion_inh, &notion_status),
            inherited_from: notion_inh,
            fields: vec![ConnectorField {
                key: "token".into(),
                label: "Integration token".into(),
                secret: true,
                placeholder: "ntn_... or secret_...".into(),
            }],
            actions: vec!["search".into()],
        },
        ConnectorInfo {
            id: "slack".into(),
            name: "Slack".into(),
            category: "Workspace".into(),
            description: "List channels and post updates to your Slack workspace.".into(),
            connected: slack_ok,
            status: slack_status.clone(),
            account: slack_acc,
            detail: slack_detail,
            auth_status: auth_state(slack_ok, &slack_inh, &slack_status),
            inherited_from: slack_inh,
            fields: vec![ConnectorField {
                key: "token".into(),
                label: "Bot token".into(),
                secret: true,
                placeholder: "xoxb-...".into(),
            }],
            actions: vec!["list_channels".into(), "post_message".into()],
        },
        ConnectorInfo {
            id: "linear".into(),
            name: "Linear".into(),
            category: "Workspace".into(),
            description:
                "Inspect your Linear workspace, list issues, and create issues via GraphQL.".into(),
            connected: linear_ok,
            status: linear_status.clone(),
            account: linear_acc,
            detail: linear_detail,
            auth_status: auth_state(linear_ok, &linear_inh, &linear_status),
            inherited_from: linear_inh,
            fields: vec![ConnectorField {
                key: "apiKey".into(),
                label: "API key".into(),
                secret: true,
                placeholder: "lin_api_...".into(),
            }],
            actions: vec!["viewer".into(), "list_issues".into(), "create_issue".into()],
        },
        ConnectorInfo {
            id: "web_search".into(),
            name: "Web Search".into(),
            category: "Automation".into(),
            description: "Live web search powered by Brave, Tavily, Exa, or Perplexity.".into(),
            connected: search_ok,
            status: search_status.clone(),
            account: search_acc,
            detail: search_detail,
            auth_status: auth_state(search_ok, &None, &search_status),
            inherited_from: None,
            fields: vec![
                ConnectorField {
                    key: "provider".into(),
                    label: "Provider (brave, tavily, exa, or perplexity)".into(),
                    secret: false,
                    placeholder: "brave".into(),
                },
                ConnectorField {
                    key: "apiKey".into(),
                    label: "Search API key".into(),
                    secret: true,
                    placeholder: "BSA... / tvly-... / pplx-...".into(),
                },
            ],
            actions: vec!["search".into()],
        },
        ConnectorInfo {
            id: "webhooks".into(),
            name: "Webhooks (n8n / Zapier / Make)".into(),
            category: "Automation".into(),
            description: "Trigger n8n, Zapier, Make, or custom HTTPS webhook automations.".into(),
            connected: hook_ok,
            status: hook_status.clone(),
            account: hook_acc,
            detail: hook_detail,
            auth_status: auth_state(hook_ok, &None, &hook_status),
            inherited_from: None,
            fields: vec![
                ConnectorField {
                    key: "label".into(),
                    label: "Workflow label".into(),
                    secret: false,
                    placeholder: "Deploy workflow".into(),
                },
                ConnectorField {
                    key: "url".into(),
                    label: "Webhook URL".into(),
                    secret: true,
                    placeholder: "https://hooks.zapier.com/...".into(),
                },
                ConnectorField {
                    key: "secretHeader".into(),
                    label: "Optional auth header value".into(),
                    secret: true,
                    placeholder: "Bearer ... (optional)".into(),
                },
            ],
            actions: vec!["trigger".into()],
        },
        ConnectorInfo {
            id: "google_workspace".into(),
            name: "Google Workspace".into(),
            category: "Workspace".into(),
            description:
                "Docs, Drive, Gmail, and Calendar integration via local skills or OAuth token."
                    .into(),
            connected: gws_ok,
            status: gws_status.clone(),
            account: gws_acc,
            detail: gws_detail,
            auth_status: auth_state(gws_ok, &gws_inh, &gws_status),
            inherited_from: gws_inh,
            fields: vec![ConnectorField {
                key: "accessToken".into(),
                label: "OAuth access token (optional)".into(),
                secret: true,
                placeholder: "ya29....".into(),
            }],
            actions: vec!["status".into(), "userinfo".into()],
        },
        ConnectorInfo {
            id: "mcp_builtin".into(),
            name: "VectoCode Built-in MCP".into(),
            category: "Automation".into(),
            description:
                "Expose Browser, Computer Use, Vault autofill, and Connectors to AI models.".into(),
            connected: mcp_connected,
            status: if mcp_connected {
                "connected"
            } else {
                "disconnected"
            }
            .into(),
            account: mcp_url,
            detail: if mcp_connected {
                "Registered as 'vectocode-tools' in global mcp_config.json.".into()
            } else {
                "One-click registration writes 'vectocode-tools' into global mcp_config.json."
                    .into()
            },
            auth_status: if mcp_connected {
                "configured"
            } else {
                "disconnected"
            }
            .into(),
            inherited_from: None,
            fields: vec![ConnectorField {
                key: "apiUrl".into(),
                label: "VectoCode API URL (optional)".into(),
                secret: false,
                placeholder: "http://127.0.0.1:43127".into(),
            }],
            actions: vec!["status".into()],
        },
    ]
}

/// Validates, seals credentials inside `SecretVault`, and verifies a connector live.
pub async fn connect_connector(
    db: &Db,
    vault: &SecretVault,
    data_dir: &Path,
    api_base_url: &str,
    id: &str,
    req: ConnectConnectorReq,
) -> Result<ConnectorTestResult, String> {
    connect_connector_with_endpoints(
        db,
        vault,
        data_dir,
        api_base_url,
        id,
        req,
        ServiceEndpoints::default(),
    )
    .await
}

async fn connect_connector_with_endpoints(
    db: &Db,
    vault: &SecretVault,
    data_dir: &Path,
    api_base_url: &str,
    id: &str,
    req: ConnectConnectorReq,
    ep: ServiceEndpoints<'_>,
) -> Result<ConnectorTestResult, String> {
    let cid = id.trim();
    match cid {
        "github" => {
            return Err(
                "Connect GitHub using the one-click GitHub App flow in Settings -> GitHub.".into(),
            );
        }
        "mcp_builtin" => {
            let override_url = req
                .fields
                .get("apiUrl")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(api_base_url);
            let reg = register_builtin_mcp(data_dir, override_url)?;
            let url = reg["url"].as_str().map(str::to_string);
            return Ok(ConnectorTestResult {
                ok: true,
                status: "connected".into(),
                account: url,
                detail: "Registered 'vectocode-tools' in global mcp_config.json.".into(),
            });
        }
        "notion" => {
            let tok = req.fields.get("token").map(|s| s.trim()).unwrap_or("");
            if tok.is_empty() {
                return Err("Notion integration token is required.".into());
            }
            let mut fields = HashMap::new();
            fields.insert("token".into(), tok.to_string());
            save_stored(
                vault,
                cid,
                &StoredConnectorBlob {
                    fields,
                    ..Default::default()
                },
            )?;
        }
        "slack" => {
            let tok = req.fields.get("token").map(|s| s.trim()).unwrap_or("");
            if tok.is_empty() {
                return Err("Slack bot token is required.".into());
            }
            let mut fields = HashMap::new();
            fields.insert("token".into(), tok.to_string());
            save_stored(
                vault,
                cid,
                &StoredConnectorBlob {
                    fields,
                    ..Default::default()
                },
            )?;
        }
        "linear" => {
            let key = req.fields.get("apiKey").map(|s| s.trim()).unwrap_or("");
            if key.is_empty() {
                return Err("Linear API key is required.".into());
            }
            let mut fields = HashMap::new();
            fields.insert("apiKey".into(), key.to_string());
            save_stored(
                vault,
                cid,
                &StoredConnectorBlob {
                    fields,
                    ..Default::default()
                },
            )?;
        }
        "web_search" => {
            let key = req.fields.get("apiKey").map(|s| s.trim()).unwrap_or("");
            if key.is_empty() {
                return Err("Web Search API key is required.".into());
            }
            let explicit_prov = req.fields.get("provider").map(|s| s.as_str()).unwrap_or("");
            let provider = infer_search_provider(explicit_prov, key);
            let mut fields = HashMap::new();
            fields.insert("provider".into(), provider);
            fields.insert("apiKey".into(), key.to_string());
            save_stored(
                vault,
                cid,
                &StoredConnectorBlob {
                    fields,
                    ..Default::default()
                },
            )?;
        }
        "webhooks" => {
            let raw_url = req.fields.get("url").map(|s| s.trim()).unwrap_or("");
            let clean_url = validate_webhook_url(raw_url, ep.allow_loopback_webhook)?;
            let mut fields = HashMap::new();
            fields.insert("url".into(), clean_url);
            if let Some(label) = req
                .fields
                .get("label")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                fields.insert("label".into(), label.to_string());
            }
            if let Some(sec) = req
                .fields
                .get("secretHeader")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
            {
                fields.insert("secretHeader".into(), sec.to_string());
            }
            save_stored(
                vault,
                cid,
                &StoredConnectorBlob {
                    fields,
                    ..Default::default()
                },
            )?;
        }
        "google_workspace" => {
            let tok = req
                .fields
                .get("accessToken")
                .map(|s| s.trim())
                .unwrap_or("");
            if tok.is_empty() {
                return Err("Provide a Google Workspace OAuth access token to store.".into());
            }
            let mut fields = HashMap::new();
            fields.insert("accessToken".into(), tok.to_string());
            save_stored(
                vault,
                cid,
                &StoredConnectorBlob {
                    fields,
                    ..Default::default()
                },
            )?;
        }
        other => return Err(format!("Unknown connector '{other}'.")),
    }

    test_connector_with_endpoints(db, vault, data_dir, cid, ep).await
}

/// Runs a fixed-URL, zero-redirect live check against a configured connector.
pub async fn test_connector(
    db: &Db,
    vault: &SecretVault,
    data_dir: &Path,
    id: &str,
) -> Result<ConnectorTestResult, String> {
    test_connector_with_endpoints(db, vault, data_dir, id, ServiceEndpoints::default()).await
}

async fn test_connector_with_endpoints(
    db: &Db,
    vault: &SecretVault,
    data_dir: &Path,
    id: &str,
    ep: ServiceEndpoints<'_>,
) -> Result<ConnectorTestResult, String> {
    let cid = id.trim();
    match cid {
        "github" => {
            let gh = github::status(db, vault);
            let st = gh["state"].as_str().unwrap_or("not_set_up");
            let login = gh["login"].as_str().map(str::to_string);
            let ok = st == "connected";
            return Ok(ConnectorTestResult {
                ok,
                status: st.to_string(),
                account: login.clone(),
                detail: if ok {
                    format!(
                        "Connected to GitHub as {}.",
                        login.as_deref().unwrap_or("user")
                    )
                } else {
                    "GitHub is not connected yet.".into()
                },
            });
        }
        "mcp_builtin" => {
            let servers = read_mcp_servers_map(&global_mcp_path(data_dir));
            let entry = servers.get("vectocode-tools");
            let url = entry
                .and_then(|v| v.get("url"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let ok = entry.is_some();
            return Ok(ConnectorTestResult {
                ok,
                status: if ok { "connected" } else { "disconnected" }.into(),
                account: url,
                detail: if ok {
                    "Built-in MCP server 'vectocode-tools' is registered in global mcp_config.json."
                        .into()
                } else {
                    "Built-in MCP server is not registered yet.".into()
                },
            });
        }
        _ => {}
    }

    let Some(mut blob) = load_stored(vault, cid) else {
        if cid == "google_workspace" {
            let resolved = crate::settings::SettingsStore::new(data_dir.to_path_buf(), json!({}))
                .resolve(None, None);
            let local = detect_google_workspace_tools(data_dir, None, &resolved);
            if !local.is_empty() {
                return Ok(ConnectorTestResult {
                    ok: true,
                    status: "connected".into(),
                    account: Some(local.join(", ")),
                    detail: format!(
                        "Detected local Google Workspace tools: {}.",
                        local.join(", ")
                    ),
                });
            }
        }
        return Err(format!("Connector '{cid}' is not configured yet."));
    };

    let result = if is_test_adapter_mode() {
        match cid {
            "notion" => ConnectorTestResult {
                ok: true,
                status: "connected".into(),
                account: Some("Demo Notion Workspace".into()),
                detail: "Notion integration token verified.".into(),
            },
            "slack" => ConnectorTestResult {
                ok: true,
                status: "connected".into(),
                account: Some("Demo Slack Team".into()),
                detail: "Slack bot token verified.".into(),
            },
            "linear" => ConnectorTestResult {
                ok: true,
                status: "connected".into(),
                account: Some("Demo Linear User".into()),
                detail: "Linear API key verified.".into(),
            },
            "web_search" => {
                let prov = blob
                    .fields
                    .get("provider")
                    .cloned()
                    .unwrap_or_else(|| "brave".into());
                ConnectorTestResult {
                    ok: true,
                    status: "connected".into(),
                    account: Some(prov.clone()),
                    detail: format!("Web Search ({prov}) API key verified."),
                }
            }
            "webhooks" => {
                let label = blob
                    .fields
                    .get("label")
                    .cloned()
                    .unwrap_or_else(|| "Webhook endpoint".into());
                ConnectorTestResult {
                    ok: true,
                    status: "connected".into(),
                    account: Some(label),
                    detail: "Webhook target validated.".into(),
                }
            }
            "google_workspace" => ConnectorTestResult {
                ok: true,
                status: "connected".into(),
                account: Some("Google Workspace User".into()),
                detail: "Google Workspace token verified.".into(),
            },
            _ => return Err(format!("Unknown connector '{cid}'.")),
        }
    } else {
        let client = fixed_http_client(8)?;
        match cid {
            "notion" => test_notion(&client, &blob, ep.notion_base).await,
            "slack" => test_slack(&client, &blob, ep.slack_base).await,
            "linear" => test_linear(&client, &blob, ep.linear_url).await,
            "web_search" => test_web_search(&client, &blob, ep).await,
            "webhooks" => test_webhook(&client, &blob, ep.allow_loopback_webhook).await,
            "google_workspace" => {
                test_google_workspace(&client, &blob, ep.google_userinfo_url).await
            }
            _ => return Err(format!("Unknown connector '{cid}'.")),
        }
    };

    blob.last_status = result.status.clone();
    blob.account = result.account.clone();
    blob.detail = result.detail.clone();
    save_stored(vault, cid, &blob)?;
    Ok(result)
}

/// Removes a connector's encrypted secrets from `SecretVault` (or removes `vectocode-tools` from MCP config).
pub fn disconnect_connector(
    vault: &SecretVault,
    data_dir: &Path,
    id: &str,
) -> Result<bool, String> {
    match id.trim() {
        "github" => {
            let a = vault
                .delete_internal_secret("github_app_credentials")
                .unwrap_or(false);
            let b = vault
                .delete_internal_secret("github_user_session")
                .unwrap_or(false);
            Ok(a || b)
        }
        "mcp_builtin" => {
            let cfg_path = global_mcp_path(data_dir);
            let mut servers = read_mcp_servers_map(&cfg_path);
            let removed = servers.remove("vectocode-tools").is_some();
            if removed {
                save_mcp_config(data_dir, "global", None, Value::Object(servers))?;
            }
            let _ = vault.delete_internal_secret("connector_mcp_builtin");
            Ok(removed)
        }
        other => {
            let key = internal_vault_key(other)?;
            vault
                .delete_internal_secret(&key)
                .map_err(|e| format!("Failed to disconnect '{other}': {e}"))
        }
    }
}

/// Executes a live action for a connected service using fixed HTTPS endpoints (no redirects).
pub async fn run_connector_action(
    db: &Db,
    vault: &SecretVault,
    id: &str,
    action: &str,
    params: Value,
) -> Result<Value, String> {
    run_connector_action_with_endpoints(db, vault, id, action, params, ServiceEndpoints::default())
        .await
}

async fn run_connector_action_with_endpoints(
    db: &Db,
    vault: &SecretVault,
    id: &str,
    action: &str,
    params: Value,
    ep: ServiceEndpoints<'_>,
) -> Result<Value, String> {
    let cid = id.trim();
    let act = action.trim();
    if act.is_empty() {
        return Err("Connector action name is required.".into());
    }

    if cid == "github" {
        return match act {
            "status" => Ok(github::status(db, vault)),
            "list_repos" => {
                let q = params["query"].as_str().unwrap_or("");
                Ok(
                    json!({ "connector": "github", "action": "list_repos", "repos": github::list_repos(db, q) }),
                )
            }
            _ => Err(format!("Unsupported GitHub connector action '{act}'.")),
        };
    }

    let blob = load_stored(vault, cid)
        .ok_or_else(|| format!("Connector '{cid}' is not connected yet."))?;

    if is_test_adapter_mode() {
        return Ok(json!({
            "connector": cid,
            "action": act,
            "ok": true,
            "simulated": true,
            "params": params
        }));
    }

    let client = fixed_http_client(15)?;
    match cid {
        "notion" => run_notion_action(&client, &blob, act, &params, ep.notion_base).await,
        "slack" => run_slack_action(&client, &blob, act, &params, ep.slack_base).await,
        "linear" => run_linear_action(&client, &blob, act, &params, ep.linear_url).await,
        "web_search" => run_web_search_action(&client, &blob, act, &params, ep).await,
        "webhooks" => {
            run_webhook_action(&client, &blob, act, &params, ep.allow_loopback_webhook).await
        }
        "google_workspace" => {
            run_google_workspace_action(&client, &blob, act, ep.google_userinfo_url).await
        }
        _ => Err(format!("Unsupported connector '{cid}' for action '{act}'.")),
    }
}

async fn test_notion(
    client: &Client,
    blob: &StoredConnectorBlob,
    base: &str,
) -> ConnectorTestResult {
    let tok = blob.fields.get("token").map(String::as_str).unwrap_or("");
    let url = format!("{}/v1/users/me", base.trim_end_matches('/'));
    match client
        .get(&url)
        .bearer_auth(tok)
        .header("Notion-Version", NOTION_VERSION)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            let acc = v["bot"]["owner"]["user"]["name"]
                .as_str()
                .or_else(|| v["name"].as_str())
                .map(str::to_string);
            ConnectorTestResult {
                ok: true,
                status: "connected".into(),
                account: acc,
                detail: "Notion API accepted this token.".into(),
            }
        }
        Ok(resp) => {
            let code = resp.status().as_u16();
            ConnectorTestResult {
                ok: false,
                status: "error".into(),
                account: None,
                detail: if code == 401 || code == 403 {
                    "Notion rejected this token (unauthorized).".into()
                } else {
                    format!("Notion returned HTTP {code}.")
                },
            }
        }
        Err(_) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: None,
            detail: "Could not reach Notion right now.".into(),
        },
    }
}

async fn test_slack(
    client: &Client,
    blob: &StoredConnectorBlob,
    base: &str,
) -> ConnectorTestResult {
    let tok = blob.fields.get("token").map(String::as_str).unwrap_or("");
    let url = format!("{}/auth.test", base.trim_end_matches('/'));
    match client.post(&url).bearer_auth(tok).send().await {
        Ok(resp) if resp.status().is_success() => {
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if v["ok"].as_bool() == Some(true) {
                let team = v["team"].as_str().unwrap_or("");
                let user = v["user"].as_str().unwrap_or("");
                let acc = match (team.is_empty(), user.is_empty()) {
                    (false, false) => Some(format!("{team} ({user})")),
                    (false, true) => Some(team.to_string()),
                    (true, false) => Some(user.to_string()),
                    _ => None,
                };
                ConnectorTestResult {
                    ok: true,
                    status: "connected".into(),
                    account: acc,
                    detail: "Slack bot token verified.".into(),
                }
            } else {
                let err = v["error"].as_str().unwrap_or("invalid_auth");
                ConnectorTestResult {
                    ok: false,
                    status: "error".into(),
                    account: None,
                    detail: format!("Slack rejected this token ({err})."),
                }
            }
        }
        Ok(resp) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: None,
            detail: format!("Slack returned HTTP {}.", resp.status().as_u16()),
        },
        Err(_) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: None,
            detail: "Could not reach Slack right now.".into(),
        },
    }
}

fn linear_auth_value(key: &str) -> String {
    let k = key.trim();
    if k.starts_with("lin_api_") || k.starts_with("Bearer ") {
        k.to_string()
    } else {
        format!("Bearer {k}")
    }
}

async fn test_linear(
    client: &Client,
    blob: &StoredConnectorBlob,
    url: &str,
) -> ConnectorTestResult {
    let key = blob.fields.get("apiKey").map(String::as_str).unwrap_or("");
    match client
        .post(url)
        .header("Authorization", linear_auth_value(key))
        .json(&json!({ "query": "query { viewer { id name email } }" }))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if let Some(id) = v["data"]["viewer"]["id"].as_str().filter(|s| !s.is_empty()) {
                let _ = id;
                let acc = v["data"]["viewer"]["name"]
                    .as_str()
                    .or_else(|| v["data"]["viewer"]["email"].as_str())
                    .map(str::to_string);
                ConnectorTestResult {
                    ok: true,
                    status: "connected".into(),
                    account: acc,
                    detail: "Linear GraphQL API verified.".into(),
                }
            } else {
                ConnectorTestResult {
                    ok: false,
                    status: "error".into(),
                    account: None,
                    detail: "Linear returned an authentication error.".into(),
                }
            }
        }
        Ok(resp) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: None,
            detail: format!("Linear returned HTTP {}.", resp.status().as_u16()),
        },
        Err(_) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: None,
            detail: "Could not reach Linear right now.".into(),
        },
    }
}

async fn test_web_search(
    client: &Client,
    blob: &StoredConnectorBlob,
    ep: ServiceEndpoints<'_>,
) -> ConnectorTestResult {
    let prov = blob
        .fields
        .get("provider")
        .map(String::as_str)
        .unwrap_or("brave");
    let key = blob.fields.get("apiKey").map(String::as_str).unwrap_or("");
    let resp = match prov {
        "tavily" => {
            client
                .post(ep.tavily_url)
                .json(&json!({ "api_key": key, "query": "vectocode", "max_results": 1 }))
                .send()
                .await
        }
        "exa" => {
            client
                .post(ep.exa_url)
                .header("x-api-key", key)
                .json(&json!({ "query": "vectocode", "numResults": 1 }))
                .send()
                .await
        }
        "perplexity" => {
            client
                .post(ep.perplexity_url)
                .bearer_auth(key)
                .json(&json!({
                    "model": "sonar",
                    "max_tokens": 1,
                    "messages": [{ "role": "user", "content": "ping" }]
                }))
                .send()
                .await
        }
        _ => {
            client
                .get(ep.brave_url)
                .query(&[("q", "vectocode"), ("count", "1")])
                .header("X-Subscription-Token", key)
                .header("Accept", "application/json")
                .send()
                .await
        }
    };

    match resp {
        Ok(r) if r.status().is_success() => ConnectorTestResult {
            ok: true,
            status: "connected".into(),
            account: Some(prov.to_string()),
            detail: format!("Web Search ({prov}) accepted this API key."),
        },
        Ok(r) => {
            let code = r.status().as_u16();
            ConnectorTestResult {
                ok: false,
                status: "error".into(),
                account: Some(prov.to_string()),
                detail: if code == 401 || code == 403 {
                    format!("Web Search ({prov}) rejected this API key ({code}).")
                } else {
                    format!("Web Search ({prov}) returned HTTP {code}.")
                },
            }
        }
        Err(_) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: Some(prov.to_string()),
            detail: format!("Could not reach {prov} search right now."),
        },
    }
}

async fn test_webhook(
    client: &Client,
    blob: &StoredConnectorBlob,
    allow_loopback: bool,
) -> ConnectorTestResult {
    let raw_url = blob.fields.get("url").map(String::as_str).unwrap_or("");
    let label = blob
        .fields
        .get("label")
        .cloned()
        .unwrap_or_else(|| "Webhook endpoint".into());
    let clean_url = match validate_webhook_url(raw_url, allow_loopback) {
        Ok(u) => u,
        Err(e) => {
            return ConnectorTestResult {
                ok: false,
                status: "error".into(),
                account: Some(label),
                detail: e,
            };
        }
    };
    let mut req = client
        .post(&clean_url)
        .json(&json!({ "event": "vectocode.test", "test": true }));
    if let Some(sec) = blob
        .fields
        .get("secretHeader")
        .map(String::as_str)
        .filter(|s| !s.is_empty())
    {
        req = req
            .header("Authorization", sec)
            .header("X-Webhook-Secret", sec);
    }
    match req.send().await {
        Ok(r) if r.status().is_success() => ConnectorTestResult {
            ok: true,
            status: "connected".into(),
            account: Some(label),
            detail: format!(
                "Webhook endpoint answered with HTTP {}.",
                r.status().as_u16()
            ),
        },
        Ok(r) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: Some(label),
            detail: format!("Webhook returned HTTP {}.", r.status().as_u16()),
        },
        Err(_) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: Some(label),
            detail: "Could not reach the webhook endpoint.".into(),
        },
    }
}

async fn test_google_workspace(
    client: &Client,
    blob: &StoredConnectorBlob,
    userinfo_url: &str,
) -> ConnectorTestResult {
    let tok = blob
        .fields
        .get("accessToken")
        .map(String::as_str)
        .unwrap_or("");
    match client.get(userinfo_url).bearer_auth(tok).send().await {
        Ok(r) if r.status().is_success() => {
            let v: Value = r.json().await.unwrap_or(Value::Null);
            let email = v["email"].as_str().map(str::to_string);
            ConnectorTestResult {
                ok: true,
                status: "connected".into(),
                account: email,
                detail: "Google Workspace OAuth token verified.".into(),
            }
        }
        Ok(r) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: None,
            detail: format!("Google Workspace returned HTTP {}.", r.status().as_u16()),
        },
        Err(_) => ConnectorTestResult {
            ok: false,
            status: "error".into(),
            account: None,
            detail: "Could not reach Google Workspace right now.".into(),
        },
    }
}

async fn run_notion_action(
    client: &Client,
    blob: &StoredConnectorBlob,
    action: &str,
    params: &Value,
    base: &str,
) -> Result<Value, String> {
    if action != "search" {
        return Err(format!("Unsupported Notion action '{action}'."));
    }
    let tok = blob.fields.get("token").map(String::as_str).unwrap_or("");
    let url = format!("{}/v1/search", base.trim_end_matches('/'));
    let limit = params["limit"].as_u64().unwrap_or(10).clamp(1, 50);
    let mut body = json!({
        "query": params["query"].as_str().unwrap_or(""),
        "page_size": limit
    });
    if let Some(filter) = params.get("filter").filter(|v| v.is_object()) {
        body["filter"] = filter.clone();
    }
    let resp = client
        .post(&url)
        .bearer_auth(tok)
        .header("Notion-Version", NOTION_VERSION)
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Notion search request failed: {e}"))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(format!(
            "Notion returned HTTP {code}: {}",
            v["message"].as_str().unwrap_or("request failed")
        ));
    }
    Ok(json!({
        "connector": "notion",
        "action": "search",
        "results": v["results"],
        "hasMore": v["has_more"]
    }))
}

async fn run_slack_action(
    client: &Client,
    blob: &StoredConnectorBlob,
    action: &str,
    params: &Value,
    base: &str,
) -> Result<Value, String> {
    let tok = blob.fields.get("token").map(String::as_str).unwrap_or("");
    let base = base.trim_end_matches('/');
    match action {
        "list_channels" | "conversations.list" => {
            let limit = params["limit"]
                .as_u64()
                .unwrap_or(50)
                .clamp(1, 200)
                .to_string();
            let resp = client
                .get(format!("{base}/conversations.list"))
                .bearer_auth(tok)
                .query(&[
                    ("types", "public_channel,private_channel"),
                    ("limit", &limit),
                ])
                .send()
                .await
                .map_err(|e| format!("Slack conversations.list failed: {e}"))?;
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if v["ok"].as_bool() != Some(true) {
                return Err(format!(
                    "Slack error: {}",
                    v["error"].as_str().unwrap_or("unknown_error")
                ));
            }
            Ok(json!({
                "connector": "slack",
                "action": "list_channels",
                "channels": v["channels"]
            }))
        }
        "post_message" | "chat.postMessage" => {
            let channel = params["channel"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Slack post_message requires 'channel'.".to_string())?;
            let text = params["text"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Slack post_message requires 'text'.".to_string())?;
            let resp = client
                .post(format!("{base}/chat.postMessage"))
                .bearer_auth(tok)
                .json(&json!({ "channel": channel, "text": text }))
                .send()
                .await
                .map_err(|e| format!("Slack chat.postMessage failed: {e}"))?;
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if v["ok"].as_bool() != Some(true) {
                return Err(format!(
                    "Slack error: {}",
                    v["error"].as_str().unwrap_or("unknown_error")
                ));
            }
            Ok(json!({
                "connector": "slack",
                "action": "post_message",
                "ok": true,
                "channel": v["channel"],
                "ts": v["ts"]
            }))
        }
        _ => Err(format!("Unsupported Slack action '{action}'.")),
    }
}

async fn run_linear_action(
    client: &Client,
    blob: &StoredConnectorBlob,
    action: &str,
    params: &Value,
    url: &str,
) -> Result<Value, String> {
    let key = blob.fields.get("apiKey").map(String::as_str).unwrap_or("");
    let auth = linear_auth_value(key);
    let gql_body = match action {
        "viewer" => json!({ "query": "query { viewer { id name email } }" }),
        "list_issues" => {
            let first = params["limit"].as_u64().unwrap_or(20).clamp(1, 50);
            json!({
                "query": "query($first: Int!) { issues(first: $first) { nodes { id identifier title url state { name } } } }",
                "variables": { "first": first }
            })
        }
        "create_issue" => {
            let team_id = params["teamId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Linear create_issue requires 'teamId'.".to_string())?;
            let title = params["title"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Linear create_issue requires 'title'.".to_string())?;
            let description = params["description"].as_str().unwrap_or("");
            json!({
                "query": "mutation($teamId: String!, $title: String!, $description: String) { issueCreate(input: { teamId: $teamId, title: $title, description: $description }) { success issue { id identifier title url } } }",
                "variables": { "teamId": team_id, "title": title, "description": description }
            })
        }
        _ => return Err(format!("Unsupported Linear action '{action}'.")),
    };

    let resp = client
        .post(url)
        .header("Authorization", auth)
        .json(&gql_body)
        .send()
        .await
        .map_err(|e| format!("Linear GraphQL request failed: {e}"))?;
    let code = resp.status().as_u16();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(format!("Linear returned HTTP {code}."));
    }
    if let Some(errs) = v["errors"].as_array().filter(|a| !a.is_empty()) {
        let msg = errs[0]["message"].as_str().unwrap_or("GraphQL error");
        return Err(format!("Linear GraphQL error: {msg}"));
    }
    Ok(json!({
        "connector": "linear",
        "action": action,
        "data": v["data"]
    }))
}

async fn run_web_search_action(
    client: &Client,
    blob: &StoredConnectorBlob,
    action: &str,
    params: &Value,
    ep: ServiceEndpoints<'_>,
) -> Result<Value, String> {
    if action != "search" {
        return Err(format!("Unsupported web_search action '{action}'."));
    }
    let query = params["query"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "web_search requires a non-empty 'query'.".to_string())?;
    let count = params["limit"].as_u64().unwrap_or(5).clamp(1, 20);
    let prov = blob
        .fields
        .get("provider")
        .map(String::as_str)
        .unwrap_or("brave");
    let key = blob.fields.get("apiKey").map(String::as_str).unwrap_or("");

    let resp = match prov {
        "tavily" => {
            client
                .post(ep.tavily_url)
                .json(&json!({ "api_key": key, "query": query, "max_results": count }))
                .send()
                .await
        }
        "exa" => {
            client
                .post(ep.exa_url)
                .header("x-api-key", key)
                .json(&json!({ "query": query, "numResults": count }))
                .send()
                .await
        }
        "perplexity" => {
            client
                .post(ep.perplexity_url)
                .bearer_auth(key)
                .json(&json!({
                    "model": "sonar",
                    "messages": [{ "role": "user", "content": query }]
                }))
                .send()
                .await
        }
        _ => {
            let count_str = count.to_string();
            client
                .get(ep.brave_url)
                .query(&[("q", query), ("count", &count_str)])
                .header("X-Subscription-Token", key)
                .header("Accept", "application/json")
                .send()
                .await
        }
    }
    .map_err(|e| format!("Web search request failed: {e}"))?;

    let code = resp.status().as_u16();
    let raw: Value = resp.json().await.unwrap_or(Value::Null);
    if !(200..300).contains(&code) {
        return Err(format!("Web search ({prov}) returned HTTP {code}."));
    }

    let results = match prov {
        "tavily" => raw["results"].clone(),
        "exa" => raw["results"].clone(),
        "perplexity" => raw["choices"].clone(),
        _ => raw["web"]["results"].clone(),
    };
    Ok(json!({
        "connector": "web_search",
        "action": "search",
        "provider": prov,
        "query": query,
        "results": results
    }))
}

async fn run_webhook_action(
    client: &Client,
    blob: &StoredConnectorBlob,
    action: &str,
    params: &Value,
    allow_loopback: bool,
) -> Result<Value, String> {
    if action != "trigger" {
        return Err(format!("Unsupported webhooks action '{action}'."));
    }
    let raw_url = blob.fields.get("url").map(String::as_str).unwrap_or("");
    let clean_url = validate_webhook_url(raw_url, allow_loopback)?;
    let mut req = client.post(&clean_url).json(params);
    if let Some(sec) = blob
        .fields
        .get("secretHeader")
        .map(String::as_str)
        .filter(|s| !s.is_empty())
    {
        req = req
            .header("Authorization", sec)
            .header("X-Webhook-Secret", sec);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("Webhook trigger failed: {e}"))?;
    let code = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    if !(200..300).contains(&code) {
        return Err(format!("Webhook endpoint returned HTTP {code}."));
    }
    let parsed = serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text));
    Ok(json!({
        "connector": "webhooks",
        "action": "trigger",
        "status": code,
        "response": parsed
    }))
}

async fn run_google_workspace_action(
    client: &Client,
    blob: &StoredConnectorBlob,
    action: &str,
    userinfo_url: &str,
) -> Result<Value, String> {
    match action {
        "status" | "userinfo" => {
            let tok = blob
                .fields
                .get("accessToken")
                .map(String::as_str)
                .unwrap_or("");
            let resp = client
                .get(userinfo_url)
                .bearer_auth(tok)
                .send()
                .await
                .map_err(|e| format!("Google Workspace check failed: {e}"))?;
            let code = resp.status().as_u16();
            let v: Value = resp.json().await.unwrap_or(Value::Null);
            if !(200..300).contains(&code) {
                return Err(format!("Google Workspace returned HTTP {code}."));
            }
            Ok(json!({ "connector": "google_workspace", "action": action, "user": v }))
        }
        _ => Err(format!("Unsupported Google Workspace action '{action}'.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::SettingsStore;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::sync::Arc;
    use tokio::sync::Mutex;

    #[derive(Default)]
    struct MockLog {
        calls: Vec<(String, String)>,
    }

    async fn spawn_mock_server() -> (String, Arc<Mutex<MockLog>>) {
        let log = Arc::new(Mutex::new(MockLog::default()));
        let app = Router::new()
            .route(
                "/v1/users/me",
                get(|State(l): State<Arc<Mutex<MockLog>>>, headers: HeaderMap| async move {
                    let auth = headers
                        .get("authorization")
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    l.lock().await.calls.push(("notion_me".into(), auth));
                    Json(json!({ "object": "user", "name": "VectoCodeBot", "bot": { "owner": { "user": { "name": "Workspace Owner" } } } }))
                }),
            )
            .route(
                "/v1/search",
                post(|Json(body): Json<Value>| async move {
                    Json(json!({ "results": [{ "id": "page_1", "query": body["query"] }], "has_more": false }))
                }),
            )
            .route(
                "/auth.test",
                post(|headers: HeaderMap| async move {
                    let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
                    if auth == "Bearer xoxb-valid-token-123" {
                        Json(json!({ "ok": true, "team": "VectoCodeTeam", "user": "vectocode-bot" }))
                    } else {
                        Json(json!({ "ok": false, "error": "invalid_auth" }))
                    }
                }),
            )
            .route(
                "/conversations.list",
                get(|| async {
                    Json(json!({ "ok": true, "channels": [{ "id": "C1", "name": "general" }] }))
                }),
            )
            .route(
                "/chat.postMessage",
                post(|Json(body): Json<Value>| async move {
                    Json(json!({ "ok": true, "channel": body["channel"], "ts": "1700000.1" }))
                }),
            )
            .route(
                "/graphql",
                post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                    let auth = headers.get("authorization").and_then(|v| v.to_str().ok()).unwrap_or("");
                    if auth != "lin_api_test_123456" {
                        return (StatusCode::UNAUTHORIZED, Json(json!({ "errors": [{ "message": "bad key" }] })));
                    }
                    let q = body["query"].as_str().unwrap_or("");
                    if q.contains("viewer") {
                        (StatusCode::OK, Json(json!({ "data": { "viewer": { "id": "u1", "name": "Linear Tester", "email": "t@example.com" } } })))
                    } else {
                        (StatusCode::OK, Json(json!({ "data": { "issues": { "nodes": [{ "id": "i1", "identifier": "VC-1", "title": "Ship connectors" }] } } })))
                    }
                }),
            )
            .route(
                "/res/v1/web/search",
                get(|headers: HeaderMap| async move {
                    let tok = headers.get("x-subscription-token").and_then(|v| v.to_str().ok()).unwrap_or("");
                    if tok == "BSA-valid-key-999" {
                        (StatusCode::OK, Json(json!({ "web": { "results": [{ "title": "Brave Hit", "url": "https://example.com" }] } })))
                    } else {
                        (StatusCode::UNAUTHORIZED, Json(json!({ "error": "bad key" })))
                    }
                }),
            )
            .route(
                "/hook",
                post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                    let sec = headers.get("x-webhook-secret").and_then(|v| v.to_str().ok()).unwrap_or("");
                    Json(json!({ "received": body, "secretSeen": !sec.is_empty() }))
                }),
            )
            .with_state(log.clone());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), log)
    }

    #[test]
    fn list_connectors_and_mcp_registration_and_ssrf_checks() {
        let dir = std::env::temp_dir().join(format!("vc-conn-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open_in_memory(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        let settings = SettingsStore::new(dir.clone(), json!({})).resolve(None, None);

        // Preserve pre-existing MCP server when registering vectocode-tools
        save_mcp_config(
            &dir,
            "global",
            None,
            json!({ "custom-mcp": { "command": "node", "args": ["srv.js"] } }),
        )
        .unwrap();

        let reg = register_builtin_mcp(&dir, "http://127.0.0.1:43127").unwrap();
        assert_eq!(reg["registered"], true);
        assert_eq!(reg["url"], "http://127.0.0.1:43127/api/mcp/builtin");

        let cfg = get_mcp_config(&dir, None, &settings);
        assert!(cfg.global["mcpServers"]["custom-mcp"].is_object());
        assert!(cfg.global["mcpServers"]["vectocode-tools"].is_object());

        let items = list_connectors(&db, &vault, &dir, None, &settings);
        let ids: Vec<&str> = items.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "github",
                "notion",
                "slack",
                "linear",
                "web_search",
                "webhooks",
                "google_workspace",
                "mcp_builtin"
            ]
        );
        assert!(
            items
                .iter()
                .find(|c| c.id == "mcp_builtin")
                .unwrap()
                .connected
        );

        assert!(disconnect_connector(&vault, &dir, "mcp_builtin").unwrap());
        let cfg_after = get_mcp_config(&dir, None, &settings);
        assert!(cfg_after.global["mcpServers"]["custom-mcp"].is_object());
        assert!(
            cfg_after.global["mcpServers"]
                .get("vectocode-tools")
                .is_none()
        );

        // Webhook SSRF checks
        assert!(validate_webhook_url("http://169.254.169.254/latest/meta-data", false).is_err());
        assert!(validate_webhook_url("http://127.0.0.1:43127/api/health", false).is_err());
        assert!(validate_webhook_url("http://hooks.example.com/insecure", false).is_err());
        assert!(validate_webhook_url("https://hooks.zapier.com/hooks/catch/1/abc", false).is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn mock_http_connectors_seal_secrets_and_run_actions() {
        let dir = std::env::temp_dir().join(format!("vc-conn-http-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open_in_memory(&dir).unwrap();
        let vault = SecretVault::new(dir.clone(), true);
        let (mock_base, _) = spawn_mock_server().await;
        let ep = ServiceEndpoints {
            notion_base: &mock_base,
            slack_base: &mock_base,
            linear_url: &format!("{mock_base}/graphql"),
            brave_url: &format!("{mock_base}/res/v1/web/search"),
            tavily_url: &mock_base,
            exa_url: &mock_base,
            perplexity_url: &mock_base,
            google_userinfo_url: &mock_base,
            allow_loopback_webhook: true,
        };

        // Notion connect + search
        let n_tok = "ntn_secret_mock_token_999";
        let mut fields = HashMap::new();
        fields.insert("token".into(), n_tok.into());
        let n_res = connect_connector_with_endpoints(
            &db,
            &vault,
            &dir,
            "http://127.0.0.1:43127",
            "notion",
            ConnectConnectorReq { fields },
            ep,
        )
        .await
        .unwrap();
        assert!(n_res.ok);
        assert_eq!(n_res.account.as_deref(), Some("Workspace Owner"));
        let search_out = run_connector_action_with_endpoints(
            &db,
            &vault,
            "notion",
            "search",
            json!({ "query": "Roadmap" }),
            ep,
        )
        .await
        .unwrap();
        assert_eq!(search_out["results"][0]["query"], "Roadmap");

        // Slack connect + list_channels + post_message
        let mut s_fields = HashMap::new();
        s_fields.insert("token".into(), "xoxb-valid-token-123".into());
        let s_res = connect_connector_with_endpoints(
            &db,
            &vault,
            &dir,
            "http://127.0.0.1:43127",
            "slack",
            ConnectConnectorReq { fields: s_fields },
            ep,
        )
        .await
        .unwrap();
        assert!(s_res.ok);
        assert_eq!(
            s_res.account.as_deref(),
            Some("VectoCodeTeam (vectocode-bot)")
        );
        let ch = run_connector_action_with_endpoints(
            &db,
            &vault,
            "slack",
            "list_channels",
            json!({}),
            ep,
        )
        .await
        .unwrap();
        assert_eq!(ch["channels"][0]["name"], "general");
        let posted = run_connector_action_with_endpoints(
            &db,
            &vault,
            "slack",
            "post_message",
            json!({ "channel": "C1", "text": "Hello" }),
            ep,
        )
        .await
        .unwrap();
        assert_eq!(posted["ok"], true);

        // Linear connect + list_issues
        let mut l_fields = HashMap::new();
        l_fields.insert("apiKey".into(), "lin_api_test_123456".into());
        let l_res = connect_connector_with_endpoints(
            &db,
            &vault,
            &dir,
            "http://127.0.0.1:43127",
            "linear",
            ConnectConnectorReq { fields: l_fields },
            ep,
        )
        .await
        .unwrap();
        assert!(l_res.ok);
        assert_eq!(l_res.account.as_deref(), Some("Linear Tester"));
        let issues = run_connector_action_with_endpoints(
            &db,
            &vault,
            "linear",
            "list_issues",
            json!({}),
            ep,
        )
        .await
        .unwrap();
        assert_eq!(issues["data"]["issues"]["nodes"][0]["identifier"], "VC-1");

        // Web Search (Brave)
        let mut w_fields = HashMap::new();
        w_fields.insert("provider".into(), "brave".into());
        w_fields.insert("apiKey".into(), "BSA-valid-key-999".into());
        let w_res = connect_connector_with_endpoints(
            &db,
            &vault,
            &dir,
            "http://127.0.0.1:43127",
            "web_search",
            ConnectConnectorReq { fields: w_fields },
            ep,
        )
        .await
        .unwrap();
        assert!(w_res.ok);
        let ws_out = run_connector_action_with_endpoints(
            &db,
            &vault,
            "web_search",
            "search",
            json!({ "query": "rust" }),
            ep,
        )
        .await
        .unwrap();
        assert_eq!(ws_out["results"][0]["title"], "Brave Hit");

        // Webhooks
        let mut h_fields = HashMap::new();
        h_fields.insert("label".into(), "Local Mock Hook".into());
        h_fields.insert("url".into(), format!("{mock_base}/hook"));
        h_fields.insert("secretHeader".into(), "super-hook-secret-xyz".into());
        let h_res = connect_connector_with_endpoints(
            &db,
            &vault,
            &dir,
            "http://127.0.0.1:43127",
            "webhooks",
            ConnectConnectorReq { fields: h_fields },
            ep,
        )
        .await
        .unwrap();
        assert!(h_res.ok);
        let h_out = run_connector_action_with_endpoints(
            &db,
            &vault,
            "webhooks",
            "trigger",
            json!({ "deploy": "ok" }),
            ep,
        )
        .await
        .unwrap();
        assert_eq!(h_out["response"]["secretSeen"], true);

        // Verify ZERO plaintext secrets leaked to disk or list_connectors
        let settings = SettingsStore::new(dir.clone(), json!({})).resolve(None, None);
        let listed = list_connectors(&db, &vault, &dir, None, &settings);
        let listed_json = serde_json::to_string(&listed).unwrap();
        for secret in [
            n_tok,
            "xoxb-valid-token-123",
            "lin_api_test_123456",
            "BSA-valid-key-999",
            "super-hook-secret-xyz",
        ] {
            assert!(
                !listed_json.contains(secret),
                "list_connectors leaked secret"
            );
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                if entry.path().is_file() {
                    let raw = std::fs::read_to_string(entry.path()).unwrap_or_default();
                    assert!(!raw.contains(secret), "plaintext secret leaked on disk");
                }
            }
        }

        assert!(disconnect_connector(&vault, &dir, "notion").unwrap());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
