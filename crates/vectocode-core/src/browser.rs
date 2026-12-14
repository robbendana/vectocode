//! Real local Chromium CDP browser engine with live HiDPI PNG screencast streaming,
//! interactive mouse/keyboard/scroll forwarding, computer-use snapshot/action APIs,
//! safety policy guardrails, SSRF web-fetch check, and domain-locked Vault login autofill.

use crate::adapters::{kill_process_tree_by_pid, kill_process_tree_by_pid_async};
use crate::passwords::{host_matches_url, host_of, reveal_secret};
use crate::vault::SecretVault;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};
use thiserror::Error;
use tokio::process::{Child, Command};
use tokio::sync::{Mutex as AsyncMutex, RwLock as AsyncRwLock, broadcast, mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message as TungMsg;
use url::Url;

#[cfg(windows)]
mod win_job {
    use std::ffi::c_void;
    use std::os::windows::io::RawHandle;

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS: i32 = 9;

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct JobObjectExtendedLimitInformation {
        basic_limit_information: JobObjectBasicLimitInformation,
        io_info: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    unsafe extern "system" {
        fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> *mut c_void;
        fn SetInformationJobObject(
            h_job: *mut c_void,
            job_object_information_class: i32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn AssignProcessToJobObject(h_job: *mut c_void, h_process: *mut c_void) -> i32;
        fn TerminateJobObject(h_job: *mut c_void, u_exit_code: u32) -> i32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub struct JobGuard(*mut c_void);

    // SAFETY: Win32 Job Object handles are kernel handles safe to send/sync and closed once.
    unsafe impl Send for JobGuard {}
    unsafe impl Sync for JobGuard {}

    impl JobGuard {
        pub fn attach(process_handle: RawHandle) -> Option<Self> {
            unsafe {
                let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                let mut info = JobObjectExtendedLimitInformation::default();
                info.basic_limit_information.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let ok = SetInformationJobObject(
                    job,
                    JOB_OBJECT_EXTENDED_LIMIT_INFORMATION_CLASS,
                    (&info as *const JobObjectExtendedLimitInformation).cast::<c_void>(),
                    std::mem::size_of::<JobObjectExtendedLimitInformation>() as u32,
                );
                if ok == 0 {
                    CloseHandle(job);
                    return None;
                }
                if AssignProcessToJobObject(job, process_handle.cast::<c_void>()) == 0 {
                    CloseHandle(job);
                    return None;
                }
                Some(Self(job))
            }
        }

        pub fn terminate(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    TerminateJobObject(self.0, 1);
                    CloseHandle(self.0);
                }
                self.0 = std::ptr::null_mut();
            }
        }
    }

    impl Drop for JobGuard {
        fn drop(&mut self) {
            self.terminate();
        }
    }
}

const RISKY_WORDS: &[&str] = &[
    "send",
    "submit",
    "post",
    "publish",
    "pay",
    "buy",
    "purchase",
    "order",
    "checkout",
    "check out",
    "delete",
    "remove",
    "confirm",
    "transfer",
    "tweet",
    "reply",
    "share",
    "book",
    "subscribe",
    "sign up",
    "register",
    "donate",
    "accept",
    "approve",
    "invite",
    "comment",
    "apply",
    "upload",
    "enviar",
    "publicar",
    "pagar",
    "comprar",
    "pedido",
    "eliminar",
    "borrar",
    "confirmar",
    "transferir",
    "responder",
    "compartir",
    "reservar",
    "suscribir",
    "aceptar",
    "aprobar",
    "invitar",
    "comentar",
    "solicitar",
    "registrar",
    "trial",
    "upgrade",
    "membership",
    "suscribirse",
    "registrarse",
    "contratar",
    "place order",
    "pay now",
    "activate",
];

const FINANCIAL_HOSTS: &[&str] = &[
    "paypal.com",
    "stripe.com",
    "wise.com",
    "coinbase.com",
    "robinhood.com",
    "mercadopago.com",
    "mercadopago.com.mx",
    "chase.com",
    "bankofamerica.com",
    "wellsfargo.com",
    "citi.com",
    "citibank.com",
    "capitalone.com",
    "americanexpress.com",
    "bbva.mx",
    "bbva.com",
    "santander.com",
    "santander.com.mx",
    "banorte.com",
    "hsbc.com",
    "schwab.com",
    "fidelity.com",
    "vanguard.com",
    "kraken.com",
    "binance.com",
    "venmo.com",
    "cash.app",
];

#[derive(Debug, Error)]
pub enum BrowserError {
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    Blocked(String),
    #[error("{0}")]
    Unavailable(String),
    #[error("browser engine error: {0}")]
    Engine(String),
}

pub type BrowserResult<T> = Result<T, BrowserError>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserVerdict {
    Allow,
    Ask(String),
    Deny(String),
}

fn is_financial_host(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    !h.is_empty()
        && FINANCIAL_HOSTS
            .iter()
            .any(|f| h == *f || h.ends_with(&format!(".{f}")))
}

fn label_is_risky(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    !lower.is_empty() && RISKY_WORDS.iter().any(|w| lower.contains(w))
}

/// Evaluates an automated computer-use browser action against VectoCode safety rules.
pub fn evaluate_browser_action(
    action: &str,
    target_label: &str,
    page_url: &str,
    input_type: &str,
    is_search_focused: bool,
) -> BrowserVerdict {
    let act = action.trim().to_ascii_lowercase();
    let host = host_of(page_url);
    let site_label = if host.is_empty() {
        "this page".to_string()
    } else {
        host.clone()
    };

    if is_financial_host(&host)
        && matches!(
            act.as_str(),
            "click"
                | "click_ref"
                | "dblclick"
                | "tap"
                | "type"
                | "type_ref"
                | "fill"
                | "press"
                | "keyboard"
                | "upload"
                | "eval"
                | "vault_fill"
        )
    {
        return BrowserVerdict::Deny(format!(
            "Blocked: {site_label} is a financial site. Read-only viewing is allowed."
        ));
    }

    if matches!(act.as_str(), "get_value" | "read_value" | "inspect_value") {
        let low_label = target_label.to_ascii_lowercase();
        let secret_hint = ["pass", "pwd", "secret", "contrase", "senha", "token"]
            .iter()
            .any(|w| low_label.contains(w));
        if input_type.eq_ignore_ascii_case("password") || secret_hint {
            return BrowserVerdict::Deny(
                "Blocked: password fields cannot be read by automation.".into(),
            );
        }
    }

    if matches!(act.as_str(), "eval" | "upload") {
        return BrowserVerdict::Ask(format!("Allow automated {act} on {site_label}?"));
    }

    if matches!(act.as_str(), "click" | "click_ref" | "dblclick" | "tap")
        && label_is_risky(target_label)
    {
        let snippet: String = target_label.trim().chars().take(64).collect();
        return BrowserVerdict::Ask(format!("Click \"{snippet}\" on {site_label}?"));
    }

    if act == "press" {
        let key_low = target_label.trim().to_ascii_lowercase();
        if (key_low == "enter" || key_low == "return") && !is_search_focused {
            return BrowserVerdict::Ask(format!("Press Enter to submit on {site_label}?"));
        }
    }

    BrowserVerdict::Allow
}

/// Blocks unsafe URL schemes and private/loopback SSRF targets for background web fetch.
pub fn is_blocked_web_fetch(raw: &str) -> bool {
    let Ok(u) = Url::parse(raw.trim()) else {
        return true;
    };
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some()
    {
        return true;
    }
    let bad_v4 = |ip: std::net::Ipv4Addr| {
        let o = ip.octets();
        o[0] == 0
            || ip.is_loopback()
            || ip.is_private()
            || ip.is_link_local()
            || ip.is_unspecified()
            || ip.is_multicast()
            || ip.is_broadcast()
            || (o[0] == 100 && (o[1] & 0xc0) == 64)
            || (o[0] == 192 && o[1] == 0 && o[2] == 0)
            || (o[0] == 198 && (o[1] & 0xfe) == 18)
            || o[0] >= 240
    };
    match u.host() {
        Some(url::Host::Ipv4(ip)) => bad_v4(ip),
        Some(url::Host::Ipv6(ip)) => {
            let seg = ip.segments();
            ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || (seg[0] & 0xffc0) == 0xfec0
                || (seg[0] == 0x0064 && seg[1] == 0xff9b)
                || seg[0] == 0x2002
                || (seg[0] == 0x2001 && seg[1] == 0)
                || ip.to_ipv4_mapped().is_some_and(bad_v4)
                || ip.to_ipv4().is_some_and(bad_v4)
        }
        Some(url::Host::Domain(d)) => {
            let d = d.trim_end_matches('.').to_ascii_lowercase();
            d == "localhost"
                || d.ends_with(".localhost")
                || d == "local"
                || d.ends_with(".local")
                || d == "metadata.google.internal"
                || d.ends_with(".internal")
        }
        None => true,
    }
}

/// Validates and normalizes a user or agent URL for the local Chromium panel.
/// Blocks dangerous local file/script/internal browser schemes.
pub fn normalize_browser_url(raw: &str) -> BrowserResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(BrowserError::Invalid("Please enter a web address.".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    for bad in [
        "javascript:",
        "file:",
        "chrome:",
        "edge:",
        "data:",
        "vbscript:",
    ] {
        if lower.starts_with(bad) {
            return Err(BrowserError::Blocked(format!(
                "URL scheme '{bad}' is blocked for safety. Use http:// or https://."
            )));
        }
    }
    if lower == "about:blank" {
        return Ok("about:blank".into());
    }
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else if lower.starts_with("localhost")
        || lower.starts_with("127.0.0.1")
        || lower.starts_with("[::1]")
    {
        format!("http://{trimmed}")
    } else {
        format!("https://{trimmed}")
    };
    let parsed = Url::parse(&with_scheme)
        .map_err(|_| BrowserError::Invalid("Invalid web address format.".into()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(BrowserError::Blocked(
            "Only http:// and https:// web addresses are supported.".into(),
        ));
    }
    if parsed.host_str().is_none() {
        return Err(BrowserError::Invalid(
            "Web address is missing a site host.".into(),
        ));
    }
    Ok(parsed.to_string())
}

/// Locates Chrome, Chromium, or Edge installed locally on the user's machine.
pub fn discover_chromium_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("VECTOCODE_CHROMIUM_BIN") {
        let p = PathBuf::from(explicit.trim());
        if p.is_file() {
            return Some(p);
        }
    }

    let mut exact_candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        exact_candidates.push(PathBuf::from(
            r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        ));
        exact_candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
        ));
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            exact_candidates
                .push(PathBuf::from(&local).join(r"Google\Chrome\Application\chrome.exe"));
            exact_candidates.push(PathBuf::from(&local).join(r"Chromium\Application\chrome.exe"));
        }
        exact_candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
        ));
        exact_candidates.push(PathBuf::from(
            r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
        ));
    }
    #[cfg(target_os = "macos")]
    {
        exact_candidates.push(PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ));
        exact_candidates.push(PathBuf::from(
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ));
        exact_candidates.push(PathBuf::from(
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ));
        exact_candidates.push(PathBuf::from(
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
        ));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        for p in [
            "/usr/bin/google-chrome",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/usr/bin/microsoft-edge",
            "/snap/bin/chromium",
        ] {
            exact_candidates.push(PathBuf::from(p));
        }
    }

    if let Some(found) = exact_candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }

    let names: &[&str] = if cfg!(windows) {
        &["chrome.exe", "msedge.exe", "chromium.exe"]
    } else {
        &[
            "google-chrome",
            "chromium",
            "chromium-browser",
            "microsoft-edge",
        ]
    };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

pub const DEFAULT_BROWSER_DPR: f64 = 1.5;
pub const MIN_BROWSER_DPR: f64 = 1.0;
pub const MAX_BROWSER_DPR: f64 = 2.0;

pub fn normalize_browser_dpr(raw: Option<f64>) -> f64 {
    match raw {
        Some(v) if v.is_finite() => v.clamp(MIN_BROWSER_DPR, MAX_BROWSER_DPR),
        _ => DEFAULT_BROWSER_DPR,
    }
}

fn format_scale_factor(dpr: f64) -> String {
    let rounded = (normalize_browser_dpr(Some(dpr)) * 100.0).round() / 100.0;
    let s = format!("{rounded:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn screencast_dimensions(width: u32, height: u32, dpr: f64) -> (u32, u32) {
    let scale = normalize_browser_dpr(Some(dpr));
    let max_w = ((width as f64) * scale).round().clamp(320.0, 5120.0) as u32;
    let max_h = ((height as f64) * scale).round().clamp(240.0, 3200.0) as u32;
    (max_w, max_h)
}

fn device_metrics_params(width: u32, height: u32, dpr: f64) -> Value {
    let scale = normalize_browser_dpr(Some(dpr));
    json!({
        "width": width,
        "height": height,
        "screenWidth": width,
        "screenHeight": height,
        "deviceScaleFactor": scale,
        "mobile": false
    })
}

fn screencast_params(width: u32, height: u32, dpr: f64) -> Value {
    let (max_w, max_h) = screencast_dimensions(width, height, dpr);
    json!({
        "format": "png",
        "maxWidth": max_w,
        "maxHeight": max_h,
        "everyNthFrame": 1
    })
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum BrowserWsEvent {
    Frame {
        data: String,
        format: String,
        mime: String,
        width: u32,
        height: u32,
        dpr: f64,
        url: String,
        title: String,
    },
    Meta {
        running: bool,
        visible: bool,
        url: String,
        title: String,
        width: u32,
        height: u32,
        dpr: f64,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveBrowserStatus {
    pub tabs: Vec<tabs::PageTab>,
    pub active_tab: String,
    pub running: bool,
    pub visible: bool,
    pub chromium_available: bool,
    pub chromium_path: Option<String>,
    pub url: String,
    pub title: String,
    pub width: u32,
    pub height: u32,
    pub dpr: f64,
    pub profile_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotElement {
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub tag: String,
    pub role: String,
    pub label: String,
    pub placeholder: String,
    pub input_type: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserSnapshot {
    pub url: String,
    pub title: String,
    pub text_excerpt: String,
    pub elements: Vec<SnapshotElement>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartBrowserReq {
    pub url: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub visible: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserActionReq {
    pub action: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub approved: bool,
    pub url: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    #[serde(rename = "ref")]
    pub ref_id: Option<String>,
    pub text: Option<String>,
    pub key: Option<String>,
    pub code: Option<String>,
    pub delta_x: Option<f64>,
    pub delta_y: Option<f64>,
    pub ms: Option<u64>,
    pub button: Option<String>,
    pub click_count: Option<u32>,
    pub modifiers: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserActionResp {
    pub ok: bool,
    pub needs_confirmation: bool,
    pub reason: Option<String>,
    pub url: String,
    pub title: String,
    pub snapshot: Option<BrowserSnapshot>,
    pub screenshot_base64: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultFillResult {
    pub ok: bool,
    pub url: String,
    pub filled_username: bool,
    pub filled_password: bool,
    pub submitted: bool,
}

#[derive(Debug, Clone)]
struct BrowserMeta {
    visible: bool,
    url: String,
    title: String,
    width: u32,
    height: u32,
    dpr: f64,
    host_dpr: f64,
    chromium_path: String,
}

type PendingCdpRequests = Arc<Mutex<HashMap<i64, oneshot::Sender<Result<Value, String>>>>>;

mod tabs;
struct LiveBrowserHandle {
    switch: AsyncMutex<()>,
    pages: Arc<RwLock<tabs::Pages>>,
    pid: u32,
    child: AsyncMutex<Child>,
    #[cfg(windows)]
    job: Mutex<Option<win_job::JobGuard>>,
    cmd_tx: mpsc::UnboundedSender<String>,
    next_id: AtomicI64,
    pending: PendingCdpRequests,
    meta: Arc<RwLock<BrowserMeta>>,
    last_refs: Mutex<HashMap<String, SnapshotElement>>,
    last_frame: Arc<RwLock<Option<BrowserWsEvent>>>,
}

pub struct LiveBrowserManager {
    data_dir: PathBuf,
    session: AsyncRwLock<Option<Arc<LiveBrowserHandle>>>,
    active_pid: AtomicU32,
    events_tx: broadcast::Sender<BrowserWsEvent>,
}

impl LiveBrowserManager {
    pub fn new(data_dir: PathBuf) -> Self {
        let (events_tx, _) = broadcast::channel(64);
        Self {
            data_dir,
            session: AsyncRwLock::new(None),
            active_pid: AtomicU32::new(0),
            events_tx,
        }
    }

    pub fn profile_dir(&self) -> PathBuf {
        self.data_dir.join("browser-profile").join("default")
    }

    pub fn subscribe(&self) -> broadcast::Receiver<BrowserWsEvent> {
        self.events_tx.subscribe()
    }

    pub async fn latest_frame(&self) -> Option<BrowserWsEvent> {
        let guard = self.session.read().await;
        let handle = guard.as_ref()?.clone();
        drop(guard);
        handle
            .last_frame
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub async fn status(&self) -> LiveBrowserStatus {
        let detected = discover_chromium_binary();
        let guard = self.session.read().await;
        if let Some(handle) = guard.as_ref() {
            let mut child_guard = handle.child.lock().await;
            let alive = matches!(child_guard.try_wait(), Ok(None));
            drop(child_guard);
            if alive {
                let m = handle
                    .meta
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                let pages = handle.pages.read().unwrap_or_else(|e| e.into_inner());
                let mut tabs = pages.tabs.clone();
                if let Some(t) = tabs.iter_mut().find(|t| t.id == pages.active) {
                    t.title.clone_from(&m.title);
                    t.url.clone_from(&m.url);
                }
                return LiveBrowserStatus {
                    tabs,
                    active_tab: pages.active.clone(),
                    running: true,
                    visible: m.visible,
                    chromium_available: true,
                    chromium_path: Some(m.chromium_path),
                    url: m.url,
                    title: m.title,
                    width: m.width,
                    height: m.height,
                    dpr: m.dpr,
                    profile_dir: self.profile_dir().display().to_string(),
                };
            }
        }
        LiveBrowserStatus {
            tabs: vec![],
            active_tab: String::new(),
            running: false,
            visible: false,
            chromium_available: detected.is_some(),
            chromium_path: detected.map(|p| p.display().to_string()),
            url: String::new(),
            title: String::new(),
            width: 1280,
            height: 800,
            dpr: DEFAULT_BROWSER_DPR,
            profile_dir: self.profile_dir().display().to_string(),
        }
    }

    pub async fn start(&self, req: StartBrowserReq) -> BrowserResult<LiveBrowserStatus> {
        self.start_with_dpr(req, None).await
    }

    pub async fn start_with_dpr(
        &self,
        req: StartBrowserReq,
        dpr: Option<f64>,
    ) -> BrowserResult<LiveBrowserStatus> {
        let target_w = req.width.unwrap_or(1280).clamp(320, 2560);
        let target_h = req.height.unwrap_or(800).clamp(240, 1600);
        let target_dpr = normalize_browser_dpr(dpr);
        let host_dpr = match dpr {
            Some(v) if v.is_finite() => v.clamp(MIN_BROWSER_DPR, MAX_BROWSER_DPR),
            _ => MAX_BROWSER_DPR,
        };
        let visible = req.visible.unwrap_or(false);
        let start_url = match req.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => normalize_browser_url(raw)?,
            None => "about:blank".to_string(),
        };

        // Check if already alive with the same window visibility mode and sufficient headless DPI.
        {
            let guard = self.session.read().await;
            if let Some(handle) = guard.as_ref().cloned() {
                let mut child = handle.child.lock().await;
                let alive = matches!(child.try_wait(), Ok(None));
                drop(child);
                if alive {
                    let (cur_visible, cur_host_dpr) = {
                        let m = handle.meta.read().unwrap_or_else(|e| e.into_inner());
                        (m.visible, m.host_dpr)
                    };
                    let dpr_compatible = visible || target_dpr <= cur_host_dpr + 0.01;
                    if cur_visible == visible && dpr_compatible {
                        drop(guard);
                        if req.url.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                            self.navigate(&start_url).await?;
                        }
                        self.resize_with_dpr(target_w, target_h, dpr).await?;
                        return Ok(self.status().await);
                    }
                }
            }
        }

        // Stop any existing session cleanly before starting a fresh one.
        self.stop().await;

        let bin = discover_chromium_binary().ok_or_else(|| {
            BrowserError::Unavailable(
                "Chrome or Edge was not found on this computer. Install Chrome or Edge to use the built-in browser."
                    .into(),
            )
        })?;
        let profile = self.profile_dir();
        std::fs::create_dir_all(&profile).map_err(|e| {
            BrowserError::Engine(format!("Failed to create browser profile folder: {e}"))
        })?;

        let profile_for_cleanup = profile.clone();
        let _ = tokio::task::spawn_blocking(move || {
            cleanup_stale_browser_profile(&profile_for_cleanup)
        })
        .await;

        let port = pick_ephemeral_port()?;
        let mut cmd = Command::new(&bin);
        cmd.arg(format!("--remote-debugging-port={port}"))
            .arg("--remote-allow-origins=*")
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg("--disable-background-networking")
            .arg("--disable-sync")
            .arg("--metrics-recording-only")
            .arg("--disable-default-apps")
            .arg(format!("--window-size={target_w},{target_h}"));

        if !visible {
            cmd.arg("--headless=new")
                .arg(format!(
                    "--force-device-scale-factor={}",
                    format_scale_factor(host_dpr)
                ));
            #[cfg(windows)]
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        cmd.arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        let mut child = cmd
            .spawn()
            .map_err(|e| BrowserError::Engine(format!("Could not start Chromium: {e}")))?;

        let pid = child.id().unwrap_or(0);
        self.active_pid.store(pid, Ordering::SeqCst);
        if pid != 0 {
            let _ = std::fs::write(profile.join("browser.pid"), pid.to_string());
        }
        #[cfg(windows)]
        let mut job_guard = child.raw_handle().and_then(win_job::JobGuard::attach);

        let ws_url = match wait_for_cdp_ws_url(port, &mut child).await {
            Ok(u) => u,
            Err(e) => {
                #[cfg(windows)]
                let job = job_guard.take();
                cleanup_failed_spawn(
                    &mut child,
                    pid,
                    #[cfg(windows)]
                    job,
                    &profile,
                )
                .await;
                self.active_pid.store(0, Ordering::SeqCst);
                return Err(e);
            }
        };

        let ws_connect = tokio::time::timeout(
            Duration::from_secs(6),
            tokio_tungstenite::connect_async(&ws_url),
        )
        .await;
        let (ws_stream, _) = match ws_connect {
            Ok(Ok(pair)) => pair,
            Ok(Err(e)) => {
                #[cfg(windows)]
                let job = job_guard.take();
                cleanup_failed_spawn(
                    &mut child,
                    pid,
                    #[cfg(windows)]
                    job,
                    &profile,
                )
                .await;
                self.active_pid.store(0, Ordering::SeqCst);
                return Err(BrowserError::Engine(format!(
                    "Chromium DevTools WebSocket failed: {e}"
                )));
            }
            Err(_) => {
                #[cfg(windows)]
                let job = job_guard.take();
                cleanup_failed_spawn(
                    &mut child,
                    pid,
                    #[cfg(windows)]
                    job,
                    &profile,
                )
                .await;
                self.active_pid.store(0, Ordering::SeqCst);
                return Err(BrowserError::Engine(
                    "Timed out connecting to Chromium DevTools.".into(),
                ));
            }
        };

        let pages = Arc::new(RwLock::new(tabs::Pages::default()));
        let pages_reader = pages.clone();
        let (mut ws_sink, mut ws_source) = ws_stream.split();
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<String>();
        let pending: PendingCdpRequests = Arc::new(Mutex::new(HashMap::new()));
        let meta = Arc::new(RwLock::new(BrowserMeta {
            visible,
            url: start_url.clone(),
            title: "Loading...".into(),
            width: target_w,
            height: target_h,
            dpr: target_dpr,
            host_dpr,
            chromium_path: bin.display().to_string(),
        }));
        let last_frame = Arc::new(RwLock::new(None));

        let ack_id_counter = Arc::new(AtomicI64::new(900_000));
        let cmd_tx_writer = cmd_tx.clone();
        let cmd_tx_ack = cmd_tx.clone();
        let pending_reader = pending.clone();
        let meta_reader = meta.clone();
        let events_tx_reader = self.events_tx.clone();
        let last_frame_reader = last_frame.clone();

        tokio::spawn(async move {
            while let Some(msg) = cmd_rx.recv().await {
                if ws_sink.send(TungMsg::Text(msg.into())).await.is_err() {
                    break;
                }
            }
        });

        tokio::spawn(async move {
            while let Some(item) = ws_source.next().await {
                let Ok(msg) = item else { break };
                let TungMsg::Text(txt) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&txt) else {
                    continue;
                };
                if let Some(id) = v.get("id").and_then(Value::as_i64) {
                    if let Some(tx) = pending_reader
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .remove(&id)
                    {
                        if let Some(err) = v
                            .get("error")
                            .and_then(|e| e.get("message"))
                            .and_then(Value::as_str)
                        {
                            let _ = tx.send(Err(err.to_string()));
                        } else {
                            let _ = tx.send(Ok(v.get("result").cloned().unwrap_or(Value::Null)));
                        }
                    }
                    continue;
                }

                let method = v.get("method").and_then(Value::as_str).unwrap_or("");
                let params = &v["params"];
                let pages = pages_reader.read().unwrap_or_else(|e| e.into_inner());
                if v["sessionId"].as_str() != Some(pages.session.as_str()) {
                    continue;
                }
                match method {
                    "Page.screencastFrame" => {
                        if let Some(session_id) = params.get("sessionId").and_then(Value::as_i64) {
                            let ack = json!({
                                "id": ack_id_counter.fetch_add(1, Ordering::Relaxed),
                                "method": "Page.screencastFrameAck", "sessionId":pages.session,
                                "params": { "sessionId": session_id }
                            })
                            .to_string();
                            let _ = cmd_tx_ack.send(ack);
                        }
                        if let Some(data) = params.get("data").and_then(Value::as_str) {
                            let dw = params["metadata"]["deviceWidth"]
                                .as_u64()
                                .map(|n| n as u32)
                                .or_else(|| {
                                    params["metadata"]["deviceWidth"]
                                        .as_f64()
                                        .filter(|v| v.is_finite() && *v > 0.0)
                                        .map(|n| n.round() as u32)
                                });
                            let dh = params["metadata"]["deviceHeight"]
                                .as_u64()
                                .map(|n| n as u32)
                                .or_else(|| {
                                    params["metadata"]["deviceHeight"]
                                        .as_f64()
                                        .filter(|v| v.is_finite() && *v > 0.0)
                                        .map(|n| n.round() as u32)
                                });
                            let snap = {
                                let mut m = meta_reader.write().unwrap_or_else(|e| e.into_inner());
                                if m.visible {
                                    if let Some(w) = dw.filter(|w| *w >= 100) {
                                        m.width = w;
                                    }
                                    if let Some(h) = dh.filter(|h| *h >= 100) {
                                        m.height = h;
                                    }
                                }
                                m.clone()
                            };
                            let ev = BrowserWsEvent::Frame {
                                data: data.to_string(),
                                format: "png".to_string(),
                                mime: "image/png".to_string(),
                                width: snap.width,
                                height: snap.height,
                                dpr: snap.dpr,
                                url: snap.url,
                                title: snap.title,
                            };
                            *last_frame_reader.write().unwrap_or_else(|e| e.into_inner()) =
                                Some(ev.clone());
                            let _ = events_tx_reader.send(ev);
                        }
                    }
                    "Page.frameNavigated" => {
                        if params["frame"].get("parentId").is_none()
                            && let Some(u) = params["frame"]["url"].as_str()
                        {
                            let snap = {
                                let mut m = meta_reader.write().unwrap_or_else(|e| e.into_inner());
                                if !u.is_empty() && u != "about:blank" {
                                    m.url = u.to_string();
                                }
                                m.clone()
                            };
                            let _ = events_tx_reader.send(BrowserWsEvent::Meta {
                                running: true,
                                visible: snap.visible,
                                url: snap.url,
                                title: snap.title,
                                width: snap.width,
                                height: snap.height,
                                dpr: snap.dpr,
                            });
                        }
                    }
                    "Target.targetInfoChanged"
                        if params["targetInfo"]["type"].as_str() == Some("page") =>
                    {
                        let snap = {
                            let mut m = meta_reader.write().unwrap_or_else(|e| e.into_inner());
                            if let Some(u) = params["targetInfo"]["url"].as_str()
                                && !u.is_empty()
                            {
                                m.url = u.to_string();
                            }
                            if let Some(t) = params["targetInfo"]["title"].as_str() {
                                m.title = t.to_string();
                            }
                            m.clone()
                        };
                        let _ = events_tx_reader.send(BrowserWsEvent::Meta {
                            running: true,
                            visible: snap.visible,
                            url: snap.url,
                            title: snap.title,
                            width: snap.width,
                            height: snap.height,
                            dpr: snap.dpr,
                        });
                    }
                    _ => {}
                }
            }
            let _ = cmd_tx_writer;
        });

        let handle = Arc::new(LiveBrowserHandle {
            pages,
            switch: AsyncMutex::new(()),
            pid,
            child: AsyncMutex::new(child),
            #[cfg(windows)]
            job: Mutex::new(job_guard),
            cmd_tx,
            next_id: AtomicI64::new(1),
            pending,
            meta,
            last_refs: Mutex::new(HashMap::new()),
            last_frame,
        });

        // Store handle immediately so cleanup works if setup fails mid-way
        *self.session.write().await = Some(handle.clone());

        if let Err(err) = tabs::attach(&handle, true).await {
            self.stop().await;
            return Err(err);
        }
        let _ = send_cdp(&handle, "Page.enable", json!({})).await;
        ensure_page_focused(&handle).await;
        let _ = send_cdp(&handle, "DOM.enable", json!({})).await;
        let _ = send_cdp(&handle, "Runtime.enable", json!({})).await;
        if !visible {
            let _ = send_cdp(
                &handle,
                "Emulation.setDeviceMetricsOverride",
                device_metrics_params(target_w, target_h, target_dpr),
            )
            .await;
        }
        let _ = send_cdp(
            &handle,
            "Page.startScreencast",
            screencast_params(target_w, target_h, target_dpr),
        )
        .await;

        if let Err(e) = self.navigate(&start_url).await {
            self.stop().await;
            return Err(e);
        }
        Ok(self.status().await)
    }

    pub async fn stop(&self) {
        let old = self.session.write().await.take();
        let tracked_pid = self.active_pid.swap(0, Ordering::SeqCst);
        if let Some(handle) = old {
            #[cfg(windows)]
            if let Ok(mut job) = handle.job.lock()
                && let Some(mut j) = job.take()
            {
                j.terminate();
            }
            let pid = if handle.pid != 0 {
                handle.pid
            } else {
                tracked_pid
            };
            if pid != 0 {
                kill_process_tree_by_pid_async(pid).await;
            }
            let mut child = handle.child.lock().await;
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        } else if tracked_pid != 0 {
            kill_process_tree_by_pid_async(tracked_pid).await;
        }
        remove_browser_runtime_files(&self.profile_dir());
        let _ = self.events_tx.send(BrowserWsEvent::Meta {
            running: false,
            visible: false,
            url: String::new(),
            title: String::new(),
            width: 1280,
            height: 800,
            dpr: DEFAULT_BROWSER_DPR,
        });
    }

    /// Synchronously kills any tracked live Chromium process tree and cleans runtime lockfiles.
    /// Used by `Drop` and desktop app shutdown when an async runtime is unavailable.
    pub fn force_kill_active_tree(&self) {
        if let Ok(mut guard) = self.session.try_write()
            && let Some(handle) = guard.take()
        {
            #[cfg(windows)]
            if let Ok(mut job) = handle.job.try_lock()
                && let Some(mut j) = job.take()
            {
                j.terminate();
            }
            if handle.pid != 0 {
                kill_process_tree_by_pid(handle.pid);
            }
            if let Ok(mut child) = handle.child.try_lock() {
                let _ = child.start_kill();
                let _ = child.try_wait();
            }
        }
        let tracked_pid = self.active_pid.swap(0, Ordering::SeqCst);
        if tracked_pid != 0 {
            kill_process_tree_by_pid(tracked_pid);
        }
        remove_browser_runtime_files(&self.profile_dir());
    }

    async fn require_handle(&self) -> BrowserResult<Arc<LiveBrowserHandle>> {
        let guard = self.session.read().await;
        let Some(handle) = guard.as_ref().cloned() else {
            return Err(BrowserError::Unavailable(
                "The built-in browser is not running yet. Click Start browser first.".into(),
            ));
        };
        drop(guard);
        let mut child = handle.child.lock().await;
        let alive = matches!(child.try_wait(), Ok(None));
        drop(child);
        if !alive {
            *self.session.write().await = None;
            self.active_pid.store(0, Ordering::SeqCst);
            remove_browser_runtime_files(&self.profile_dir());
            return Err(BrowserError::Unavailable(
                "The built-in browser closed. Click Start browser to reopen it.".into(),
            ));
        }
        Ok(handle)
    }

    pub async fn navigate(&self, raw_url: &str) -> BrowserResult<LiveBrowserStatus> {
        let normalized = normalize_browser_url(raw_url)?;
        let handle = self.require_handle().await?;
        let res = send_cdp(&handle, "Page.navigate", json!({ "url": normalized })).await?;
        if let Some(err_txt) = res.get("errorText").and_then(Value::as_str)
            && !err_txt.is_empty()
        {
            return Err(BrowserError::Engine(format!(
                "Page navigation failed: {err_txt}"
            )));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
        ensure_page_focused(&handle).await;
        refresh_meta_from_dom(&handle, &self.events_tx).await;
        emit_crisp_settle_frame(&handle, &self.events_tx).await;
        Ok(self.status().await)
    }

    pub async fn resize(&self, width: u32, height: u32) -> BrowserResult<()> {
        self.resize_with_dpr(width, height, None).await
    }

    pub async fn resize_with_dpr(
        &self,
        width: u32,
        height: u32,
        dpr: Option<f64>,
    ) -> BrowserResult<()> {
        let w = width.clamp(320, 2560);
        let h = height.clamp(240, 1600);
        let handle = self.require_handle().await?;
        let (cur_visible, eff_dpr) = {
            let mut m = handle.meta.write().unwrap_or_else(|e| e.into_inner());
            m.width = w;
            m.height = h;
            if let Some(raw) = dpr.filter(|v| v.is_finite()) {
                m.dpr = raw.clamp(MIN_BROWSER_DPR, MAX_BROWSER_DPR);
            }
            (m.visible, m.dpr)
        };
        if !cur_visible {
            sync_headless_window_bounds(&handle, w, h).await;
            let _ = send_cdp(
                &handle,
                "Emulation.setDeviceMetricsOverride",
                device_metrics_params(w, h, eff_dpr),
            )
            .await;
        }
        let _ = send_cdp(&handle, "Page.stopScreencast", json!({})).await;
        let _ = send_cdp(
            &handle,
            "Page.startScreencast",
            screencast_params(w, h, eff_dpr),
        )
        .await;
        ensure_page_focused(&handle).await;
        emit_crisp_settle_frame(&handle, &self.events_tx).await;
        Ok(())
    }

    pub async fn back(&self) -> BrowserResult<()> {
        let handle = self.require_handle().await?;
        let hist = send_cdp(&handle, "Page.getNavigationHistory", json!({})).await?;
        let idx = hist["currentIndex"].as_i64().unwrap_or(0);
        if idx > 0
            && let Some(entry_id) = hist["entries"][(idx - 1) as usize]["id"].as_i64()
        {
            let _ = send_cdp(
                &handle,
                "Page.navigateToHistoryEntry",
                json!({ "entryId": entry_id }),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(180)).await;
            refresh_meta_from_dom(&handle, &self.events_tx).await;
        }
        Ok(())
    }

    pub async fn forward(&self) -> BrowserResult<()> {
        let handle = self.require_handle().await?;
        let hist = send_cdp(&handle, "Page.getNavigationHistory", json!({})).await?;
        let idx = hist["currentIndex"].as_i64().unwrap_or(0);
        let entries = hist["entries"]
            .as_array()
            .map(|a| a.len() as i64)
            .unwrap_or(0);
        if idx + 1 < entries
            && let Some(entry_id) = hist["entries"][(idx + 1) as usize]["id"].as_i64()
        {
            let _ = send_cdp(
                &handle,
                "Page.navigateToHistoryEntry",
                json!({ "entryId": entry_id }),
            )
            .await;
            tokio::time::sleep(Duration::from_millis(180)).await;
            refresh_meta_from_dom(&handle, &self.events_tx).await;
        }
        Ok(())
    }

    pub async fn reload(&self) -> BrowserResult<()> {
        let handle = self.require_handle().await?;
        let _ = send_cdp(&handle, "Page.reload", json!({})).await?;
        tokio::time::sleep(Duration::from_millis(200)).await;
        refresh_meta_from_dom(&handle, &self.events_tx).await;
        Ok(())
    }

    // Existing Rust clients pass the seven DevTools fields separately.
    #[expect(
        clippy::too_many_arguments,
        reason = "preserve the public dispatch_mouse calling convention"
    )]
    pub async fn dispatch_mouse(
        &self,
        event_type: &str,
        x: f64,
        y: f64,
        button: &str,
        click_count: u32,
        delta_x: f64,
        delta_y: f64,
    ) -> BrowserResult<()> {
        self.send_mouse(MouseEvent {
            event_type,
            x,
            y,
            button,
            click_count,
            delta_x,
            delta_y,
        })
        .await
    }

    async fn send_mouse(&self, event: MouseEvent<'_>) -> BrowserResult<()> {
        let handle = self.require_handle().await?;
        let params = event.params()?;
        if event.event_type == "mousePressed" {
            ensure_page_focused(&handle).await;
        }
        let _ = send_cdp(&handle, "Input.dispatchMouseEvent", params).await?;
        Ok(())
    }

    async fn click_at(
        &self,
        x: f64,
        y: f64,
        button: &str,
        click_count: u32,
        move_first: bool,
    ) -> BrowserResult<()> {
        let base = MouseEvent {
            event_type: "mouseMoved",
            x,
            y,
            button: "none",
            click_count: 0,
            delta_x: 0.0,
            delta_y: 0.0,
        };
        if move_first {
            self.send_mouse(base).await?;
        }
        for event_type in ["mousePressed", "mouseReleased"] {
            self.send_mouse(MouseEvent {
                event_type,
                button,
                click_count,
                ..base
            })
            .await?;
        }
        Ok(())
    }

    pub async fn dispatch_key(
        &self,
        event_type: &str,
        key: &str,
        code: &str,
        text: &str,
        modifiers: u32,
    ) -> BrowserResult<()> {
        let handle = self.require_handle().await?;
        let params = build_key_event_params(event_type, key, code, text, modifiers)?;
        let _ = send_cdp(&handle, "Input.dispatchKeyEvent", params).await?;
        Ok(())
    }

    pub async fn insert_text(&self, text: &str) -> BrowserResult<()> {
        let handle = self.require_handle().await?;
        let _ = send_cdp(&handle, "Input.insertText", json!({ "text": text })).await?;
        Ok(())
    }

    pub async fn screenshot(&self) -> BrowserResult<String> {
        let handle = self.require_handle().await?;
        let res = send_cdp(
            &handle,
            "Page.captureScreenshot",
            json!({ "format": "png" }),
        )
        .await?;
        res.get("data")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| BrowserError::Engine("Browser did not return screenshot data.".into()))
    }

    pub async fn snapshot(&self) -> BrowserResult<BrowserSnapshot> {
        let handle = self.require_handle().await?;
        // Never reads `.value` from password fields or secret inputs.
        let expr = r#"(() => {
            const pick = [];
            const nodes = document.querySelectorAll('a[href],button,input,select,textarea,[role="button"],[role="link"],[role="textbox"],[contenteditable="true"]');
            for (const el of nodes) {
                const r = el.getBoundingClientRect();
                if (r.width < 4 || r.height < 4) continue;
                const style = getComputedStyle(el);
                if (style.visibility === 'hidden' || style.display === 'none') continue;
                const tag = (el.tagName || '').toLowerCase();
                const itype = (el.getAttribute('type') || (tag === 'input' ? 'text' : '')).toLowerCase();
                const rawLabel = el.getAttribute('aria-label') || el.innerText || el.getAttribute('title') || el.getAttribute('name') || '';
                const label = rawLabel.replace(/\s+/g, ' ').trim().slice(0, 90);
                const ph = (el.getAttribute('placeholder') || '').slice(0, 60);
                const ref = '@e' + (pick.length + 1);
                pick.push({
                    ref,
                    tag,
                    role: el.getAttribute('role') || tag,
                    label,
                    placeholder: ph,
                    inputType: itype,
                    x: Math.round((r.left + r.width / 2) * 10) / 10,
                    y: Math.round((r.top + r.height / 2) * 10) / 10,
                    w: Math.round(r.width * 10) / 10,
                    h: Math.round(r.height * 10) / 10
                });
                if (pick.length >= 80) break;
            }
            const textExcerpt = (document.body?.innerText || '').replace(/\n{3,}/g, '\n\n').slice(0, 4000);
            return { url: location.href, title: document.title || '', textExcerpt, elements: pick };
        })()"#;

        let res = send_cdp(
            &handle,
            "Runtime.evaluate",
            json!({ "expression": expr, "returnByValue": true }),
        )
        .await?;
        let val = &res["result"]["value"];
        let url = val["url"].as_str().unwrap_or("").to_string();
        let title = val["title"].as_str().unwrap_or("").to_string();
        let text_excerpt = val["textExcerpt"].as_str().unwrap_or("").to_string();
        let elements: Vec<SnapshotElement> =
            serde_json::from_value(val["elements"].clone()).unwrap_or_default();

        {
            let mut m = handle.meta.write().unwrap_or_else(|e| e.into_inner());
            if !url.is_empty() {
                m.url = url.clone();
            }
            m.title = title.clone();
        }
        {
            let mut refs = handle.last_refs.lock().unwrap_or_else(|e| e.into_inner());
            refs.clear();
            for el in &elements {
                refs.insert(el.ref_id.clone(), el.clone());
            }
        }

        Ok(BrowserSnapshot {
            url,
            title,
            text_excerpt,
            elements,
        })
    }

    pub async fn perform_action(&self, req: BrowserActionReq) -> BrowserResult<BrowserActionResp> {
        let act = req.action.trim().to_ascii_lowercase();
        let is_agent = req.source.trim().eq_ignore_ascii_case("agent");

        if act == "navigate" {
            let url = req.url.as_deref().unwrap_or("");
            let st = self.navigate(url).await?;
            return Ok(BrowserActionResp {
                ok: true,
                needs_confirmation: false,
                reason: None,
                url: st.url,
                title: st.title,
                snapshot: None,
                screenshot_base64: None,
            });
        }

        let handle = self.require_handle().await?;
        let cur_meta = handle
            .meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();

        if is_agent {
            let (target_label, input_type) = if let Some(ref_id) = req.ref_id.as_deref() {
                let refs = handle.last_refs.lock().unwrap_or_else(|e| e.into_inner());
                refs.get(ref_id)
                    .map(|el| {
                        (
                            format!("{} {}", el.label, el.placeholder)
                                .trim()
                                .to_string(),
                            el.input_type.clone(),
                        )
                    })
                    .unwrap_or_default()
            } else {
                (
                    req.key
                        .as_deref()
                        .or(req.text.as_deref())
                        .unwrap_or("")
                        .to_string(),
                    String::new(),
                )
            };

            let search_focused = if act == "press" {
                is_search_input_focused(&handle).await
            } else {
                false
            };

            match evaluate_browser_action(
                &act,
                &target_label,
                &cur_meta.url,
                &input_type,
                search_focused,
            ) {
                BrowserVerdict::Allow => {}
                BrowserVerdict::Deny(msg) => return Err(BrowserError::Blocked(msg)),
                BrowserVerdict::Ask(reason) if !req.approved => {
                    return Ok(BrowserActionResp {
                        ok: false,
                        needs_confirmation: true,
                        reason: Some(reason),
                        url: cur_meta.url,
                        title: cur_meta.title,
                        snapshot: None,
                        screenshot_base64: None,
                    });
                }
                BrowserVerdict::Ask(_) => {}
            }
        }

        match act.as_str() {
            "click" => {
                let x = req
                    .x
                    .ok_or_else(|| BrowserError::Invalid("click requires x and y".into()))?;
                let y = req
                    .y
                    .ok_or_else(|| BrowserError::Invalid("click requires x and y".into()))?;
                let btn = req.button.as_deref().unwrap_or("left");
                let count = req.click_count.unwrap_or(1);
                self.click_at(x, y, btn, count, true).await?;
            }
            "click_ref" => {
                let ref_id = req
                    .ref_id
                    .as_deref()
                    .ok_or_else(|| BrowserError::Invalid("click_ref requires ref".into()))?;
                let el = handle
                    .last_refs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(ref_id)
                    .cloned()
                    .ok_or_else(|| {
                        BrowserError::Invalid(format!(
                            "Element {ref_id} was not found. Take a new snapshot first."
                        ))
                    })?;
                self.click_at(el.x, el.y, "left", 1, true).await?;
            }
            "type_ref" => {
                let ref_id = req
                    .ref_id
                    .as_deref()
                    .ok_or_else(|| BrowserError::Invalid("type_ref requires ref".into()))?;
                let text = req.text.as_deref().unwrap_or("");
                let el = handle
                    .last_refs
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(ref_id)
                    .cloned()
                    .ok_or_else(|| {
                        BrowserError::Invalid(format!(
                            "Element {ref_id} was not found. Take a new snapshot first."
                        ))
                    })?;
                self.click_at(el.x, el.y, "left", 1, false).await?;
                self.insert_text(text).await?;
            }
            "type" => {
                let text = req.text.as_deref().unwrap_or("");
                self.insert_text(text).await?;
            }
            "press" => {
                let key = req
                    .key
                    .as_deref()
                    .ok_or_else(|| BrowserError::Invalid("press requires key".into()))?;
                let code = req.code.as_deref().unwrap_or(key);
                let text = if key == "Enter" || key == "Return" {
                    "\r"
                } else if key.chars().count() == 1 {
                    key
                } else {
                    ""
                };
                self.dispatch_key("keyDown", key, code, text, req.modifiers.unwrap_or(0))
                    .await?;
                self.dispatch_key("keyUp", key, code, "", req.modifiers.unwrap_or(0))
                    .await?;
            }
            "scroll" => {
                let x = req.x.unwrap_or(cur_meta.width as f64 / 2.0);
                let y = req.y.unwrap_or(cur_meta.height as f64 / 2.0);
                self.send_mouse(MouseEvent {
                    event_type: "mouseWheel",
                    x,
                    y,
                    button: "none",
                    click_count: 0,
                    delta_x: req.delta_x.unwrap_or(0.0),
                    delta_y: req.delta_y.unwrap_or(420.0),
                })
                .await?;
            }
            "back" => self.back().await?,
            "forward" => self.forward().await?,
            "reload" => self.reload().await?,
            "wait" => {
                let ms = req.ms.unwrap_or(500).min(10_000);
                tokio::time::sleep(Duration::from_millis(ms)).await;
            }
            "snapshot" => {
                let snap = self.snapshot().await?;
                return Ok(BrowserActionResp {
                    ok: true,
                    needs_confirmation: false,
                    reason: None,
                    url: snap.url.clone(),
                    title: snap.title.clone(),
                    snapshot: Some(snap),
                    screenshot_base64: None,
                });
            }
            "screenshot" => {
                let png = self.screenshot().await?;
                let m = handle
                    .meta
                    .read()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                return Ok(BrowserActionResp {
                    ok: true,
                    needs_confirmation: false,
                    reason: None,
                    url: m.url,
                    title: m.title,
                    snapshot: None,
                    screenshot_base64: Some(png),
                });
            }
            _ => {
                return Err(BrowserError::Invalid(format!(
                    "Unknown browser action: {act}"
                )));
            }
        }

        tokio::time::sleep(Duration::from_millis(120)).await;
        refresh_meta_from_dom(&handle, &self.events_tx).await;
        let updated = handle
            .meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        Ok(BrowserActionResp {
            ok: true,
            needs_confirmation: false,
            reason: None,
            url: updated.url,
            title: updated.title,
            snapshot: None,
            screenshot_base64: None,
        })
    }

    /// Fills matching Vault username and password directly into the active Chromium login form
    /// after verifying the current page URL strictly matches the Vault entry host.
    /// The password string never crosses back out to callers or logs.
    pub async fn vault_fill(
        &self,
        vault: &SecretVault,
        entry_id: &str,
        submit: bool,
    ) -> BrowserResult<VaultFillResult> {
        let handle = self.require_handle().await?;
        let _page = handle.switch.lock().await;
        refresh_meta_from_dom(&handle, &self.events_tx).await;
        let current_url = handle
            .meta
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .url
            .clone();

        let secret = reveal_secret(vault, &self.data_dir, entry_id)
            .map_err(|e| BrowserError::Invalid(e.to_string()))?;

        if !host_matches_url(&secret.site, &current_url) {
            return Err(BrowserError::Blocked(
                "This saved login belongs to a different website, so it was not filled here."
                    .into(),
            ));
        }

        let payload = json!({
            "user": secret.username,
            "pass": secret.password,
            "submit": submit,
        });
        let script = format!(
            r#"((cfg) => {{
                const visible = (el) => {{
                    if (!el || el.disabled || el.readOnly) return false;
                    const r = el.getBoundingClientRect();
                    if (r.width < 8 || r.height < 8) return false;
                    const s = getComputedStyle(el);
                    return s.visibility !== 'hidden' && s.display !== 'none';
                }};
                const setNative = (el, val) => {{
                    const proto = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
                    if (proto && proto.set) proto.set.call(el, val);
                    else el.value = val;
                    el.dispatchEvent(new Event('input', {{ bubbles: true }}));
                    el.dispatchEvent(new Event('change', {{ bubbles: true }}));
                }};
                const inputs = Array.from(document.querySelectorAll('input')).filter(visible);
                const passEl = inputs.find((i) => (i.type || '').toLowerCase() === 'password');
                const formRoot = passEl?.form || document;
                const candidates = Array.from(formRoot.querySelectorAll('input')).filter(visible);
                const userEl = candidates.find((i) => {{
                    const t = (i.type || 'text').toLowerCase();
                    if (!['text', 'email', 'tel'].includes(t)) return false;
                    const ac = (i.autocomplete || '').toLowerCase();
                    const nm = ((i.name || '') + ' ' + (i.id || '') + ' ' + (i.placeholder || '')).toLowerCase();
                    return t === 'email' || ac.includes('user') || ac.includes('email') || nm.includes('user') || nm.includes('email') || nm.includes('login');
                }}) || candidates.find((i) => ['text', 'email'].includes((i.type || 'text').toLowerCase()) && i !== passEl);

                let filledUsername = false;
                let filledPassword = false;
                let submitted = false;
                if (userEl && cfg.user) {{
                    userEl.focus();
                    setNative(userEl, cfg.user);
                    filledUsername = true;
                }}
                if (passEl && cfg.pass) {{
                    passEl.focus();
                    setNative(passEl, cfg.pass);
                    filledPassword = true;
                }}
                if (cfg.submit && (filledUsername || filledPassword)) {{
                    const btn = formRoot.querySelector('button[type="submit"], input[type="submit"]');
                    if (btn && visible(btn)) {{
                        btn.click();
                        submitted = true;
                    }} else if (passEl?.form) {{
                        passEl.form.requestSubmit ? passEl.form.requestSubmit() : passEl.form.submit();
                        submitted = true;
                    }}
                }}
                return {{ filledUsername, filledPassword, submitted }};
            }})({payload})"#
        );

        let res = send_cdp(
            &handle,
            "Runtime.evaluate",
            json!({ "expression": script, "returnByValue": true }),
        )
        .await?;
        let val = &res["result"]["value"];
        Ok(VaultFillResult {
            ok: true,
            url: current_url,
            filled_username: val["filledUsername"].as_bool().unwrap_or(false),
            filled_password: val["filledPassword"].as_bool().unwrap_or(false),
            submitted: val["submitted"].as_bool().unwrap_or(false),
        })
    }
}

impl Drop for LiveBrowserManager {
    fn drop(&mut self) {
        self.force_kill_active_tree();
    }
}

fn normalize_match_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_unc = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    let forward = no_unc.replace('\\', "/").trim_end_matches('/').to_string();
    if cfg!(windows) {
        forward.to_ascii_lowercase()
    } else {
        forward
    }
}

fn is_chromium_process(proc_info: &sysinfo::Process) -> bool {
    let name = proc_info.name().to_string_lossy().to_ascii_lowercase();
    if matches!(
        name.as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "chromium.exe"
            | "chrome"
            | "msedge"
            | "chromium"
            | "google chrome"
            | "microsoft edge"
            | "chromium-browser"
    ) {
        return true;
    }
    proc_info
        .exe()
        .and_then(|p| p.file_name())
        .and_then(|n| n.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|n| {
            matches!(
                n.as_str(),
                "chrome.exe"
                    | "msedge.exe"
                    | "chromium.exe"
                    | "chrome"
                    | "msedge"
                    | "chromium"
                    | "google chrome"
                    | "microsoft edge"
                    | "chromium-browser"
            )
        })
}

fn cmdline_references_profile(cmd: &[std::ffi::OsString], normalized_targets: &[String]) -> bool {
    if cmd.is_empty() || normalized_targets.is_empty() {
        return false;
    }
    let joined = cmd
        .iter()
        .map(|s| s.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    let norm_cmd = normalize_match_path(&joined);
    normalized_targets
        .iter()
        .any(|target| !target.is_empty() && norm_cmd.contains(target.as_str()))
}

fn remove_browser_runtime_files(profile_dir: &Path) {
    for fname in [
        "browser.pid",
        "SingletonLock",
        "SingletonCookie",
        "SingletonSocket",
        "lockfile",
    ] {
        let _ = std::fs::remove_file(profile_dir.join(fname));
    }
}

/// Sweeps any stale tracked `browser.pid` and orphaned Chromium/Edge processes whose
/// commandline references `profile_dir`, waits briefly for exit, and removes stale lockfiles.
pub fn cleanup_stale_browser_profile(profile_dir: &Path) {
    if !profile_dir.exists() {
        return;
    }
    let mut targets = Vec::new();
    let direct = normalize_match_path(&profile_dir.to_string_lossy());
    if !direct.is_empty() {
        targets.push(direct);
    }
    if let Ok(canon) = std::fs::canonicalize(profile_dir) {
        let norm_c = normalize_match_path(&canon.to_string_lossy());
        if !norm_c.is_empty() && !targets.contains(&norm_c) {
            targets.push(norm_c);
        }
    }

    let stale_pid = std::fs::read_to_string(profile_dir.join("browser.pid"))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .filter(|&p| p != 0 && p != std::process::id());

    let mut sys = System::new();
    let refresh_kind = ProcessRefreshKind::nothing()
        .with_cmd(UpdateKind::OnlyIfNotSet)
        .with_exe(UpdateKind::OnlyIfNotSet);
    sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind);

    let mut pids_to_kill: Vec<u32> = Vec::new();
    if let Some(spid) = stale_pid
        && let Some(proc_info) = sys.process(Pid::from_u32(spid))
        && (is_chromium_process(proc_info) || cmdline_references_profile(proc_info.cmd(), &targets))
    {
        pids_to_kill.push(spid);
    }

    for (pid, proc_info) in sys.processes() {
        let uid = pid.as_u32();
        if uid == 0 || uid == std::process::id() {
            continue;
        }
        if is_chromium_process(proc_info)
            && cmdline_references_profile(proc_info.cmd(), &targets)
            && !pids_to_kill.contains(&uid)
        {
            pids_to_kill.push(uid);
        }
    }

    for &pid in &pids_to_kill {
        kill_process_tree_by_pid(pid);
    }

    if !pids_to_kill.is_empty() {
        for _ in 0..12 {
            std::thread::sleep(Duration::from_millis(100));
            sys.refresh_processes_specifics(ProcessesToUpdate::All, true, refresh_kind);
            let still_running = pids_to_kill
                .iter()
                .any(|&p| sys.process(Pid::from_u32(p)).is_some())
                || sys.processes().iter().any(|(pid, info)| {
                    pid.as_u32() != std::process::id()
                        && is_chromium_process(info)
                        && cmdline_references_profile(info.cmd(), &targets)
                });
            if !still_running {
                break;
            }
        }
    }

    remove_browser_runtime_files(profile_dir);
}

async fn cleanup_failed_spawn(
    child: &mut Child,
    pid: u32,
    #[cfg(windows)] mut job: Option<win_job::JobGuard>,
    profile_dir: &Path,
) {
    #[cfg(windows)]
    if let Some(ref mut j) = job {
        j.terminate();
    }
    if pid != 0 {
        kill_process_tree_by_pid_async(pid).await;
    }
    let _ = child.start_kill();
    let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
    remove_browser_runtime_files(profile_dir);
}

fn pick_ephemeral_port() -> BrowserResult<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| BrowserError::Engine(format!("Could not bind local debug port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| BrowserError::Engine(format!("Could not read local port: {e}")))?
        .port();
    Ok(port)
}

async fn wait_for_cdp_ws_url(port: u16, child: &mut Child) -> BrowserResult<String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .map_err(|e| BrowserError::Engine(e.to_string()))?;
    let list_url = format!("http://127.0.0.1:{port}/json/version");
    for _ in 0..40 {
        match child.try_wait() {
            Ok(Some(status)) => {
                return Err(BrowserError::Engine(format!(
                    "Chromium exited early ({status}) before DevTools became ready."
                )));
            }
            Ok(None) => {}
            Err(e) => {
                return Err(BrowserError::Engine(format!(
                    "Failed checking Chromium process while waiting for DevTools: {e}"
                )));
            }
        }
        if let Ok(resp) = client.get(&list_url).send().await
            && let Ok(version) = resp.json::<Value>().await
            && let Some(ws) = version["webSocketDebuggerUrl"].as_str()
            && ws.starts_with(&format!("ws://127.0.0.1:{port}/devtools/browser/"))
        {
            return Ok(ws.to_string());
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    Err(BrowserError::Engine(
        "Chromium started, but its DevTools connection did not answer in time.".into(),
    ))
}

async fn send_cdp(handle: &LiveBrowserHandle, method: &str, params: Value) -> BrowserResult<Value> {
    let id = handle.next_id.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    handle
        .pending
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, tx);
    let mut message = json!({ "id": id, "method": method, "params": params });
    if !method.starts_with("Target.") && !method.starts_with("Browser.") {
        message["sessionId"] = json!(
            handle
                .pages
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .session
        );
    }
    let payload = message.to_string();
    if handle.cmd_tx.send(payload).is_err() {
        handle
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
        return Err(BrowserError::Unavailable(
            "Chromium session disconnected.".into(),
        ));
    }
    match tokio::time::timeout(Duration::from_secs(10), rx).await {
        Ok(Ok(Ok(v))) => Ok(v),
        Ok(Ok(Err(msg))) => Err(BrowserError::Engine(msg)),
        Ok(Err(_)) => Err(BrowserError::Unavailable(
            "Chromium closed the command channel.".into(),
        )),
        Err(_) => {
            handle
                .pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            Err(BrowserError::Engine(format!(
                "CDP call '{method}' timed out."
            )))
        }
    }
}

async fn refresh_meta_from_dom(
    handle: &LiveBrowserHandle,
    events_tx: &broadcast::Sender<BrowserWsEvent>,
) {
    if let Ok(res) = send_cdp(
        handle,
        "Runtime.evaluate",
        json!({ "expression": "({ url: location.href, title: document.title || '' })", "returnByValue": true }),
    )
    .await
    {
        let v = &res["result"]["value"];
        let url = v["url"].as_str().unwrap_or("").to_string();
        let title = v["title"].as_str().unwrap_or("").to_string();
        let snap = {
            let mut m = handle.meta.write().unwrap_or_else(|e| e.into_inner());
            if !url.is_empty() && url != "about:blank" {
                m.url = url;
            }
            if !title.is_empty() {
                m.title = title;
            }
            m.clone()
        };
        let _ = events_tx.send(BrowserWsEvent::Meta {
            running: true,
            visible: snap.visible,
            url: snap.url,
            title: snap.title,
            width: snap.width,
            height: snap.height,
            dpr: snap.dpr,
        });
    }
}

async fn is_search_input_focused(handle: &LiveBrowserHandle) -> bool {
    let Ok(res) = send_cdp(
        handle,
        "Runtime.evaluate",
        json!({
            "expression": "(() => { const a = document.activeElement; if (!a) return false; const r = (a.getAttribute('role') || '').toLowerCase(); const t = (a.getAttribute('type') || '').toLowerCase(); const s = ((a.name || '') + ' ' + (a.id || '') + ' ' + (a.placeholder || '') + ' ' + (a.getAttribute('aria-label') || '')).toLowerCase(); return r === 'searchbox' || t === 'search' || s.includes('search') || s.includes('buscar') || s.includes('query') || (a.name || '').toLowerCase() === 'q'; })()",
            "returnByValue": true
        }),
    )
    .await
    else {
        return false;
    };
    res["result"]["value"].as_bool().unwrap_or(false)
}

async fn ensure_page_focused(handle: &LiveBrowserHandle) {
    let _ = send_cdp(
        handle,
        "Emulation.setFocusEmulationEnabled",
        json!({ "enabled": true }),
    )
    .await;
    let _ = send_cdp(handle, "Page.bringToFront", json!({})).await;
}

async fn sync_headless_window_bounds(handle: &LiveBrowserHandle, width: u32, height: u32) {
    let target_id = handle
        .pages
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .active
        .clone();
    if target_id.is_empty() {
        return;
    }
    if let Ok(win) = send_cdp(
        handle,
        "Browser.getWindowForTarget",
        json!({ "targetId": target_id }),
    )
    .await
        && let Some(window_id) = win.get("windowId").and_then(Value::as_i64)
    {
        let _ = send_cdp(
            handle,
            "Browser.setWindowBounds",
            json!({
                "windowId": window_id,
                "bounds": { "width": width, "height": height }
            }),
        )
        .await;
    }
}

async fn emit_crisp_settle_frame(
    handle: &LiveBrowserHandle,
    events_tx: &broadcast::Sender<BrowserWsEvent>,
) {
    let Ok(res) = send_cdp(
        handle,
        "Page.captureScreenshot",
        json!({ "format": "png", "fromSurface": true }),
    )
    .await
    else {
        return;
    };
    let Some(data) = res.get("data").and_then(Value::as_str) else {
        return;
    };
    if data.is_empty() {
        return;
    }
    let snap = handle
        .meta
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let ev = BrowserWsEvent::Frame {
        data: data.to_string(),
        format: "png".to_string(),
        mime: "image/png".to_string(),
        width: snap.width,
        height: snap.height,
        dpr: snap.dpr,
        url: snap.url,
        title: snap.title,
    };
    *handle.last_frame.write().unwrap_or_else(|e| e.into_inner()) = Some(ev.clone());
    let _ = events_tx.send(ev);
}

fn default_key_code(key: &str) -> String {
    match key {
        "Backspace" | "Tab" | "Enter" | "Escape" | "PageUp" | "PageDown" | "End" | "Home"
        | "ArrowLeft" | "ArrowUp" | "ArrowRight" | "ArrowDown" | "Delete" | "Insert" => {
            key.to_string()
        }
        "Return" => "Enter".to_string(),
        "Esc" => "Escape".to_string(),
        " " | "Space" => "Space".to_string(),
        ";" | ":" => "Semicolon".to_string(),
        "=" | "+" => "Equal".to_string(),
        "," | "<" => "Comma".to_string(),
        "-" | "_" => "Minus".to_string(),
        "." | ">" => "Period".to_string(),
        "/" | "?" => "Slash".to_string(),
        "`" | "~" => "Backquote".to_string(),
        "[" | "{" => "BracketLeft".to_string(),
        "\\" | "|" => "Backslash".to_string(),
        "]" | "}" => "BracketRight".to_string(),
        "'" | "\"" => "Quote".to_string(),
        _ => {
            let mut ch = key.chars();
            if let (Some(c), None) = (ch.next(), ch.next()) {
                if c.is_ascii_alphabetic() {
                    return format!("Key{}", c.to_ascii_uppercase());
                }
                if c.is_ascii_digit() {
                    return format!("Digit{c}");
                }
            }
            key.to_string()
        }
    }
}

#[derive(Clone, Copy)]
struct MouseEvent<'a> {
    event_type: &'a str,
    x: f64,
    y: f64,
    button: &'a str,
    click_count: u32,
    delta_x: f64,
    delta_y: f64,
}

impl MouseEvent<'_> {
    fn params(self) -> BrowserResult<Value> {
        let Self {
            event_type,
            x,
            y,
            button,
            click_count,
            delta_x,
            delta_y,
        } = self;
        let ev = match event_type {
            "mousePressed" | "mouseReleased" | "mouseMoved" | "mouseWheel" => event_type,
            _ => {
                return Err(BrowserError::Invalid(
                    "Unsupported mouse event type.".into(),
                ));
            }
        };
        let btn = match button {
            "left" | "right" | "middle" | "none" => button,
            _ => "left",
        };
        let eff_click_count = if ev == "mousePressed" || ev == "mouseReleased" {
            click_count.max(1)
        } else {
            click_count
        };
        let mut params = json!({
            "type": ev,
            "x": x,
            "y": y,
            "button": if ev == "mouseMoved" || ev == "mouseWheel" { "none" } else { btn },
            "clickCount": eff_click_count,
        });
        if ev == "mouseWheel" {
            params["deltaX"] = json!(delta_x);
            params["deltaY"] = json!(delta_y);
        }
        Ok(params)
    }
}

fn build_key_event_params(
    event_type: &str,
    key: &str,
    code: &str,
    text: &str,
    modifiers: u32,
) -> BrowserResult<Value> {
    let ev = match event_type {
        "keyDown" | "keyUp" | "rawKeyDown" | "char" => event_type,
        _ => return Err(BrowserError::Invalid("Unsupported key event type.".into())),
    };
    let norm_key = match key {
        "Return" => "Enter",
        "Esc" => "Escape",
        "Space" => " ",
        other => other,
    };
    let resolved_code = if code.trim().is_empty() {
        default_key_code(norm_key)
    } else {
        code.to_string()
    };
    let vkey = key_to_vk(norm_key);
    let mut params = json!({
        "type": ev,
        "key": norm_key,
        "code": resolved_code,
        "modifiers": modifiers,
    });
    if vkey > 0 {
        params["windowsVirtualKeyCode"] = json!(vkey);
        params["nativeVirtualKeyCode"] = json!(vkey);
    }

    // Alt(1) | Ctrl(2) | Meta(4) suppress text insertion on keyDown.
    let has_cmd_modifier = (modifiers & (1 | 2 | 4)) != 0;
    let effective_text = if ev == "keyUp" {
        ""
    } else if !text.is_empty() {
        text
    } else if ev == "keyDown" || ev == "char" {
        if norm_key == "Enter" {
            "\r"
        } else if !has_cmd_modifier && norm_key.chars().count() == 1 {
            norm_key
        } else {
            ""
        }
    } else {
        ""
    };

    if !effective_text.is_empty() {
        params["text"] = json!(effective_text);
        params["unmodifiedText"] = json!(effective_text);
    }
    Ok(params)
}

fn key_to_vk(key: &str) -> u32 {
    match key {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" | "Return" => 13,
        "Shift" => 16,
        "Control" => 17,
        "Alt" => 18,
        "Escape" | "Esc" => 27,
        " " | "Space" => 32,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Insert" => 45,
        "Delete" => 46,
        "Meta" => 91,
        "F1" => 112,
        "F2" => 113,
        "F3" => 114,
        "F4" => 115,
        "F5" => 116,
        "F6" => 117,
        "F7" => 118,
        "F8" => 119,
        "F9" => 120,
        "F10" => 121,
        "F11" => 122,
        "F12" => 123,
        ")" => 48,
        "!" => 49,
        "@" => 50,
        "#" => 51,
        "$" => 52,
        "%" => 53,
        "^" => 54,
        "&" => 55,
        "*" => 56,
        "(" => 57,
        ";" | ":" => 186,
        "=" | "+" => 187,
        "," | "<" => 188,
        "-" | "_" => 189,
        "." | ">" => 190,
        "/" | "?" => 191,
        "`" | "~" => 192,
        "[" | "{" => 219,
        "\\" | "|" => 220,
        "]" | "}" => 221,
        "'" | "\"" => 222,
        _ => {
            let mut ch = key.chars();
            if let (Some(c), None) = (ch.next(), ch.next())
                && c.is_ascii_alphanumeric()
            {
                c.to_ascii_uppercase() as u32
            } else {
                0
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidpi_dpr_clamping_and_screencast_params_use_crisp_png() {
        assert_eq!(normalize_browser_dpr(None), DEFAULT_BROWSER_DPR);
        assert_eq!(normalize_browser_dpr(Some(f64::NAN)), DEFAULT_BROWSER_DPR);
        assert_eq!(normalize_browser_dpr(Some(0.5)), 1.0);
        assert_eq!(normalize_browser_dpr(Some(1.25)), 1.25);
        assert_eq!(normalize_browser_dpr(Some(2.0)), 2.0);
        assert_eq!(normalize_browser_dpr(Some(4.0)), 2.0);

        assert_eq!(format_scale_factor(1.0), "1");
        assert_eq!(format_scale_factor(1.25), "1.25");
        assert_eq!(format_scale_factor(1.5), "1.5");
        assert_eq!(format_scale_factor(2.0), "2");

        let metrics = device_metrics_params(1280, 800, 1.5);
        assert_eq!(metrics["width"], 1280);
        assert_eq!(metrics["height"], 800);
        assert_eq!(metrics["screenWidth"], 1280);
        assert_eq!(metrics["screenHeight"], 800);
        assert_eq!(metrics["deviceScaleFactor"], 1.5);
        assert_eq!(metrics["mobile"], false);

        let cast = screencast_params(1000, 640, 1.5);
        assert_eq!(cast["format"], "png");
        assert_eq!(cast["maxWidth"], 1500);
        assert_eq!(cast["maxHeight"], 960);
        assert_eq!(cast["everyNthFrame"], 1);

        let cast_2x = screencast_params(1280, 800, 2.0);
        assert_eq!(cast_2x["maxWidth"], 2560);
        assert_eq!(cast_2x["maxHeight"], 1600);

        let ev = BrowserWsEvent::Frame {
            data: "abc".into(),
            format: "png".into(),
            mime: "image/png".into(),
            width: 1000,
            height: 640,
            dpr: 1.5,
            url: "https://example.com".into(),
            title: "Example".into(),
        };
        let serialized = serde_json::to_value(&ev).unwrap();
        assert_eq!(serialized["type"], "frame");
        assert_eq!(serialized["format"], "png");
        assert_eq!(serialized["mime"], "image/png");
        assert_eq!(serialized["dpr"], 1.5);
    }

    fn decode_png_dimensions(b64: &str) -> (u32, u32) {
        use base64::Engine as _;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .expect("valid base64 PNG");
        assert!(
            raw.len() >= 24 && &raw[..8] == b"\x89PNG\r\n\x1a\n",
            "expected PNG signature"
        );
        let w = u32::from_be_bytes([raw[16], raw[17], raw[18], raw[19]]);
        let h = u32::from_be_bytes([raw[20], raw[21], raw[22], raw[23]]);
        (w, h)
    }

    #[tokio::test]
    async fn live_chromium_emits_physical_hidpi_png_frames_across_start_and_resize() {
        if discover_chromium_binary().is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("vc-brw-hidpi-{}", uuid::Uuid::new_v4()));
        let mgr = LiveBrowserManager::new(dir.clone());
        let st = mgr
            .start_with_dpr(
                StartBrowserReq {
                    url: Some("about:blank".into()),
                    width: Some(460),
                    height: Some(700),
                    visible: Some(false),
                },
                Some(1.5),
            )
            .await
            .expect("start headless browser at 1.5x");
        assert_eq!((st.width, st.height, st.dpr), (460, 700, 1.5));

        let initial_frame = mgr.latest_frame().await.expect("initial HiDPI PNG frame");
        match initial_frame {
            BrowserWsEvent::Frame {
                data,
                format,
                mime,
                width,
                height,
                dpr,
                ..
            } => {
                assert_eq!(format, "png");
                assert_eq!(mime, "image/png");
                assert_eq!((width, height, dpr), (460, 700, 1.5));
                assert_eq!(decode_png_dimensions(&data), (690, 1050));
            }
            other => panic!("expected Frame event, got {other:?}"),
        }

        mgr.resize_with_dpr(1100, 780, Some(1.5))
            .await
            .expect("resize narrow->wide at 1.5x");
        let resized_frame = mgr.latest_frame().await.expect("resized HiDPI PNG frame");
        match resized_frame {
            BrowserWsEvent::Frame {
                data,
                width,
                height,
                dpr,
                ..
            } => {
                assert_eq!((width, height, dpr), (1100, 780, 1.5));
                assert_eq!(decode_png_dimensions(&data), (1650, 1170));
            }
            other => panic!("expected Frame event, got {other:?}"),
        }

        mgr.stop().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mouse_events_keep_click_and_wheel_fields_separate() {
        let down = MouseEvent {
            event_type: "mousePressed",
            x: 10.5,
            y: 20.25,
            button: "invalid",
            click_count: 0,
            delta_x: -5.0,
            delta_y: 120.0,
        };
        assert_eq!(
            down.params().unwrap(),
            json!({
                "type": "mousePressed", "x": 10.5, "y": 20.25, "button": "left", "clickCount": 1
            })
        );
        let up = MouseEvent {
            event_type: "mouseReleased",
            button: "right",
            click_count: 2,
            ..down
        };
        assert_eq!(
            up.params().unwrap(),
            json!({
                "type": "mouseReleased", "x": 10.5, "y": 20.25, "button": "right", "clickCount": 2
            })
        );
        let moved = MouseEvent {
            event_type: "mouseMoved",
            ..down
        };
        assert_eq!(
            moved.params().unwrap(),
            json!({
                "type": "mouseMoved", "x": 10.5, "y": 20.25, "button": "none", "clickCount": 0
            })
        );
        let wheel = MouseEvent {
            event_type: "mouseWheel",
            ..down
        };
        assert_eq!(
            wheel.params().unwrap(),
            json!({
                "type": "mouseWheel", "x": 10.5, "y": 20.25, "button": "none", "clickCount": 0,
                "deltaX": -5.0, "deltaY": 120.0
            })
        );
        let invalid = MouseEvent {
            event_type: "unknown",
            ..down
        };
        assert!(matches!(invalid.params(), Err(BrowserError::Invalid(_))));
    }

    #[test]
    fn key_event_mapping_handles_text_special_keys_and_vk_codes() {
        // Printable ASCII letter populates text, unmodifiedText, code, and VK
        let letter = build_key_event_params("keyDown", "a", "", "", 0).unwrap();
        assert_eq!(letter["type"], "keyDown");
        assert_eq!(letter["key"], "a");
        assert_eq!(letter["code"], "KeyA");
        assert_eq!(letter["text"], "a");
        assert_eq!(letter["unmodifiedText"], "a");
        assert_eq!(letter["windowsVirtualKeyCode"], 65);

        // Digit and punctuation map cleanly
        let digit = build_key_event_params("keyDown", "7", "Digit7", "7", 0).unwrap();
        assert_eq!(digit["windowsVirtualKeyCode"], 55);
        assert_eq!(digit["text"], "7");
        assert_eq!(digit["unmodifiedText"], "7");

        let dot = build_key_event_params("keyDown", ".", "", "", 0).unwrap();
        assert_eq!(dot["windowsVirtualKeyCode"], 190);
        assert_eq!(dot["code"], "Period");
        assert_eq!(dot["text"], ".");

        // Enter sends carriage return text + VK 13
        let enter = build_key_event_params("keyDown", "Enter", "Enter", "", 0).unwrap();
        assert_eq!(enter["windowsVirtualKeyCode"], 13);
        assert_eq!(enter["text"], "\r");
        assert_eq!(enter["unmodifiedText"], "\r");

        // Control keys (Backspace, Tab, Escape, arrows) map VK codes without text
        for (k, expected_vk) in [
            ("Backspace", 8),
            ("Tab", 9),
            ("Escape", 27),
            ("ArrowLeft", 37),
            ("ArrowUp", 38),
            ("ArrowRight", 39),
            ("ArrowDown", 40),
        ] {
            let ev = build_key_event_params("keyDown", k, "", "", 0).unwrap();
            assert_eq!(
                ev["windowsVirtualKeyCode"], expected_vk,
                "VK mismatch for {k}"
            );
            assert!(ev.get("text").is_none(), "unexpected text for {k}");
        }

        // Ctrl+c shortcut does not inject printable text
        let ctrl_c = build_key_event_params("keyDown", "c", "KeyC", "", 2).unwrap();
        assert_eq!(ctrl_c["windowsVirtualKeyCode"], 67);
        assert!(ctrl_c.get("text").is_none());

        // keyUp never includes text
        let up = build_key_event_params("keyUp", "a", "KeyA", "a", 0).unwrap();
        assert!(up.get("text").is_none());
        assert!(up.get("unmodifiedText").is_none());
    }

    #[test]
    fn browser_safety_policy_and_url_checks_work() {
        assert_eq!(
            evaluate_browser_action("click", "Pay now", "https://paypal.com/checkout", "", false),
            BrowserVerdict::Deny(
                "Blocked: paypal.com is a financial site. Read-only viewing is allowed.".into()
            )
        );
        assert_eq!(
            evaluate_browser_action(
                "get_value",
                "password",
                "https://github.com",
                "password",
                false
            ),
            BrowserVerdict::Deny("Blocked: password fields cannot be read by automation.".into())
        );
        assert!(matches!(
            evaluate_browser_action("click_ref", "Submit form", "https://example.com", "", false),
            BrowserVerdict::Ask(_)
        ));
        assert_eq!(
            evaluate_browser_action("press", "Enter", "https://google.com", "", true),
            BrowserVerdict::Allow
        );
        assert!(matches!(
            evaluate_browser_action("press", "Enter", "https://github.com", "", false),
            BrowserVerdict::Ask(_)
        ));

        assert!(is_blocked_web_fetch("http://127.0.0.1:43127/api/health"));
        assert!(is_blocked_web_fetch(
            "http://169.254.169.254/latest/meta-data"
        ));
        assert!(!is_blocked_web_fetch("https://example.com/docs"));

        assert_eq!(
            normalize_browser_url("claude.ai").unwrap(),
            "https://claude.ai/"
        );
        assert_eq!(
            normalize_browser_url("localhost:3000").unwrap(),
            "http://localhost:3000/"
        );
        assert!(normalize_browser_url("javascript:alert(1)").is_err());
        assert!(normalize_browser_url("file:///C:/Windows/win.ini").is_err());
    }

    #[tokio::test]
    async fn browser_cleanup_sweeps_stale_pid_lockfiles_and_fast_fails_early_exit() {
        let dir = std::env::temp_dir().join(format!("vc-brw-clean-{}", uuid::Uuid::new_v4()));
        let mgr = LiveBrowserManager::new(dir.clone());
        let profile = mgr.profile_dir();
        std::fs::create_dir_all(&profile).unwrap();

        // Spawn a sleeping child process whose commandline references `profile`
        // (and on Windows spawns a child process so tree-kill is exercised).
        #[cfg(windows)]
        let mut stale_child = {
            let mut c = std::process::Command::new("cmd");
            crate::adapters::no_window_std(&mut c);
            c.args([
                "/C",
                "ping",
                "-n",
                "30",
                "127.0.0.1",
                ">nul",
                "&",
                "rem",
                &profile.display().to_string(),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
        };
        #[cfg(not(windows))]
        let mut stale_child = std::process::Command::new("sh")
            .args(["-c", &format!("sleep 30 # {}", profile.display())])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let stale_pid = stale_child.id();
        std::fs::write(profile.join("browser.pid"), stale_pid.to_string()).unwrap();
        for f in [
            "SingletonLock",
            "SingletonCookie",
            "SingletonSocket",
            "lockfile",
        ] {
            std::fs::write(profile.join(f), "stale").unwrap();
        }

        cleanup_stale_browser_profile(&profile);

        // Verify stale process was tree-killed and all lockfiles + browser.pid removed.
        let mut exited = false;
        for _ in 0..20 {
            if matches!(stale_child.try_wait(), Ok(Some(_))) {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if !exited {
            let _ = stale_child.kill();
            let _ = stale_child.wait();
        }
        assert!(
            exited,
            "stale browser PID {stale_pid} should be killed during cleanup"
        );
        for f in [
            "browser.pid",
            "SingletonLock",
            "SingletonCookie",
            "SingletonSocket",
            "lockfile",
        ] {
            assert!(!profile.join(f).exists(), "{f} should be cleaned up");
        }

        // Fast-fail check: wait_for_cdp_ws_url must return quickly when child exits immediately.
        let unused_port = pick_ephemeral_port().unwrap();
        #[cfg(windows)]
        let mut quick_exit_child = {
            let mut c = Command::new("cmd");
            crate::adapters::no_window_tokio(&mut c);
            c.args(["/C", "exit", "1"])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap()
        };
        #[cfg(not(windows))]
        let mut quick_exit_child = Command::new("sh")
            .args(["-c", "exit 1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();

        let started = std::time::Instant::now();
        let res = wait_for_cdp_ws_url(unused_port, &mut quick_exit_child).await;
        assert!(res.is_err());
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "wait_for_cdp_ws_url took too long ({:?}) on early exit",
            started.elapsed()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
