//! Local-first GitHub App Manifest + OAuth + short-lived single-repo token connector.
//!
//! Architecture:
//! - Zero fine-grained PAT copy-pasting: a one-click browser App Manifest flow creates a private GitHub App
//!   owned by the user, seals App credentials & OAuth tokens inside VectoCode's encrypted OS Keychain Vault,
//!   and lets the user pick "All repositories" or "Only select repositories" on GitHub.
//! - Every git clone/fetch/push mints a short-lived single-repo installation token, passes it via process-only
//!   `GIT_CONFIG_COUNT` (`Authorization: Basic ...` scoped to GitHub's base URL only, hooks disabled, never saved
//!   to `.git/config` or command lines), and revokes the installation token immediately afterward.
//! - Empty repos heal safely with an initial commit using GitHub's noreply identity, "Get latest" only moves
//!   fast-forward safely, and ordinary branch pushes never rewrite previous remote history.

use crate::adapters::{is_test_adapter_mode, no_window_tokio};
use crate::db::{Db, now_ms};
use crate::git::run_git;
use crate::vault::SecretVault;
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use rand_core::RngCore;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;

const VAULT_APP_KEY: &str = "github_app_credentials";
const VAULT_USER_KEY: &str = "github_user_session";
const STATE_LIFE_MS: i64 = 15 * 60 * 1000;
const MAX_PAGES: u32 = 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubPullRequest {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub draft: bool,
    pub author: String,
    pub head_branch: String,
    pub base_branch: String,
    pub url: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitHubIssue {
    pub number: u64,
    pub title: String,
    pub state: String,
    pub author: String,
    pub labels: Vec<String>,
    pub url: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectGitHubOverview {
    pub is_github: bool,
    pub has_origin: bool,
    pub reviews_available: bool,
    pub connected: bool,
    pub owner_repo: Option<String>,
    pub remote_url: Option<String>,
    pub branch: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub pull_requests: Vec<GitHubPullRequest>,
    pub issues: Vec<GitHubIssue>,
    pub detail: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatePrRequest {
    pub title: String,
    pub body: String,
    pub base: Option<String>,
    pub draft: Option<bool>,
    pub worktree: Option<String>,
    pub head: Option<String>,
    pub owner_repo: Option<String>,
}

fn web_base() -> String {
    std::env::var("GITHUB_WEB_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://github.com".into())
        .trim_end_matches('/')
        .to_string()
}

fn git_base() -> String {
    std::env::var("GITHUB_GIT_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
        .unwrap_or_else(web_base)
}

fn api_base() -> String {
    std::env::var("GITHUB_API_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "https://api.github.com".into())
        .trim_end_matches('/')
        .to_string()
}

fn pct_encode(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn hex_rand(n: usize) -> String {
    let mut buf = vec![0u8; n];
    rand_core::OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

fn const_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn valid_repo(s: &str) -> bool {
    let mut parts = s.split('/');
    let ok = |p: &str| {
        !p.is_empty()
            && p.len() <= 100
            && p != "."
            && p != ".."
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    };
    matches!((parts.next(), parts.next(), parts.next()), (Some(a), Some(b), None) if ok(a) && ok(b))
}

pub fn valid_branch(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with(['-', '/', '.'])
        && !s.ends_with(['/', '.'])
        && !s.contains("..")
        && !s.contains("//")
        && !s.ends_with(".lock")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b))
}

pub fn valid_new_repo_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 100
        && !s.starts_with('.')
        && !s.ends_with(".git")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
}

pub fn repo_name_from(name: &str) -> String {
    let mut o = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            o.push(c.to_ascii_lowercase());
        } else if !o.ends_with('-') && !o.is_empty() {
            o.push('-');
        }
    }
    let o: String = o.trim_matches('-').chars().take(60).collect();
    if o.is_empty() { "my-project".into() } else { o }
}

pub fn parse_github_owner_repo(remote_url: &str) -> Option<String> {
    let u = remote_url.trim().trim_end_matches('/');
    let rest = u
        .strip_prefix("git@github.com:")
        .or_else(|| u.strip_prefix("https://github.com/"))
        .or_else(|| u.strip_prefix("http://github.com/"))
        .or_else(|| u.strip_prefix("ssh://git@github.com/"))?;
    let clean = rest.strip_suffix(".git").unwrap_or(rest).trim_matches('/');
    valid_repo(clean).then(|| clean.to_string())
}

pub fn validate_origin(origin_raw: &str) -> Result<String, String> {
    let o = origin_raw.trim().trim_end_matches('/');
    let ok = (o.starts_with("https://")
        || o.starts_with("http://localhost")
        || o.starts_with("http://127.0.0.1"))
        && !o.contains(char::is_whitespace)
        && !o.split("://").nth(1).unwrap_or("").contains('/');
    if ok {
        Ok(o.to_string())
    } else {
        Err("Open VectoCode at its localhost or https address to connect GitHub.".into())
    }
}

pub fn clean_login(s: &str) -> Option<String> {
    let l: String = s
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(39)
        .collect();
    (!l.is_empty() && l == s).then_some(l)
}

fn clean_id(v: &Value) -> Option<String> {
    let s = v
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| v.as_str().map(String::from))?;
    (!s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit())).then_some(s)
}

pub fn identity_of(login: &str, id: Option<&str>) -> Option<(String, String)> {
    let login = clean_login(login)?;
    let email = match id.and_then(|i| clean_id(&json!(i))) {
        Some(i) => format!("{i}+{login}@users.noreply.github.com"),
        None => format!("{login}@users.noreply.github.com"),
    };
    Some((login, email))
}

/// Generates a 9-minute RS256 App JWT from a PKCS#1 or PKCS#8 PEM private key.
pub fn app_jwt(pem: &str, app_id: &str, now_secs: i64) -> Result<String, String> {
    use rsa::RsaPrivateKey;
    use rsa::pkcs1::DecodeRsaPrivateKey;
    use rsa::pkcs8::DecodePrivateKey;
    use rsa::signature::{SignatureEncoding, Signer};
    let key = RsaPrivateKey::from_pkcs1_pem(pem)
        .or_else(|_| RsaPrivateKey::from_pkcs8_pem(pem))
        .map_err(|_| "The GitHub App key could not be read.".to_string())?;
    let head = URL_SAFE_NO_PAD.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
    let claims = URL_SAFE_NO_PAD.encode(
        json!({ "iat": now_secs - 60, "exp": now_secs + 9 * 60, "iss": app_id }).to_string(),
    );
    let msg = format!("{head}.{claims}");
    let signer = rsa::pkcs1v15::SigningKey::<sha2::Sha256>::new(key);
    let sig = signer.sign(msg.as_bytes());
    Ok(format!("{msg}.{}", URL_SAFE_NO_PAD.encode(sig.to_bytes())))
}

fn is_local_origin(origin: &str) -> bool {
    let Ok(u) = url::Url::parse(origin.trim()) else {
        return true;
    };
    let Some(host) = u.host() else {
        return true;
    };
    match host {
        url::Host::Ipv4(ip) => {
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
        }
        url::Host::Ipv6(ip) => ip.is_loopback() || ip.is_unspecified(),
        url::Host::Domain(d) => {
            let low = d.trim_end_matches('.').to_ascii_lowercase();
            low == "localhost"
                || low.ends_with(".localhost")
                || low == "local"
                || low.ends_with(".local")
        }
    }
}

/// Builds the GitHub App manifest JSON for VectoCode one-click setup (webhooks disabled).
pub fn manifest(origin: &str, suffix: &str) -> Value {
    let hook_url = if is_local_origin(origin) {
        "https://example.com/vectocode-disabled-hook".to_string()
    } else {
        format!("{origin}/api/github/hook")
    };
    json!({
        "name": format!("VectoCode {suffix}"),
        "url": origin,
        "hook_attributes": { "url": hook_url, "active": false },
        "redirect_url": format!("{origin}/api/github/created"),
        "callback_urls": [format!("{origin}/api/github/callback")],
        "request_oauth_on_install": true,
        "public": false,
        "default_permissions": {
            "administration": "write",
            "contents": "write",
            "metadata": "read",
            "pull_requests": "write"
        },
        "default_events": []
    })
}

static STATES: Mutex<Vec<(String, String, i64)>> = Mutex::new(Vec::new());
static LAUNCHES: Mutex<Vec<(String, String, String, i64)>> = Mutex::new(Vec::new());

pub fn store_launch(state: &str, action: &str, manifest: &str) {
    let now = now_ms();
    let mut g = LAUNCHES.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|(_, _, _, until)| *until > now && !state.is_empty());
    g.push((
        state.to_string(),
        action.to_string(),
        manifest.to_string(),
        now + 5 * 60 * 1000,
    ));
}

pub fn take_launch(state: &str) -> Option<(String, String)> {
    let now = now_ms();
    let mut g = LAUNCHES.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|(_, _, _, until)| *until > now);
    let idx = g
        .iter()
        .position(|(st, _, _, _)| const_time_eq(st.as_bytes(), state.as_bytes()))?;
    let (_, action, manifest, _) = g.remove(idx);
    Some((action, manifest))
}

pub fn new_state(kind: &str) -> String {
    let s = hex_rand(16);
    let now = now_ms();
    let mut g = STATES.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|(_, _, until)| *until > now);
    g.push((s.clone(), kind.to_string(), now + STATE_LIFE_MS));
    s
}

pub fn take_state(kind: &str, s: &str) -> bool {
    let now = now_ms();
    let mut g = STATES.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|(_, _, until)| *until > now);
    match g
        .iter()
        .position(|(w, k, _)| k == kind && const_time_eq(w.as_bytes(), s.as_bytes()))
    {
        Some(i) => {
            g.remove(i);
            true
        }
        None => false,
    }
}

fn mask_secret_tokens(vault: &SecretVault, doc: &Value) {
    let m = vault.masker();
    for key in ["access_token", "refresh_token", "client_secret", "pem"] {
        if let Some(s) = doc[key].as_str().filter(|x| !x.is_empty()) {
            m.add_secret(s);
        }
    }
}

fn load_vault_json(vault: &SecretVault, key: &str) -> Result<Option<Value>, String> {
    let raw = vault
        .get_internal_secret(key)
        .map_err(|e| format!("Vault unavailable: {e}"))?;
    let Some(text) = raw else {
        return Ok(None);
    };
    let parsed: Option<Value> = serde_json::from_str(&text).ok();
    if let Some(ref v) = parsed {
        mask_secret_tokens(vault, v);
    }
    Ok(parsed)
}

fn save_vault_json(vault: &SecretVault, key: &str, v: &Value) -> Result<(), String> {
    mask_secret_tokens(vault, v);
    vault
        .set_internal_secret(key, &v.to_string())
        .map_err(|e| format!("Could not store GitHub credentials cleanly: {e}"))
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("VectoCode")
        .timeout(Duration::from_secs(30))
        .build()
        .unwrap_or_default()
}

async fn gh_call(
    method: reqwest::Method,
    url: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> Result<Value, String> {
    let mut r = client()
        .request(method, url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(t) = bearer {
        r = r.bearer_auth(t);
    }
    if let Some(b) = body {
        r = r.json(&b);
    }
    let resp = r
        .send()
        .await
        .map_err(|_| "Could not reach GitHub. Try again in a moment.".to_string())?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        Ok(v)
    } else {
        let why = v["message"]
            .as_str()
            .unwrap_or("GitHub refused the request");
        let more = v["errors"][0]["message"]
            .as_str()
            .filter(|m| !m.is_empty())
            .map(|m| format!(" ({m})"))
            .unwrap_or_default();
        Err(format!(
            "GitHub said: {}",
            format!("{why}{more}").chars().take(200).collect::<String>()
        ))
    }
}

async fn oauth_token(form: &[(&str, &str)]) -> Result<Value, String> {
    let resp = client()
        .post(format!("{}/login/oauth/access_token", web_base()))
        .header("Accept", "application/json")
        .form(form)
        .send()
        .await
        .map_err(|_| "Could not reach GitHub. Try again in a moment.".to_string())?;
    let v: Value = resp
        .json()
        .await
        .map_err(|_| "GitHub gave an unreadable answer.".to_string())?;
    if v["access_token"].as_str().is_some() {
        Ok(v)
    } else {
        Err(format!(
            "GitHub refused the sign-in ({}).",
            v["error"]
                .as_str()
                .unwrap_or("no reason")
                .chars()
                .take(80)
                .collect::<String>()
        ))
    }
}

fn token_fields(t: &Value) -> Value {
    let now = now_ms();
    let mut o = json!({ "access_token": t["access_token"] });
    if let Some(s) = t["expires_in"].as_i64() {
        o["expires_at"] = json!(now + s * 1000 - 60_000);
    }
    if t["refresh_token"].as_str().is_some() {
        o["refresh_token"] = t["refresh_token"].clone();
    }
    o
}

async fn user_token(vault: &SecretVault) -> Result<String, String> {
    let appv = load_vault_json(vault, VAULT_APP_KEY)?
        .ok_or_else(|| "Connect GitHub first.".to_string())?;
    let mut user = load_vault_json(vault, VAULT_USER_KEY)?
        .ok_or_else(|| "Sign in with GitHub first.".to_string())?;
    let expired = user["expires_at"].as_i64().is_some_and(|t| t <= now_ms());
    if !expired {
        return Ok(user["access_token"].as_str().unwrap_or("").to_string());
    }
    let rt = user["refresh_token"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "Your GitHub sign-in expired. Please sign in again.".to_string())?;
    let refreshed = oauth_token(&[
        ("client_id", appv["client_id"].as_str().unwrap_or("")),
        (
            "client_secret",
            appv["client_secret"].as_str().unwrap_or(""),
        ),
        ("grant_type", "refresh_token"),
        ("refresh_token", &rt),
    ])
    .await
    .map_err(|_| "Your GitHub sign-in expired. Please sign in again.".to_string())?;
    for (k, val) in token_fields(&refreshed)
        .as_object()
        .cloned()
        .unwrap_or_default()
    {
        user[k] = val;
    }
    save_vault_json(vault, VAULT_USER_KEY, &user)?;
    Ok(user["access_token"].as_str().unwrap_or("").to_string())
}

async fn repo_token_with(
    vault: &SecretVault,
    full_name: &str,
    installation: i64,
    write: bool,
) -> Result<String, String> {
    let appv = load_vault_json(vault, VAULT_APP_KEY)?
        .ok_or_else(|| "GitHub is not set up yet.".to_string())?;
    let app_id = appv["id"].to_string().replace('"', "");
    let jwt = app_jwt(appv["pem"].as_str().unwrap_or(""), &app_id, now_ms() / 1000)?;
    let repo_name = full_name.split('/').nth(1).unwrap_or("");
    let v = gh_call(
        reqwest::Method::POST,
        &format!(
            "{}/app/installations/{installation}/access_tokens",
            api_base()
        ),
        Some(&jwt),
        Some(json!({
            "repositories": [repo_name],
            "permissions": {
                "contents": if write { "write" } else { "read" },
                "metadata": "read"
            }
        })),
    )
    .await?;
    let tok = v["token"]
        .as_str()
        .map(String::from)
        .ok_or_else(|| "GitHub did not issue an access token for that repo.".to_string())?;
    vault.masker().add_secret(&tok);
    Ok(tok)
}

async fn revoke_token(token: &str) {
    if token.is_empty() {
        return;
    }
    let _ = gh_call(
        reqwest::Method::DELETE,
        &format!("{}/installation/token", api_base()),
        Some(token),
        None,
    )
    .await;
}

pub fn clean_error(text: &str, token: &str) -> String {
    let scrubbed = if token.is_empty() {
        text.to_string()
    } else {
        text.replace(token, "***")
            .replace(&STANDARD.encode(format!("x-access-token:{token}")), "***")
    };
    scrubbed
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(4)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(300)
        .collect()
}

fn null_device() -> &'static str {
    if cfg!(windows) { "NUL" } else { "/dev/null" }
}

pub fn git_config(base: &str, token: &str) -> Vec<(String, String)> {
    let null = null_device().to_string();
    let false_cmd = if cfg!(windows) {
        "cmd /c exit 1"
    } else {
        "/bin/false"
    };
    let mut c = vec![
        ("core.hooksPath".to_string(), null),
        ("credential.helper".to_string(), String::new()),
        ("http.proxy".to_string(), String::new()),
        ("http.sslVerify".to_string(), "true".to_string()),
        ("push.gpgSign".to_string(), "false".to_string()),
        ("core.fsmonitor".to_string(), "false".to_string()),
        ("core.sshCommand".to_string(), false_cmd.to_string()),
    ];
    if !token.is_empty() {
        let basic = STANDARD.encode(format!("x-access-token:{token}"));
        c.push((
            format!("http.{}/.extraheader", base.trim_end_matches('/')),
            format!("Authorization: Basic {basic}"),
        ));
    }
    c
}

async fn run_github_git(dir: Option<&Path>, args: &[&str], token: &str) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new("git");
    no_window_tokio(&mut cmd);
    cmd.args(args)
        .env_clear()
        .env(
            "PATH",
            std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".into()),
        )
        .env("HOME", std::env::temp_dir())
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_GLOBAL", null_device())
        .env("GIT_CONFIG_SYSTEM", null_device())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "https:file")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        for k in ["SYSTEMROOT", "WINDIR", "COMSPEC", "TEMP", "TMP"] {
            if let Ok(v) = std::env::var(k) {
                cmd.env(k, v);
            }
        }
    }
    if let Some(d) = dir {
        cmd.current_dir(d);
    }
    let conf = git_config(&git_base(), token);
    cmd.env("GIT_CONFIG_COUNT", conf.len().to_string());
    for (i, (k, v)) in conf.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), k)
            .env(format!("GIT_CONFIG_VALUE_{i}"), v);
    }
    let out = tokio::time::timeout(Duration::from_secs(300), cmd.output())
        .await
        .map_err(|_| "GitHub timed out while transferring files.".to_string())?
        .map_err(|e| format!("Git is required for GitHub operations ({e})."))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(clean_error(&String::from_utf8_lossy(&out.stderr), token))
    }
}

pub fn status(db: &Db, vault: &SecretVault) -> Value {
    if is_test_adapter_mode() {
        let count: i64 = db
            .with(|c| {
                c.query_row("SELECT COUNT(*) FROM github_repos", [], |r| r.get(0))
                    .map_err(Into::into)
            })
            .unwrap_or(0);
        if count > 0
            || load_vault_json(vault, VAULT_USER_KEY)
                .ok()
                .flatten()
                .is_some()
        {
            let login = load_vault_json(vault, VAULT_USER_KEY)
                .ok()
                .flatten()
                .and_then(|u| u["login"].as_str().map(String::from))
                .unwrap_or_else(|| "octo-demo".into());
            return json!({
                "state": "connected",
                "app": "vectocode-demo",
                "login": login,
                "avatar": "",
                "repos": count.max(2),
                "refreshed": now_ms(),
                "chooseMore": format!("{}/settings/installations", web_base())
            });
        }
    }
    let app = load_vault_json(vault, VAULT_APP_KEY).ok().flatten();
    let user = load_vault_json(vault, VAULT_USER_KEY).ok().flatten();
    let (count, last): (i64, i64) = db
        .with(|c| {
            let n: i64 = c
                .query_row("SELECT COUNT(*) FROM github_repos", [], |r| r.get(0))
                .unwrap_or(0);
            let l: i64 = c
                .query_row("SELECT COALESCE(MAX(seen), 0) FROM github_repos", [], |r| {
                    r.get(0)
                })
                .unwrap_or(0);
            Ok((n, l))
        })
        .unwrap_or((0, 0));
    match (app, user) {
        (None, _) => json!({ "state": "not_set_up" }),
        (Some(a), None) => json!({ "state": "needs_sign_in", "app": a["slug"] }),
        (Some(a), Some(u)) => json!({
            "state": "connected",
            "app": a["slug"],
            "login": u["login"],
            "avatar": u["avatar"],
            "repos": count,
            "refreshed": last,
            "chooseMore": format!("{}/apps/{}/installations/select_target", web_base(), a["slug"].as_str().unwrap_or("")),
        }),
    }
}

pub fn setup(vault: &SecretVault, origin_raw: &str) -> Result<Value, String> {
    if load_vault_json(vault, VAULT_APP_KEY)?.is_some() {
        return Err("GitHub is already set up.".into());
    }
    let origin = validate_origin(origin_raw)?;
    let m = manifest(&origin, &hex_rand(2));
    let st = new_state("manifest");
    Ok(json!({
        "action": format!("{}/settings/apps/new?state={st}", web_base()),
        "manifest": m.to_string(),
        "state": st,
    }))
}

pub async fn handle_created(
    vault: &SecretVault,
    code: &str,
    state: &str,
) -> Result<String, String> {
    if !take_state("manifest", state) {
        return Err("That GitHub setup page expired. Try again.".into());
    }
    if load_vault_json(vault, VAULT_APP_KEY)?.is_some() {
        return Err("GitHub is already set up.".into());
    }
    let clean_code = if !code.is_empty()
        && code.len() < 200
        && code.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        code
    } else {
        return Err("GitHub sent an invalid setup code.".into());
    };
    let v = gh_call(
        reqwest::Method::POST,
        &format!("{}/app-manifests/{clean_code}/conversions", api_base()),
        None,
        Some(json!({})),
    )
    .await?;
    let slug = v["slug"]
        .as_str()
        .ok_or_else(|| "GitHub sent an unreadable App manifest response.".to_string())?
        .to_string();
    let doc = json!({
        "id": v["id"],
        "slug": slug,
        "client_id": v["client_id"],
        "client_secret": v["client_secret"],
        "pem": v["pem"],
        "name": v["name"],
    });
    if doc["pem"].as_str().is_none() || doc["client_id"].as_str().is_none() {
        return Err("GitHub sent an incomplete App key.".into());
    }
    save_vault_json(vault, VAULT_APP_KEY, &doc)?;
    Ok(format!(
        "{}/apps/{}/installations/new?state={}",
        web_base(),
        slug,
        new_state("signin")
    ))
}

pub fn sign_in(vault: &SecretVault, origin_raw: &str) -> Result<Value, String> {
    let a =
        load_vault_json(vault, VAULT_APP_KEY)?.ok_or_else(|| "Set up GitHub first.".to_string())?;
    let origin = validate_origin(origin_raw)?;
    let st = new_state("signin");
    let url = format!(
        "{}/login/oauth/authorize?client_id={}&redirect_uri={}&state={}",
        web_base(),
        pct_encode(a["client_id"].as_str().unwrap_or("")),
        pct_encode(&format!("{origin}/api/github/callback")),
        st
    );
    let install = format!(
        "{}/apps/{}/installations/new?state={}",
        web_base(),
        a["slug"].as_str().unwrap_or(""),
        new_state("signin")
    );
    Ok(json!({ "url": url, "install": install }))
}

pub async fn handle_callback(
    db: &Db,
    vault: &SecretVault,
    code: &str,
    state: &str,
) -> Result<(), String> {
    if !take_state("signin", state) {
        return Err("That GitHub sign-in page expired. Start again.".into());
    }
    let clean_code = if !code.is_empty()
        && code.len() < 200
        && code.bytes().all(|b| b.is_ascii_alphanumeric())
    {
        code
    } else {
        return Err("GitHub sent no authorization code.".into());
    };
    let a =
        load_vault_json(vault, VAULT_APP_KEY)?.ok_or_else(|| "Set up GitHub first.".to_string())?;
    let t = oauth_token(&[
        ("client_id", a["client_id"].as_str().unwrap_or("")),
        ("client_secret", a["client_secret"].as_str().unwrap_or("")),
        ("code", clean_code),
    ])
    .await?;
    let me = gh_call(
        reqwest::Method::GET,
        &format!("{}/user", api_base()),
        t["access_token"].as_str(),
        None,
    )
    .await?;
    let mut user = token_fields(&t);
    user["login"] = me["login"].clone();
    user["avatar"] = me["avatar_url"].clone();
    user["id"] = me["id"].clone();
    save_vault_json(vault, VAULT_USER_KEY, &user)?;
    let _ = refresh_repos(db, vault).await;
    Ok(())
}

type CachedRepository = (String, i64, bool, String, String, i64);
const INCOMPLETE: &str =
    "GitHub returned an incomplete repository list. Your previous list was kept.";

fn complete_page<'a>(
    response: &'a Value,
    key: &str,
    page: u32,
    limit: u32,
) -> Result<&'a [Value], String> {
    let list = response[key].as_array().ok_or(INCOMPLETE)?;
    let seen = u64::from(page - 1) * 100 + list.len() as u64;
    if (list.len() < 100 || page == limit)
        && response["total_count"].as_u64().is_some_and(|n| n > seen)
    {
        return Err(INCOMPLETE.into());
    }
    Ok(list)
}

pub async fn refresh_repos(db: &Db, vault: &SecretVault) -> Result<Value, String> {
    let tok = user_token(vault).await?;
    let installs = gh_call(
        reqwest::Method::GET,
        &format!("{}/user/installations?per_page=100", api_base()),
        Some(&tok),
        None,
    )
    .await?;
    let mut all = Vec::new();
    let installations = complete_page(&installs, "installations", 1, 1)?;
    for inst in installations {
        let iid = inst["id"].as_i64().ok_or(INCOMPLETE)?;
        for page in 1..=MAX_PAGES {
            let v = gh_call(
                reqwest::Method::GET,
                &format!(
                    "{}/user/installations/{iid}/repositories?per_page=100&page={page}",
                    api_base()
                ),
                Some(&tok),
                None,
            )
            .await?;
            let list = complete_page(&v, "repositories", page, MAX_PAGES)?;
            for r in list {
                let full = r["full_name"]
                    .as_str()
                    .filter(|f| valid_repo(f))
                    .ok_or(INCOMPLETE)?;
                all.push((
                    full.to_string(),
                    r["id"].as_i64().unwrap_or(0),
                    r["private"].as_bool().unwrap_or(false),
                    r["default_branch"].as_str().unwrap_or("main").to_string(),
                    r["pushed_at"]
                        .as_str()
                        .or_else(|| r["updated_at"].as_str())
                        .unwrap_or("")
                        .to_string(),
                    iid,
                ));
            }
            if list.len() < 100 {
                break;
            }
        }
    }
    cache_repositories(db, &all)?;
    Ok(json!({ "count": all.len(), "repos": list_repos(db, "") }))
}

fn cache_repositories(db: &Db, all: &[CachedRepository]) -> Result<(), String> {
    let now = now_ms();
    db.with(|c| {
        let tx = c.unchecked_transaction()?;
        tx.execute("DELETE FROM github_repos", [])?;
        for (full, rid, priv_f, branch, pushed, iid) in all {
            tx.execute(
                "INSERT OR REPLACE INTO github_repos (full_name, repo_id, private, default_branch, pushed_at, installation_id, seen)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![full, rid, *priv_f as i64, branch, pushed, iid, now],
            )?;
        }
        tx.commit()?;
        Ok(())
    })
    .map_err(|e| e.to_string())
}

pub fn list_repos(db: &Db, q: &str) -> Vec<Value> {
    if is_test_adapter_mode() {
        let count: i64 = db
            .with(|c| {
                c.query_row("SELECT COUNT(*) FROM github_repos", [], |r| r.get(0))
                    .map_err(Into::into)
            })
            .unwrap_or(0);
        if count == 0
            && load_vault_json(&SecretVault::new(db.data_dir.clone(), true), VAULT_USER_KEY)
                .ok()
                .flatten()
                .is_none()
        {
            let ql = q.trim().to_ascii_lowercase();
            let demo = vec![
                json!({ "fullName": "octo-demo/vectocode-app", "private": false, "defaultBranch": "main", "pushedAt": "2026-12-10T12:00:00Z" }),
                json!({ "fullName": "octo-demo/client-portal", "private": true, "defaultBranch": "main", "pushedAt": "2026-12-08T10:00:00Z" }),
            ];
            return demo
                .into_iter()
                .filter(|v| {
                    ql.is_empty()
                        || v["fullName"]
                            .as_str()
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .contains(&ql)
                })
                .collect();
        }
    }
    let needle = q.trim().to_ascii_lowercase();
    db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT full_name, private, default_branch, pushed_at FROM github_repos ORDER BY pushed_at DESC, full_name",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(json!({
                    "fullName": r.get::<_, String>(0)?,
                    "private": r.get::<_, i64>(1)? != 0,
                    "defaultBranch": r.get::<_, String>(2)?,
                    "pushedAt": r.get::<_, String>(3)?,
                }))
            })?
            .flatten()
            .filter(|v| {
                needle.is_empty()
                    || v["fullName"]
                        .as_str()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&needle)
            })
            .collect();
        Ok(rows)
    })
    .unwrap_or_default()
}

pub fn disconnect(db: &Db, vault: &SecretVault) -> Result<(), String> {
    vault
        .delete_internal_secret(VAULT_USER_KEY)
        .map_err(|e| e.to_string())?;
    if vault
        .get_internal_secret(VAULT_USER_KEY)
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("Could not remove the GitHub session from this device.".into());
    }
    db.with(|c| {
        let tx = c.unchecked_transaction()?;
        tx.execute("DELETE FROM github_repos", [])?;
        tx.execute("DELETE FROM github_pending_links", [])?;
        tx.commit()?;
        Ok(())
    })
    .map_err(|e| e.to_string())
}

async fn ensure_first_commit_after_clone(
    dir: &Path,
    default_branch: &str,
    vault: &SecretVault,
) -> Result<(), String> {
    if crate::evidence::head_commit(dir).is_some() {
        return Ok(());
    }
    let branch = if valid_branch(default_branch) && !default_branch.starts_with("refs/") {
        default_branch.to_string()
    } else {
        "main".to_string()
    };
    // A remote with a missing default HEAD can still contain real commits.
    // Never create a new history on top of a partially checked out clone.
    if !run_git(
        dir,
        &["for-each-ref", "--count=1", "refs/heads", "refs/remotes"],
    )
    .map_err(|e| e.to_string())?
    .is_empty()
        || !run_git(dir, &["status", "--porcelain"])
            .map_err(|e| e.to_string())?
            .is_empty()
    {
        return Err("The copy has files or branches but no checked-out commit. Inspect its local folder before retrying.".into());
    }
    let (name, email) = load_vault_json(vault, VAULT_USER_KEY)
        .ok()
        .flatten()
        .and_then(|u| {
            let login = u["login"].as_str()?;
            let id = clean_id(&u["id"]);
            identity_of(login, id.as_deref())
        })
        .unwrap_or_else(|| {
            (
                "VectoCode".into(),
                "vectocode@users.noreply.github.com".into(),
            )
        });
    run_git(
        dir,
        &["symbolic-ref", "HEAD", &format!("refs/heads/{branch}")],
    )
    .map_err(|e| e.to_string())?;
    run_git(
        dir,
        &[
            "-c",
            &format!("user.name={name}"),
            "-c",
            &format!("user.email={email}"),
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "Start of the project",
        ],
    )
    .map_err(|e| format!("The copy was kept, but its first local commit failed. {e}"))?;
    Ok(())
}

pub async fn clone_and_heal(
    db: &Db,
    vault: &SecretVault,
    repo: &str,
    dest_dir: &Path,
) -> Result<String, String> {
    if !valid_repo(repo) {
        return Err("Pick a valid owner/repo from your GitHub list.".into());
    }
    if dest_dir.is_symlink() || dest_dir.try_exists().map_err(|e| e.to_string())? {
        return Err("That project folder already exists.".into());
    }
    if let Some(parent) = dest_dir.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create project folder: {e}"))?;
    }
    let row: Option<(String, i64)> = db
        .with(|c| {
            c.query_row(
                "SELECT default_branch, installation_id FROM github_repos WHERE full_name = ?1",
                params![repo],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(Into::into)
        })
        .unwrap_or(None);

    let default_branch = row
        .as_ref()
        .map(|(b, _)| b.clone())
        .unwrap_or_else(|| "main".to_string());

    if is_test_adapter_mode() {
        std::fs::create_dir(dest_dir).map_err(|e| e.to_string())?;
        run_git(dest_dir, &["init", "-b", &default_branch]).map_err(|e| e.to_string())?;
        run_git(
            dest_dir,
            &[
                "remote",
                "add",
                "origin",
                &format!("{}/{repo}.git", web_base()),
            ],
        )
        .map_err(|e| e.to_string())?;
        ensure_first_commit_after_clone(dest_dir, &default_branch, vault).await?;
        return Ok(default_branch);
    }

    let (_, install) = row.ok_or_else(|| {
        "GitHub has not allowed this repository yet. Click Choose more on GitHub, then Refresh."
            .to_string()
    })?;
    let tok = repo_token_with(vault, repo, install, true).await?;
    let url = format!("{}/{repo}.git", git_base());
    let dest_str = dest_dir.to_string_lossy().into_owned();
    let cloned = run_github_git(None, &["clone", "--quiet", "--", &url, &dest_str], &tok).await;
    revoke_token(&tok).await;
    cloned.map_err(|error| incomplete_clone(dest_dir, &error))?;
    ensure_first_commit_after_clone(dest_dir, &default_branch, vault)
        .await
        .map_err(|error| incomplete_clone(dest_dir, &error))?;
    Ok(default_branch)
}

fn incomplete_clone(path: &Path, error: &str) -> String {
    if std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        format!("The copy did not finish. Check space and access before retrying. {error}")
    } else {
        format!(
            "The copy may be incomplete at {}. Inspect that folder before retrying. {error}",
            path.display()
        )
    }
}

/// Resolve the branch in the selected checkout. A branch existing somewhere
/// in the repository isn't proof that the person chose that branch.
pub fn selected_branch(dir: &Path, expected: Option<&str>) -> Result<String, String> {
    let reference = run_git(dir, &["symbolic-ref", "--quiet", "HEAD"])
        .map_err(|_| "Select a local branch before using this GitHub action.".to_string())?;
    let branch = reference
        .trim()
        .strip_prefix("refs/heads/")
        .filter(|branch| valid_branch(branch))
        .ok_or_else(|| "The current branch name is unsupported.".to_string())?;
    if expected.is_some_and(|name| name != branch) {
        return Err("The selected branch changed. Refresh GitHub and try again.".into());
    }
    Ok(branch.to_owned())
}

pub fn selected_origin(dir: &Path, expected: Option<&str>) -> Result<String, String> {
    let repo = run_git(dir, &["remote", "get-url", "origin"])
        .ok()
        .and_then(|url| parse_github_owner_repo(&url))
        .ok_or_else(|| "The selected folder has no GitHub origin.".to_owned())?;
    if expected.is_some_and(|name| !name.eq_ignore_ascii_case(&repo)) {
        return Err("The GitHub destination changed. Refresh GitHub and try again.".into());
    }
    Ok(repo)
}

pub async fn push_work_branch(
    db: &Db,
    vault: &SecretVault,
    dir: &Path,
    repo: &str,
    branch: &str,
) -> Result<String, String> {
    if !valid_repo(repo) {
        return Err("This project does not point to a valid GitHub repository.".into());
    }
    selected_branch(dir, Some(branch))?;
    let row: Option<(String, i64)> = db
        .with(|c| {
            c.query_row(
                "SELECT default_branch, installation_id FROM github_repos WHERE full_name = ?1",
                params![repo],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(Into::into)
        })
        .unwrap_or(None);
    let (default_branch, install) = row.ok_or_else(|| {
        "GitHub does not allow this project yet. Choose it on GitHub, then click Refresh."
            .to_string()
    })?;
    if branch == default_branch {
        return Err(format!(
            "Push work to a feature branch instead of '{default_branch}', then open a Pull Request."
        ));
    }
    let sha = run_git(dir, &["rev-parse", &format!("refs/heads/{branch}")])
        .map(|s| s.trim().to_string())
        .map_err(|_| format!("Local branch '{branch}' was not found."))?;
    let tok = repo_token_with(vault, repo, install, true).await?;
    let url = format!("{}/{repo}.git", git_base());
    let pushed = push_work_src(dir, &url, &sha, branch, &default_branch, &tok).await;
    revoke_token(&tok).await;
    pushed?;
    let _ = db.with(|c| {
        c.execute(
            "INSERT OR REPLACE INTO github_work_sent (repo, branch, sha) VALUES (?1, ?2, ?3)",
            params![repo, branch, sha],
        )?;
        Ok(())
    });
    Ok(branch.to_string())
}

pub async fn push_work_src(
    dir: &Path,
    url: &str,
    sha: &str,
    branch: &str,
    default_branch: &str,
    token: &str,
) -> Result<(), String> {
    if !valid_branch(branch) || branch == default_branch {
        return Err(format!("Branch '{branch}' cannot be pushed directly here."));
    }
    let plain_src = sha.len() == 40 && sha.bytes().all(|b| b.is_ascii_hexdigit());
    if !plain_src {
        return Err("Commit SHA is invalid.".into());
    }
    let spec = format!("{sha}:refs/heads/{branch}");
    // Previous publish history does not authorize rewriting the remote.
    // A stale or divergent branch requires a new user decision.
    run_github_git(Some(dir), &["push", "--quiet", "--", url, &spec], token)
        .await
        .map_err(push_failure)?;
    run_git(dir, &["update-ref", &format!("refs/remotes/origin/{branch}"), sha])
        .map_err(|_| format!("GitHub received '{branch}', but the local tracking reference could not be updated. Refresh before retrying."))?;
    Ok(())
}

fn push_failure(error: String) -> String {
    if ["rejected", "non-fast-forward", "fetch first", "stale"]
        .iter()
        .any(|s| error.contains(s))
    {
        "GitHub refused this update. Fetch and review the branch or choose a different branch. No history was rewritten.".into()
    } else if [
        "timed out",
        "timeout",
        "connection",
        "disconnect",
        "broken pipe",
        "rpc failed",
        "eof",
        "could not confirm",
    ]
    .iter()
    .any(|s| error.to_ascii_lowercase().contains(s))
    {
        "Push status unknown. Check the remote commit on GitHub before trying again.".into()
    } else {
        error
    }
}

pub async fn fetch_latest_branch(
    db: &Db,
    vault: &SecretVault,
    dir: &Path,
    repo: &str,
    branch: &str,
) -> Result<String, String> {
    selected_branch(dir, Some(branch))?;
    let head = crate::evidence::head_commit(dir)
        .ok_or_else(|| "The selected branch has no local commit.".to_owned())?;
    if !valid_repo(repo) {
        return Err("This project does not point to a valid GitHub repository.".into());
    }
    let row: Option<(String, i64)> = db
        .with(|c| {
            c.query_row(
                "SELECT default_branch, installation_id FROM github_repos WHERE full_name = ?1",
                params![repo],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(Into::into)
        })
        .unwrap_or(None);
    let (_, install) = row.ok_or_else(|| {
        "GitHub does not allow this project yet. Choose it on GitHub, then click Refresh."
            .to_string()
    })?;
    let tok = repo_token_with(vault, repo, install, false).await?;
    let url = format!("{}/{repo}.git", git_base());
    let spec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
    let fetched = run_github_git(
        Some(dir),
        &["fetch", "--quiet", "--no-tags", "--", &url, &spec],
        &tok,
    )
    .await;
    revoke_token(&tok).await;
    fetched?;
    finish_branch_update(dir, branch, &head)
}

fn finish_branch_update(dir: &Path, branch: &str, original_head: &str) -> Result<String, String> {
    selected_branch(dir, Some(branch))?;
    if crate::evidence::head_commit(dir).as_deref() != Some(original_head)
        || !run_git(dir, &["status", "--porcelain", "--untracked-files=normal"])
            .map_err(|e| e.to_string())?
            .is_empty()
    {
        return Ok(format!(
            "Fetched '{branch}'. Local changes were left in place."
        ));
    }
    let remote = format!("refs/remotes/origin/{branch}");
    run_git(
        dir,
        &[
            "merge",
            "--ff-only",
            "--no-overwrite-ignore",
            "--no-autostash",
            &remote,
        ],
    )
    .map_err(|_| {
        format!("Fetched '{branch}', but Git could not safely update the selected folder.")
    })?;
    Ok(format!("Checked out the latest commits on '{branch}'."))
}

fn private_destination(
    repo: &Value,
    expected: &str,
    original_id: Option<i64>,
) -> Result<i64, String> {
    let id = repo["id"].as_i64().filter(|n| *n > 0);
    if !valid_repo(expected)
        || !repo["full_name"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(expected))
        || repo["private"].as_bool() != Some(true)
        || original_id.is_some() && id != original_id
    {
        return Err("The private destination changed. Check the repository on GitHub. No commits were sent.".into());
    }
    id.ok_or_else(|| "GitHub did not confirm the private repository. No commits were sent.".into())
}

fn confirmed_creation(response: Result<Value, String>, full: &str) -> Result<i64, String> {
    let result = response.map_err(|reason| {
        if reason.to_ascii_lowercase().contains("already exists") {
            format!("GitHub says {full} already exists. Check it or choose another name. No commits were sent.")
        } else {
            format!("GitHub did not confirm creation of {full}. Check that exact name on GitHub before retrying. No commits were sent.")
        }
    })?;
    private_destination(&result, full, None)
}

fn remember_pending(
    db: &Db,
    project: &str,
    full: &str,
    login: &str,
    id: i64,
) -> Result<(), String> {
    db.with(|c| {
        c.execute(
            "INSERT OR REPLACE INTO github_pending_links (project_id, full_name, login, created, repo_id)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project, full, login, now_ms(), id],
        )?;
        Ok(())
    }).map_err(|_| format!("GitHub created {full}, but the local link could not be saved. No commits were sent."))
}

fn private_installation(db: &Db, full: &str, id: i64) -> Result<Option<(String, i64)>, String> {
    db.with(|c| {
        c.query_row(
            "SELECT default_branch, installation_id FROM github_repos WHERE full_name = ?1 COLLATE NOCASE
             AND private = 1 AND repo_id = ?2",
            params![full, id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(Into::into)
    }).map_err(|_| format!("Could not check local access to {full}. No commits were sent."))
}

fn verify_publish_source(dir: &Path, branch: &str, head: &str) -> Result<(), String> {
    if selected_branch(dir, Some(branch)).is_err()
        || crate::evidence::head_commit(dir).as_deref() != Some(head)
        || !run_git(dir, &["remote"]).is_ok_and(|names| names.lines().all(|n| n != "origin"))
    {
        return Err(
            "The local branch or origin changed. Review this folder again. No commits were sent."
                .into(),
        );
    }
    Ok(())
}

fn link_published_repository(
    db: &Db,
    project: &str,
    dir: &Path,
    full: &str,
    id: i64,
    branch: &str,
) -> Result<(), String> {
    run_git(dir, &["remote", "add", "origin", &format!("{}/{full}.git", web_base())])
        .map_err(|_| format!("Sent commits to {full}, but could not link the local origin. Check the remote before retrying."))?;
    db.with(|c| {
        let tx = c.unchecked_transaction()?;
        tx.execute("DELETE FROM github_pending_links WHERE project_id = ?1 AND repo_id = ?2", params![project, id])?;
        tx.execute(
            "INSERT OR REPLACE INTO github_project_links (project_id, repo, default_branch, status, error, updated_at) VALUES (?1, ?2, ?3, 'ready', '', ?4)",
            params![project, full, branch, now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }).map_err(|_| format!("Sent commits to {full} and added origin, but could not save the local link. Refresh GitHub before retrying."))
}

pub async fn create_private_repo_for_project(
    db: &Db,
    vault: &SecretVault,
    project_id: &str,
    name: &str,
    local_dir: &Path,
) -> Result<Value, String> {
    let clean_name = name.trim();
    if !valid_new_repo_name(clean_name) {
        return Err(
            "Choose a GitHub name with letters, numbers, dashes, underscores or dots.".into(),
        );
    }
    let head = crate::evidence::head_commit(local_dir)
        .ok_or_else(|| "Make at least one local commit before sending to GitHub.".to_string())?;
    let source_branch = selected_branch(local_dir, None)?;
    if run_git(local_dir, &["remote"])
        .map_err(|e| e.to_string())?
        .lines()
        .any(|name| name == "origin")
    {
        return Err(
            "This project already has an origin. Its destination was left unchanged.".into(),
        );
    }
    let login = load_vault_json(vault, VAULT_USER_KEY)?
        .and_then(|u| u["login"].as_str().map(String::from))
        .ok_or_else(|| "Sign in with GitHub first.".to_string())?;
    let tok = user_token(vault).await?;
    let full = format!("{login}/{clean_name}");
    if !valid_repo(&full) {
        return Err("Sign in with GitHub again to check the destination account.".into());
    }
    let pending: Option<Option<i64>> = db
        .with(|c| {
            c.query_row(
                "SELECT repo_id FROM github_pending_links WHERE project_id = ?1 AND login = ?2
             AND full_name = ?3 COLLATE NOCASE",
                params![project_id, login, full],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
        })
        .map_err(|e| e.to_string())?;
    // Confirm exactly the requested name. Never send a different project's
    // history to an older pending repository, a public repo or a new suffix.
    let repo_id = if let Some(id) = pending {
        let id = id.ok_or("The previous link has no confirmed repository ID. Check GitHub and link the existing repository manually. No commits were sent.")?;
        let r = gh_call(
            reqwest::Method::GET,
            &format!("{}/repos/{full}", api_base()),
            Some(&tok),
            None,
        )
        .await?;
        private_destination(&r, &full, Some(id))?
    } else {
        let r = gh_call(
            reqwest::Method::POST, &format!("{}/user/repos", api_base()), Some(&tok),
            Some(json!({ "name": clean_name, "private": true, "description": "Created in VectoCode", "auto_init": false })),
        ).await;
        confirmed_creation(r, &full)?
    };
    remember_pending(db, project_id, &full, &login, repo_id)?;
    refresh_repos(db, vault).await.map_err(|_| {
        format!("GitHub confirmed {full}. Refresh repository access and retry with this same name. No commits were sent.")
    })?;
    let Some((default_branch, install)) = private_installation(db, &full, repo_id)? else {
        return Ok(json!({
            "repo": full,
            "state": "needs_allow",
            "allowUrl": format!("{}/settings/installations", web_base()),
        }));
    };
    if !valid_branch(&default_branch) {
        return Err("GitHub returned an invalid default branch. No commits were sent.".into());
    }
    let rtok = repo_token_with(vault, &full, install, true).await?;
    if let Err(error) = verify_publish_source(local_dir, &source_branch, &head) {
        revoke_token(&rtok).await;
        return Err(error);
    }
    let spec = format!("{head}:refs/heads/{default_branch}");
    let url = format!("{}/{full}.git", git_base());
    let pushed = run_github_git(
        Some(local_dir),
        &["push", "--quiet", "--", &url, &spec],
        &rtok,
    )
    .await;
    revoke_token(&rtok).await;
    pushed.map_err(push_failure)?;
    link_published_repository(db, project_id, local_dir, &full, repo_id, &default_branch)?;
    Ok(json!({ "repo": full, "state": "ready", "defaultBranch": default_branch }))
}

pub async fn repo_api(
    vault: &SecretVault,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, String> {
    let ok_path = path.starts_with("/repos/")
        && !path.contains("..")
        && !path.contains(char::is_whitespace)
        && !path.contains('#')
        && path.len() < 600;
    if !ok_path {
        return Err("Invalid GitHub repository API path.".into());
    }
    let tok = user_token(vault).await?;
    gh_call(method, &format!("{}{path}", api_base()), Some(&tok), body).await
}

fn available_reviews(result: Result<Value, String>) -> Option<Vec<Value>> {
    match result {
        Ok(Value::Array(rows))
            if rows
                .iter()
                .all(|p| p["number"].as_u64().is_some_and(|n| n > 0) && p["title"].is_string()) =>
        {
            Some(rows)
        }
        _ => None,
    }
}

pub async fn inspect_project_github(
    db: &Db,
    vault: &SecretVault,
    project_root: &Path,
) -> ProjectGitHubOverview {
    let owner_repo = selected_origin(project_root, None).ok();
    let remote_url = owner_repo
        .as_ref()
        .map(|repo| format!("{}/{repo}.git", web_base()));
    let branch = selected_branch(project_root, None).ok();
    let (ahead, behind) = branch
        .as_ref()
        .and_then(|branch| {
            run_git(
                project_root,
                &[
                    "rev-list",
                    "--left-right",
                    "--count",
                    &format!("refs/remotes/origin/{branch}...HEAD"),
                ],
            )
            .ok()
        })
        .and_then(|s| {
            let mut it = s.split_whitespace();
            let b = it.next()?.parse::<u32>().ok()?;
            let a = it.next()?.parse::<u32>().ok()?;
            Some((a, b))
        })
        .unwrap_or((0, 0));

    let st = status(db, vault);
    let connected = st["state"].as_str() == Some("connected");
    let Some(repo) = owner_repo.clone() else {
        let has_origin = run_git(project_root, &["remote"])
            .is_ok_and(|names| names.lines().any(|name| name == "origin"));
        return ProjectGitHubOverview {
            is_github: false,
            has_origin,
            reviews_available: false,
            connected,
            owner_repo: None,
            remote_url,
            branch,
            ahead,
            behind,
            pull_requests: Vec::new(),
            issues: Vec::new(),
            detail: if has_origin {
                "An existing origin points outside the supported GitHub destinations. Its address will stay unchanged.".into()
            } else {
                "This folder has no GitHub origin.".into()
            },
        };
    };

    if is_test_adapter_mode() {
        return ProjectGitHubOverview {
            is_github: true,
            has_origin: true,
            reviews_available: true,
            connected: true,
            owner_repo: Some(repo.clone()),
            remote_url,
            branch,
            ahead,
            behind,
            pull_requests: vec![GitHubPullRequest {
                number: 1,
                title: "Polish UI layout".into(),
                state: "open".into(),
                draft: false,
                author: "octo-demo".into(),
                head_branch: "feat/ui-polish".into(),
                base_branch: "main".into(),
                url: format!("{}/{repo}/pull/1", web_base()),
                updated_at: "2026-12-10T12:00:00Z".into(),
            }],
            issues: vec![GitHubIssue {
                number: 2,
                title: "Verify desktop shortcuts".into(),
                state: "open".into(),
                author: "octo-demo".into(),
                labels: vec!["enhancement".into()],
                url: format!("{}/{repo}/issues/2", web_base()),
                updated_at: "2026-12-09T10:00:00Z".into(),
            }],
            detail: format!("Connected to {repo}"),
        };
    }

    if !connected {
        return ProjectGitHubOverview {
            is_github: true,
            has_origin: true,
            reviews_available: false,
            connected: false,
            owner_repo: Some(repo),
            remote_url,
            branch,
            ahead,
            behind,
            pull_requests: Vec::new(),
            issues: Vec::new(),
            detail: "Connect GitHub in Settings to view pull requests and issues.".into(),
        };
    }

    let pulls_path = format!("/repos/{repo}/pulls?state=open&per_page=15");
    let issues_path = format!("/repos/{repo}/issues?state=open&per_page=20");
    let (prs_res, issues_res) = tokio::join!(
        repo_api(vault, reqwest::Method::GET, &pulls_path, None),
        repo_api(vault, reqwest::Method::GET, &issues_path, None)
    );

    let reviews = available_reviews(prs_res);
    let reviews_available = reviews.is_some();
    let pull_requests = reviews
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| {
            Some(GitHubPullRequest {
                number: p["number"].as_u64()?,
                title: p["title"].as_str().unwrap_or("").to_string(),
                state: p["state"].as_str().unwrap_or("open").to_string(),
                draft: p["draft"].as_bool().unwrap_or(false),
                author: p["user"]["login"].as_str().unwrap_or("").to_string(),
                head_branch: p["head"]["ref"].as_str().unwrap_or("").to_string(),
                base_branch: p["base"]["ref"].as_str().unwrap_or("").to_string(),
                url: p["html_url"].as_str().unwrap_or("").to_string(),
                updated_at: p["updated_at"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect();

    let issues = issues_res
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.get("pull_request").is_none())
        .filter_map(|i| {
            Some(GitHubIssue {
                number: i["number"].as_u64()?,
                title: i["title"].as_str().unwrap_or("").to_string(),
                state: i["state"].as_str().unwrap_or("open").to_string(),
                author: i["user"]["login"].as_str().unwrap_or("").to_string(),
                labels: i["labels"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|l| l["name"].as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
                url: i["html_url"].as_str().unwrap_or("").to_string(),
                updated_at: i["updated_at"].as_str().unwrap_or("").to_string(),
            })
        })
        .collect();

    ProjectGitHubOverview {
        is_github: true,
        has_origin: true,
        reviews_available,
        connected: true,
        owner_repo: Some(repo.clone()),
        remote_url,
        branch,
        ahead,
        behind,
        pull_requests,
        issues,
        detail: format!("Connected to {repo}"),
    }
}

fn review_receipt(response: Result<Value, String>) -> Result<(u64, Value), String> {
    let v = response.map_err(|_| {
        "GitHub did not confirm this review. Check open reviews before retrying.".to_string()
    })?;
    let number = v["number"].as_u64().filter(|n| *n > 0).ok_or_else(|| {
        "GitHub did not confirm the review number. Check existing reviews before retrying."
            .to_string()
    })?;
    Ok((number, v))
}

fn verify_review_head(remote: &Value, branch: &str, expected_sha: &str) -> Result<(), String> {
    if remote["ref"].as_str() != Some(&format!("refs/heads/{branch}"))
        || remote["object"]["type"].as_str() != Some("commit")
        || remote["object"]["sha"].as_str() != Some(expected_sha)
    {
        return Err("The published branch changed or could not be verified. Refresh it before requesting a review.".into());
    }
    Ok(())
}

pub async fn create_pull_request(
    project_root: &Path,
    vault: &SecretVault,
    req: CreatePrRequest,
    attribution_footer: Option<&str>,
) -> Result<GitHubPullRequest, String> {
    let title = req.title.trim();
    if title.is_empty() {
        return Err("Pull request title is required.".into());
    }
    let owner_repo = selected_origin(project_root, req.owner_repo.as_deref())?;
    let head = selected_branch(project_root, req.head.as_deref())?;
    let base = req
        .base
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("main")
        .to_string();
    if !valid_branch(&base) || head == base {
        return Err("Choose a different valid target branch for this review.".into());
    }
    let published = run_git(
        project_root,
        &[
            "rev-parse",
            "--verify",
            &format!("refs/remotes/origin/{head}^{{commit}}"),
        ],
    )
    .map_err(|_| format!("Push '{head}' to GitHub before opening a review request."))?;
    if crate::evidence::head_commit(project_root).as_deref() != Some(published.trim()) {
        return Err(
            "The local and published commits differ. Sync this branch before opening a review."
                .into(),
        );
    }
    let mut body = req.body.trim().to_string();
    if let Some(footer) = attribution_footer.map(str::trim).filter(|s| !s.is_empty())
        && !body.contains(footer)
    {
        if !body.is_empty() {
            body.push_str("\n\n---\n");
        }
        body.push_str(footer);
    }
    if is_test_adapter_mode() {
        return Ok(GitHubPullRequest {
            number: 99,
            title: title.to_string(),
            state: "open".into(),
            draft: req.draft.unwrap_or(false),
            author: "octo-demo".into(),
            head_branch: head,
            base_branch: base,
            url: format!("{}/{owner_repo}/pull/99", web_base()),
            updated_at: chrono::Utc::now().to_rfc3339(),
        });
    }
    // The local tracking ref may predate another contributor's push. Read
    // the current remote ref before posting, then recheck the selected copy.
    let remote = repo_api(
        vault,
        reqwest::Method::GET,
        &format!("/repos/{owner_repo}/git/ref/heads/{head}"),
        None,
    )
    .await?;
    verify_review_head(&remote, &head, published.trim())?;
    selected_branch(project_root, Some(&head))?;
    selected_origin(project_root, Some(&owner_repo))?;
    if crate::evidence::head_commit(project_root).as_deref() != Some(published.trim()) {
        return Err(
            "The local branch moved. Review the latest changes before requesting a review.".into(),
        );
    }
    let v = repo_api(
        vault,
        reqwest::Method::POST,
        &format!("/repos/{owner_repo}/pulls"),
        Some(json!({
            "title": title,
            "body": body,
            "head": head,
            "base": base,
            "draft": req.draft.unwrap_or(false),
        })),
    )
    .await;
    let (number, v) = review_receipt(v)?;
    Ok(GitHubPullRequest {
        number,
        title: v["title"].as_str().unwrap_or(title).to_string(),
        state: v["state"].as_str().unwrap_or("open").to_string(),
        draft: v["draft"].as_bool().unwrap_or(false),
        author: v["user"]["login"].as_str().unwrap_or("").to_string(),
        head_branch: v["head"]["ref"].as_str().unwrap_or("").to_string(),
        base_branch: v["base"]["ref"].as_str().unwrap_or(&base).to_string(),
        url: v["html_url"].as_str().unwrap_or("").to_string(),
        updated_at: v["updated_at"].as_str().unwrap_or("").to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Json, Router,
        extract::Path as AxPath,
        http::StatusCode,
        response::IntoResponse,
        routing::{get, post},
    };
    use rsa::RsaPrivateKey;
    use rsa::pkcs1::EncodeRsaPrivateKey;
    use rsa::signature::Verifier;

    #[tokio::test]
    async fn offline_clone_refuses_existing_folders_and_preserves_incomplete_work() {
        let _adapter = crate::adapters::override_test_adapter_mode(true);
        let temp = std::env::temp_dir().join(format!("vc-clone-{}", uuid::Uuid::new_v4()));
        let dir = temp.join("copy");
        let vault = SecretVault::new(temp.join("data"), true);
        let db = Db::open_in_memory(&temp).unwrap();
        assert_eq!(
            clone_and_heal(&db, &vault, "demo/project", &dir)
                .await
                .unwrap(),
            "main"
        );
        let head = crate::evidence::head_commit(&dir).unwrap();
        std::fs::write(dir.join("notes"), "keep").unwrap();
        assert!(
            clone_and_heal(&db, &vault, "other/project", &dir)
                .await
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(dir.join("notes")).unwrap(), "keep");
        assert_eq!(crate::evidence::head_commit(&dir).unwrap(), head);
        let partial = temp.join("partial");
        std::fs::create_dir(&partial).unwrap();
        run_git(&partial, &["init", "-b", "main"]).unwrap();
        std::fs::write(partial.join("notes"), "unfinished").unwrap();
        assert!(
            ensure_first_commit_after_clone(&partial, "main", &vault)
                .await
                .is_err()
        );
        assert!(crate::evidence::head_commit(&partial).is_none());
        std::fs::remove_file(partial.join("notes")).unwrap();
        std::fs::write(partial.join(".git/index.lock"), "busy").unwrap();
        assert!(
            ensure_first_commit_after_clone(&partial, "main", &vault)
                .await
                .is_err()
        );
        assert!(crate::evidence::head_commit(&partial).is_none());
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn uncertain_delivery_and_stale_reviews_require_a_remote_check() {
        assert_eq!(available_reviews(Ok(json!([]))), Some(vec![]));
        assert!(available_reviews(Err("connection lost".into())).is_none());
        assert!(available_reviews(Ok(json!([{"title":"Missing number"}]))).is_none());
        for response in [
            Err("connection lost".into()),
            Ok(Value::Null),
            Ok(json!({"number": 0})),
        ] {
            assert!(
                review_receipt(response)
                    .unwrap_err()
                    .contains("before retrying")
            );
        }
        assert_eq!(review_receipt(Ok(json!({"number": 11}))).unwrap().0, 11);
        let expected = "1".repeat(40);
        let mut remote =
            json!({"ref":"refs/heads/feature/test","object":{"type":"commit","sha":expected}});
        assert!(verify_review_head(&remote, "feature/test", &expected).is_ok());
        remote["object"]["sha"] = json!("2".repeat(40));
        assert!(verify_review_head(&remote, "feature/test", &expected).is_err());
        assert!(verify_review_head(&Value::Null, "feature/test", &expected).is_err());
        for message in [
            "GitHub timed out while transferring files.",
            "RPC failed",
            "connection lost",
        ] {
            let reason = push_failure(message.to_owned());
            assert!(reason.contains("status unknown") && reason.contains("before trying again"));
        }
    }

    #[tokio::test]
    async fn offline_publication_guards_and_partial_clone_state_are_preserved() {
        let _adapter = crate::adapters::override_test_adapter_mode(true);
        let temp = std::env::temp_dir().join(format!("vc-offline-github-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp).unwrap();
        let vault = SecretVault::new(temp.join("fixture"), true);
        let db = Db::open_in_memory(&temp).unwrap();
        let state = new_state("signin");
        assert!(
            handle_callback(&db, &vault, "", &state)
                .await
                .unwrap_err()
                .contains("no authorization code")
        );
        run_git(&temp, &["init", "-b", "main"]).unwrap();
        assert!(
            create_private_repo_for_project(&db, &vault, "project", "new", &temp)
                .await
                .unwrap_err()
                .contains("local commit")
        );
        ensure_first_commit_after_clone(&temp, "main", &vault)
            .await
            .unwrap();
        run_git(
            &temp,
            &["remote", "add", "origin", "https://example.invalid/fixture"],
        )
        .unwrap();
        assert!(
            create_private_repo_for_project(&db, &vault, "project", "new", &temp)
                .await
                .unwrap_err()
                .contains("already has an origin")
        );
        assert!(
            complete_page(
                &json!({"installations":[],"total_count":1}),
                "installations",
                1,
                1
            )
            .is_err()
        );
        assert!(complete_page(&json!({"total_count":1}), "repositories", 1, 2).is_err());
        let row = |id: &str| (id.to_owned(), 42, true, "main".into(), String::new(), 9);
        cache_repositories(&db, &[row("fake/first")]).unwrap();
        assert!(
            push_work_branch(&db, &vault, &temp, "fake/first", "main")
                .await
                .unwrap_err()
                .contains("feature branch")
        );
        db.with(|c|{c.execute_batch("CREATE TRIGGER simulate_cache_failure BEFORE INSERT ON github_repos BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;")?; Ok(())}).unwrap();
        assert!(cache_repositories(&db, &[row("fake/next")]).is_err());
        assert_eq!(list_repos(&db, "")[0]["fullName"], "fake/first");
        let partial = temp.join("partial");
        std::fs::create_dir(&partial).unwrap();
        run_git(&partial, &["init", "-b", "main"]).unwrap();
        std::fs::write(partial.join("notes"), "still here").unwrap();
        assert!(incomplete_clone(&partial, "interrupted").contains("partial"));
        assert_eq!(
            std::fs::read_to_string(partial.join("notes")).unwrap(),
            "still here"
        );
        #[cfg(unix)]
        {
            let broken = temp.join("occupied");
            std::os::unix::fs::symlink(temp.join("missing"), &broken).unwrap();
            assert!(
                clone_and_heal(&db, &vault, "fake/first", &broken)
                    .await
                    .is_err()
            );
            assert!(broken.is_symlink());
        }
        // A remote ref alone must prevent bootstrapping an unrelated history.
        let no_head = temp.join("missing-head");
        std::fs::create_dir(&no_head).unwrap();
        run_git(&no_head, &["init", "-b", "other"]).unwrap();
        run_git(
            &no_head,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@local",
                "commit",
                "--allow-empty",
                "-m",
                "Other branch",
            ],
        )
        .unwrap();
        run_git(
            &no_head,
            &["update-ref", "refs/remotes/origin/other", "HEAD"],
        )
        .unwrap();
        run_git(&no_head, &["symbolic-ref", "HEAD", "refs/heads/unborn"]).unwrap();
        run_git(&no_head, &["update-ref", "-d", "refs/heads/other"]).unwrap();
        assert!(
            run_git(&no_head, &["status", "--porcelain"])
                .unwrap()
                .is_empty()
        );
        assert!(
            ensure_first_commit_after_clone(&no_head, "main", &vault)
                .await
                .is_err()
        );
        assert!(crate::evidence::head_commit(&no_head).is_none());
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn private_publication_stops_at_each_unconfirmed_boundary() {
        let _adapter = crate::adapters::override_test_adapter_mode(true);
        let dir = std::env::temp_dir().join(format!("vc-publish-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let db = Db::open_in_memory(&dir).unwrap();
        let full = "fake/private";
        let failed = confirmed_creation(Err("Repository already exists".into()), full).unwrap_err();
        assert!(failed.contains(full) && failed.contains("already exists"));
        let lost = confirmed_creation(Err("connection lost".into()), full).unwrap_err();
        assert!(lost.contains("before retrying"));
        let id = confirmed_creation(
            Ok(json!({"id": 123, "private": true, "full_name": full})),
            full,
        )
        .unwrap();
        remember_pending(&db, "p", full, "fake", id).unwrap();
        assert!(private_installation(&db, full, id).unwrap().is_none());
        let pending: i64 = db
            .with(|c| {
                c.query_row(
                    "SELECT repo_id FROM github_pending_links WHERE project_id='p'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .unwrap();
        assert_eq!(pending, id);
        cache_repositories(
            &db,
            &[(full.into(), id, true, "main".into(), String::new(), 9)],
        )
        .unwrap();
        assert_eq!(
            private_installation(&db, full, id).unwrap(),
            Some(("main".to_owned(), 9))
        );
        assert!(private_installation(&db, full, id + 1).unwrap().is_none());

        run_git(&dir, &["init", "-b", "main"]).unwrap();
        let commit = || {
            run_git(
                &dir,
                &[
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@local",
                    "commit",
                    "--allow-empty",
                    "-m",
                    "Local change",
                ],
            )
            .unwrap()
        };
        commit();
        let original = crate::evidence::head_commit(&dir).unwrap();
        verify_publish_source(&dir, "main", &original).unwrap();
        commit();
        assert!(verify_publish_source(&dir, "main", &original).is_err());
        run_git(
            &dir,
            &[
                "remote",
                "add",
                "origin",
                "https://example.invalid/original",
            ],
        )
        .unwrap();
        assert!(
            link_published_repository(&db, "p", &dir, full, id, "main")
                .unwrap_err()
                .contains("Sent commits")
        );
        assert_eq!(
            run_git(&dir, &["remote", "get-url", "origin"])
                .unwrap()
                .trim(),
            "https://example.invalid/original"
        );

        // The local file store is broken. Do not clear the connected repository list.
        let local = dir.join("local");
        std::fs::create_dir(&local).unwrap();
        let vault = SecretVault::new(local.clone(), true);
        std::fs::write(local.join("vault.enc"), "unreadable fixture").unwrap();
        assert!(disconnect(&db, &vault).is_err());
        assert_eq!(list_repos(&db, "")[0]["fullName"], full);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_rejected_push_requires_review_instead_of_a_history_rewrite() {
        for cause in ["rejected", "non-fast-forward", "fetch first", "stale"] {
            assert!(push_failure(cause.into()).contains("Fetch and review"));
        }
        assert_eq!(push_failure("Access denied".into()), "Access denied");
    }

    #[test]
    fn private_destination_requires_the_same_account_repository_and_visibility() {
        let pending = json!({"id": 17, "full_name": "Studio/Spaces", "private": true});
        assert_eq!(
            private_destination(&pending, "studio/spaces", None).unwrap(),
            17
        );
        assert_eq!(
            private_destination(&pending, "studio/spaces", Some(17)).unwrap(),
            17
        );
        assert!(private_destination(&pending, "studio/spaces-2", Some(17)).is_err());
        assert!(private_destination(&pending, "other/spaces", Some(17)).is_err());
        assert!(private_destination(&pending, "studio/spaces", Some(21)).is_err());
        let mut changed = pending;
        changed["private"] = json!(false);
        assert!(private_destination(&changed, "studio/spaces", Some(17)).is_err());
        changed["private"] = Value::Null;
        assert!(private_destination(&changed, "studio/spaces", Some(17)).is_err());
    }

    #[test]
    fn github_connection_callbacks_are_one_use_and_bound_to_the_operation() {
        let state = new_state("signin");
        assert!(!take_state("manifest", &state));
        assert!(take_state("signin", &state));
        assert!(!take_state("signin", &state));
        let slug = new_state("manifest");
        store_launch(&slug, "action", "fixture");
        assert!(take_launch(&slug).is_some());
        assert!(take_launch(&slug).is_none());
    }

    #[test]
    fn selected_branch_update_preserves_local_edits_and_never_moves_the_main_copy() {
        let temp = std::env::temp_dir().join(format!("vc-branch-{}", uuid::Uuid::new_v4()));
        let main = temp.join("main");
        let copy = temp.join("copy");
        std::fs::create_dir_all(&main).unwrap();
        run_git(&main, &["init", "-b", "main"]).unwrap();
        run_git(&main, &["config", "user.name", "Fixture"]).unwrap();
        run_git(&main, &["config", "user.email", "fixture@local"]).unwrap();
        std::fs::write(main.join(".gitignore"), "local.txt\n").unwrap();
        run_git(&main, &["add", "."]).unwrap();
        run_git(&main, &["commit", "-m", "Base"]).unwrap();
        let start = crate::evidence::head_commit(&main).unwrap();
        run_git(
            &main,
            &["worktree", "add", "-b", "feature", copy.to_str().unwrap()],
        )
        .unwrap();

        // A local tracking ref simulates the result of a completed fetch.
        std::fs::write(main.join("new.txt"), "incoming").unwrap();
        run_git(&main, &["add", "."]).unwrap();
        run_git(&main, &["commit", "-m", "Other work"]).unwrap();
        run_git(
            &main,
            &["update-ref", "refs/remotes/origin/feature", "HEAD"],
        )
        .unwrap();
        let next = crate::evidence::head_commit(&main).unwrap();
        std::fs::write(copy.join("notes.txt"), "mine").unwrap();
        assert!(finish_branch_update(&copy, "main", &start).is_err());
        assert!(
            finish_branch_update(&copy, "feature", &start)
                .unwrap()
                .contains("left in place")
        );
        assert_eq!(
            crate::evidence::head_commit(&copy).as_deref(),
            Some(start.as_str())
        );
        std::fs::remove_file(copy.join("notes.txt")).unwrap();
        finish_branch_update(&copy, "feature", &start).unwrap();
        assert_eq!(
            std::fs::read_to_string(copy.join("new.txt")).unwrap(),
            "incoming"
        );
        assert_eq!(
            crate::evidence::head_commit(&main).as_deref(),
            Some(next.as_str())
        );

        std::fs::write(copy.join("local.txt"), "ignored extra").unwrap();
        std::fs::write(main.join("local.txt"), "incoming").unwrap();
        run_git(&main, &["add", "-f", "local.txt"]).unwrap();
        run_git(&main, &["commit", "-m", "Would overwrite ignored file"]).unwrap();
        run_git(
            &main,
            &["update-ref", "refs/remotes/origin/feature", "HEAD"],
        )
        .unwrap();
        assert!(finish_branch_update(&copy, "feature", &next).is_err());
        assert_eq!(
            std::fs::read_to_string(copy.join("local.txt")).unwrap(),
            "ignored extra"
        );
        assert_eq!(crate::evidence::head_commit(&copy), Some(next));
        std::fs::remove_file(copy.join("local.txt")).unwrap();
        run_git(&copy, &["commit", "--allow-empty", "-m", "Local work"]).unwrap();
        let divergent = crate::evidence::head_commit(&copy).unwrap();
        assert!(finish_branch_update(&copy, "feature", &divergent).is_err());
        assert_eq!(crate::evidence::head_commit(&copy), Some(divergent));
        std::fs::remove_dir_all(temp).unwrap();
    }

    #[test]
    fn validates_repos_branches_identities_and_remote_urls() {
        assert!(valid_repo("acme-test/coaching-site"));
        assert!(!valid_repo("../../etc"));
        assert!(!valid_repo("bad/a/b"));
        assert!(valid_branch("feat/ui-polish"));
        assert!(!valid_branch("-f"));
        assert!(!valid_branch("a..b"));
        assert_eq!(
            parse_github_owner_repo("https://github.com/octo-org/demo.git").as_deref(),
            Some("octo-org/demo")
        );
        assert_eq!(
            parse_github_owner_repo("git@github.com:octo-org/demo.git").as_deref(),
            Some("octo-org/demo")
        );
        assert_eq!(parse_github_owner_repo("https://gitlab.com/a/b"), None);
        assert_eq!(
            identity_of("octo-test", Some("4242")),
            Some((
                "octo-test".into(),
                "4242+octo-test@users.noreply.github.com".into()
            ))
        );
        assert_eq!(clean_login("bad login"), None);
    }

    #[test]
    fn app_jwt_and_manifest_and_git_config_security() {
        let mut rng = rand_core::OsRng;
        let key = RsaPrivateKey::new(&mut rng, 2048).unwrap();
        let pem = key
            .to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string();
        let jwt = app_jwt(&pem, "42", 1_000_000).unwrap();
        let parts: Vec<&str> = jwt.split('.').collect();
        assert_eq!(parts.len(), 3);
        let ver = rsa::pkcs1v15::VerifyingKey::<sha2::Sha256>::new(key.to_public_key());
        let sig = rsa::pkcs1v15::Signature::try_from(
            URL_SAFE_NO_PAD.decode(parts[2]).unwrap().as_slice(),
        )
        .unwrap();
        assert!(
            ver.verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
                .is_ok()
        );

        let m = manifest("http://127.0.0.1:43127", "ab12");
        assert_eq!(m["name"], "VectoCode ab12");
        assert_eq!(
            m["redirect_url"],
            "http://127.0.0.1:43127/api/github/created"
        );
        assert_eq!(
            m["callback_urls"][0],
            "http://127.0.0.1:43127/api/github/callback"
        );
        assert_eq!(
            m["hook_attributes"]["url"],
            "https://example.com/vectocode-disabled-hook"
        );
        assert_eq!(m["hook_attributes"]["active"], false);

        let pub_m = manifest("https://demo.vectocode.dev", "cd34");
        assert_eq!(
            pub_m["hook_attributes"]["url"],
            "https://demo.vectocode.dev/api/github/hook"
        );

        store_launch(
            "st_launch_1",
            "https://github.com/settings/apps/new",
            "{\"name\":\"test\"}",
        );
        assert_eq!(
            take_launch("st_launch_1"),
            Some((
                "https://github.com/settings/apps/new".to_string(),
                "{\"name\":\"test\"}".to_string()
            ))
        );
        assert!(take_launch("st_launch_1").is_none());

        let st = new_state("signin");
        assert!(!take_state("manifest", &st));
        assert!(take_state("signin", &st));
        assert!(!take_state("signin", &st));

        let c = git_config("https://github.com", "ghs_secret_123");
        let h = c.iter().find(|(k, _)| k.ends_with(".extraheader")).unwrap();
        assert_eq!(h.0, "http.https://github.com/.extraheader");
        let err = clean_error("fatal: ghs_secret_123 denied", "ghs_secret_123");
        assert!(!err.contains("ghs_secret_123"));
    }

    #[tokio::test]
    async fn full_github_manifest_oauth_clone_push_and_pr_roundtrip() {
        let tmp = std::env::temp_dir().join(format!("vc-gh-rt-{}", hex_rand(4)));
        std::fs::create_dir_all(tmp.join("data")).unwrap();

        let bare = tmp.join("git").join("octo-test").join("demo-site.git");
        std::fs::create_dir_all(&bare).unwrap();
        run_git(&bare, &["init", "--quiet", "--bare", "-b", "main"]).unwrap();
        let seed = tmp.join("seed");
        std::fs::create_dir_all(&seed).unwrap();
        run_git(&seed, &["init", "--quiet", "-b", "main"]).unwrap();
        std::fs::write(seed.join("README.md"), "# Demo\n").unwrap();
        run_git(&seed, &["add", "."]).unwrap();
        run_git(
            &seed,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--quiet",
                "-m",
                "init",
            ],
        )
        .unwrap();
        run_git(&seed, &["push", "--quiet", bare.to_str().unwrap(), "main"]).unwrap();

        let mut rng = rand_core::OsRng;
        let pem = RsaPrivateKey::new(&mut rng, 2048)
            .unwrap()
            .to_pkcs1_pem(rsa::pkcs8::LineEnding::LF)
            .unwrap()
            .to_string();

        let fake_router = Router::new()
            .route(
                "/app-manifests/{code}/conversions",
                post(move |AxPath(code): AxPath<String>| {
                    let pem = pem.clone();
                    async move {
                        if code == "good" {
                            Json(json!({
                                "id": 42,
                                "slug": "vectocode-test",
                                "client_id": "Iv1.test",
                                "client_secret": "sec_test",
                                "pem": pem,
                                "name": "VectoCode test"
                            }))
                            .into_response()
                        } else {
                            (StatusCode::NOT_FOUND, Json(json!({ "message": "Not Found" })))
                                .into_response()
                        }
                    }
                }),
            )
            .route(
                "/login/oauth/access_token",
                post(|| async {
                    Json(json!({
                        "access_token": "ghu_user_tok",
                        "expires_in": 28800,
                        "refresh_token": "ghr_ref_tok"
                    }))
                }),
            )
            .route(
                "/user",
                get(|| async {
                    Json(json!({ "login": "octo-test", "id": 77, "avatar_url": "" }))
                }),
            )
            .route(
                "/user/installations",
                get(|| async { Json(json!({ "installations": [{ "id": 9 }] })) }),
            )
            .route(
                "/user/installations/{id}/repositories",
                get(|| async {
                    Json(json!({
                        "repositories": [
                            { "full_name": "octo-test/demo-site", "id": 1, "private": true, "default_branch": "main", "pushed_at": "2026-12-10T10:00:00Z" }
                        ]
                    }))
                }),
            )
            .route(
                "/app/installations/{id}/access_tokens",
                post(|| async { Json(json!({ "token": "ghs_repo_short" })) }),
            )
            .route(
                "/repos/octo-test/demo-site/pulls",
                get(|| async { Json(json!([])) }).post(|Json(b): Json<Value>| async move {
                    (
                        StatusCode::CREATED,
                        Json(json!({
                            "number": 12,
                            "title": b["title"],
                            "state": "open",
                            "draft": false,
                            "user": { "login": "octo-test" },
                            "head": { "ref": b["head"] },
                            "base": { "ref": b["base"] },
                            "html_url": "https://github.com/octo-test/demo-site/pull/12",
                            "updated_at": "2026-12-10T10:00:00Z"
                        })),
                    )
                }),
            )
            .route("/repos/octo-test/demo-site/issues", get(|| async { Json(json!([])) }));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fake_url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            let _ = axum::serve(listener, fake_router).await;
        });

        let prev_web = std::env::var("GITHUB_WEB_URL").ok();
        let prev_api = std::env::var("GITHUB_API_URL").ok();
        let prev_git = std::env::var("GITHUB_GIT_URL").ok();
        unsafe {
            std::env::set_var("GITHUB_WEB_URL", &fake_url);
            std::env::set_var("GITHUB_API_URL", &fake_url);
            std::env::set_var(
                "GITHUB_GIT_URL",
                format!("file://{}", tmp.join("git").display()),
            );
        }

        let db = Db::open_in_dir(&tmp.join("data")).unwrap();
        let vault = SecretVault::new(tmp.join("data"), true);
        assert_eq!(status(&db, &vault)["state"], "not_set_up");

        let s = setup(&vault, "http://127.0.0.1:43127").unwrap();
        let mstate = s["state"].as_str().unwrap().to_string();
        let install_url = handle_created(&vault, "good", &mstate).await.unwrap();
        assert!(install_url.contains("installations/new?state="));

        let sign_st = install_url.split("state=").nth(1).unwrap();
        handle_callback(&db, &vault, "abc", sign_st).await.unwrap();
        let connected = status(&db, &vault);
        assert_eq!(connected["state"], "connected");
        assert_eq!(connected["login"], "octo-test");
        assert_eq!(list_repos(&db, "demo").len(), 1);

        let dest = tmp.join("clone-demo");
        let def = clone_and_heal(&db, &vault, "octo-test/demo-site", &dest)
            .await
            .unwrap();
        assert_eq!(def, "main");
        assert!(dest.join("README.md").exists());

        run_git(&dest, &["checkout", "-b", "feat/work"]).unwrap();
        std::fs::write(dest.join("app.txt"), "hello\n").unwrap();
        run_git(&dest, &["add", "."]).unwrap();
        run_git(
            &dest,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-m",
                "feat",
            ],
        )
        .unwrap();
        push_work_branch(&db, &vault, &dest, "octo-test/demo-site", "feat/work")
            .await
            .unwrap();
        assert!(
            push_work_branch(&db, &vault, &dest, "octo-test/demo-site", "main")
                .await
                .is_err()
        );

        disconnect(&db, &vault).unwrap();
        assert_eq!(status(&db, &vault)["state"], "needs_sign_in");

        unsafe {
            match prev_web {
                Some(v) => std::env::set_var("GITHUB_WEB_URL", v),
                None => std::env::remove_var("GITHUB_WEB_URL"),
            }
            match prev_api {
                Some(v) => std::env::set_var("GITHUB_API_URL", v),
                None => std::env::remove_var("GITHUB_API_URL"),
            }
            match prev_git {
                Some(v) => std::env::set_var("GITHUB_GIT_URL", v),
                None => std::env::remove_var("GITHUB_GIT_URL"),
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

pub mod inbox;
