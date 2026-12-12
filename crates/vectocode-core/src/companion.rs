use crate::adapters::is_test_adapter_mode;
use crate::db::{Db, now_ms};
use crate::orchestrator::reviewable_triage_items;
use crate::quota::{QuotaSnapshot, fetch_quota_snapshot};
use crate::vault::SecretVault;
use chrono::{DateTime, Utc};
use rand_core::{OsRng, RngCore};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CompanionError {
    #[error("{0}")]
    Invalid(String),
    #[error("Unauthorized companion request.")]
    Unauthorized,
    #[error("db error: {0}")]
    Db(#[from] crate::db::DbError),
}

pub type CompanionResult<T> = Result<T, CompanionError>;

fn ts_to_iso(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

pub fn sha256_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopCapabilities {
    pub mode: String,
    pub native_dialog: bool,
    pub tray_supported: bool,
    pub keep_awake_active: bool,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickFolderResult {
    pub canceled: bool,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeepAwakeResult {
    pub enabled: bool,
    pub applied: bool,
}

#[derive(Clone, Default)]
pub struct KeepAwakeController {
    enabled: Arc<AtomicBool>,
}

#[cfg(windows)]
unsafe extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

impl KeepAwakeController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    /// Applies keep-computer-awake state cleanly (real Windows `SetThreadExecutionState` FFI;
    /// deterministic no-op under `VECTOCODE_TEST_ADAPTER=1` so tests never alter host power policy).
    pub fn set_enabled(&self, enabled: bool) -> KeepAwakeResult {
        self.enabled.store(enabled, Ordering::SeqCst);
        if is_test_adapter_mode() {
            return KeepAwakeResult {
                enabled,
                applied: true,
            };
        }
        #[cfg(windows)]
        {
            const ES_CONTINUOUS: u32 = 0x8000_0000;
            const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
            let flags = if enabled {
                ES_CONTINUOUS | ES_SYSTEM_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            let prev = unsafe { SetThreadExecutionState(flags) };
            KeepAwakeResult {
                enabled,
                applied: prev != 0,
            }
        }
        #[cfg(not(windows))]
        {
            KeepAwakeResult {
                enabled,
                applied: true,
            }
        }
    }
}

pub fn desktop_capabilities(keep_awake: &KeepAwakeController) -> DesktopCapabilities {
    let is_desktop = std::env::var("VECTOCODE_DESKTOP").ok().as_deref() == Some("1");
    DesktopCapabilities {
        mode: if is_desktop {
            "desktop".to_string()
        } else {
            "server".to_string()
        },
        native_dialog: true,
        tray_supported: true,
        keep_awake_active: keep_awake.is_enabled(),
        version: crate::version().to_string(),
    }
}

#[cfg(windows)]
mod win_dialog {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_FILE_OPEN_DIALOG: Guid = Guid {
        data1: 0xDC1C_5A9C,
        data2: 0xE88A,
        data3: 0x4DDE,
        data4: [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7],
    };

    const IID_IFILE_OPEN_DIALOG: Guid = Guid {
        data1: 0xD57C_7288,
        data2: 0xD4AD,
        data3: 0x4768,
        data4: [0xBE, 0x02, 0x9D, 0x96, 0x95, 0x32, 0xD9, 0x60],
    };

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const FOS_PICKFOLDERS: u32 = 0x0000_0020;
    const FOS_FORCEFILESYSTEM: u32 = 0x0000_0040;
    const FOS_ALLOWMULTISELECT: u32 = 0x0000_0200;
    const FOS_PATHMUSTEXIST: u32 = 0x0000_0800;
    const FOS_FILEMUSTEXIST: u32 = 0x0000_1000;
    const SIGDN_FILESYSPATH: u32 = 0x8005_8000;

    #[repr(C)]
    struct IShellItem {
        lp_vtbl: *const IShellItemVtbl,
    }

    #[repr(C)]
    struct IShellItemVtbl {
        _query_interface: *const c_void,
        _add_ref: *const c_void,
        release: unsafe extern "system" fn(*mut IShellItem) -> u32,
        _bind_to_handler: *const c_void,
        _get_parent: *const c_void,
        get_display_name: unsafe extern "system" fn(*mut IShellItem, u32, *mut *mut u16) -> i32,
    }

    #[repr(C)]
    struct IShellItemArray {
        lp_vtbl: *const IShellItemArrayVtbl,
    }

    #[repr(C)]
    struct IShellItemArrayVtbl {
        _query_interface: *const c_void,
        _add_ref: *const c_void,
        release: unsafe extern "system" fn(*mut IShellItemArray) -> u32,
        _bind_to_handler: *const c_void,
        _get_property_store: *const c_void,
        _get_property_description_list: *const c_void,
        _get_attributes: *const c_void,
        get_count: unsafe extern "system" fn(*mut IShellItemArray, *mut u32) -> i32,
        get_item_at:
            unsafe extern "system" fn(*mut IShellItemArray, u32, *mut *mut IShellItem) -> i32,
    }

    #[repr(C)]
    struct IFileOpenDialog {
        lp_vtbl: *const IFileOpenDialogVtbl,
    }

    #[repr(C)]
    struct IFileOpenDialogVtbl {
        _query_interface: *const c_void,
        _add_ref: *const c_void,
        release: unsafe extern "system" fn(*mut IFileOpenDialog) -> u32,
        show: unsafe extern "system" fn(*mut IFileOpenDialog, *mut c_void) -> i32,
        _set_file_types: *const c_void,
        _set_file_type_index: *const c_void,
        _get_file_type_index: *const c_void,
        _advise: *const c_void,
        _unadvise: *const c_void,
        set_options: unsafe extern "system" fn(*mut IFileOpenDialog, u32) -> i32,
        get_options: unsafe extern "system" fn(*mut IFileOpenDialog, *mut u32) -> i32,
        _set_default_folder: *const c_void,
        _set_folder: *const c_void,
        _get_folder: *const c_void,
        _get_current_selection: *const c_void,
        _set_file_name: *const c_void,
        _get_file_name: *const c_void,
        set_title: unsafe extern "system" fn(*mut IFileOpenDialog, *const u16) -> i32,
        _set_ok_button_label: *const c_void,
        _set_file_name_label: *const c_void,
        get_result: unsafe extern "system" fn(*mut IFileOpenDialog, *mut *mut IShellItem) -> i32,
        _add_place: *const c_void,
        _set_default_extension: *const c_void,
        _close: *const c_void,
        _set_client_guid: *const c_void,
        _clear_client_data: *const c_void,
        _set_filter: *const c_void,
        get_results:
            unsafe extern "system" fn(*mut IFileOpenDialog, *mut *mut IShellItemArray) -> i32,
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
        fn CoTaskMemFree(pv: *mut c_void);
    }

    fn to_wide_z(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    unsafe fn shell_item_path(item: *mut IShellItem) -> Option<String> {
        if item.is_null() {
            return None;
        }
        let mut ptr: *mut u16 = null_mut();
        let hr =
            unsafe { ((*(*item).lp_vtbl).get_display_name)(item, SIGDN_FILESYSPATH, &mut ptr) };
        if hr < 0 || ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while unsafe { *ptr.add(len) } != 0 {
            len += 1;
        }
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        let path = String::from_utf16_lossy(slice).replace('\\', "/");
        unsafe { CoTaskMemFree(ptr.cast()) };
        (!path.is_empty()).then_some(path)
    }

    struct ComInitGuard {
        should_uninit: bool,
    }

    impl Drop for ComInitGuard {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn run_open_dialog(title: &str, folder_mode: bool, show_dialog: bool) -> Vec<String> {
        let hr_init = unsafe {
            CoInitializeEx(
                null_mut(),
                COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };
        let _guard = ComInitGuard {
            should_uninit: hr_init >= 0,
        };
        if hr_init < 0 && hr_init != -0x7FFE_FEFA_i32 {
            // RPC_E_CHANGED_MODE = 0x80010106 (-2147417850) still permits CoCreateInstance
            const RPC_E_CHANGED_MODE: i32 = -2147417850;
            if hr_init != RPC_E_CHANGED_MODE {
                return Vec::new();
            }
        }

        let mut raw_dlg: *mut c_void = null_mut();
        let hr_create = unsafe {
            CoCreateInstance(
                &CLSID_FILE_OPEN_DIALOG,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IFILE_OPEN_DIALOG,
                &mut raw_dlg,
            )
        };
        if hr_create < 0 || raw_dlg.is_null() {
            return Vec::new();
        }

        let dlg = raw_dlg.cast::<IFileOpenDialog>();
        let mut opts: u32 = 0;
        let _ = unsafe { ((*(*dlg).lp_vtbl).get_options)(dlg, &mut opts) };
        let extra = if folder_mode {
            FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST
        } else {
            FOS_FORCEFILESYSTEM | FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST
        };
        let _ = unsafe { ((*(*dlg).lp_vtbl).set_options)(dlg, opts | extra) };
        let wide_title = to_wide_z(title);
        let _ = unsafe { ((*(*dlg).lp_vtbl).set_title)(dlg, wide_title.as_ptr()) };

        let mut out = Vec::new();
        if show_dialog {
            let hr_show = unsafe { ((*(*dlg).lp_vtbl).show)(dlg, null_mut()) };
            if hr_show >= 0 {
                if folder_mode {
                    let mut item: *mut IShellItem = null_mut();
                    let hr_res = unsafe { ((*(*dlg).lp_vtbl).get_result)(dlg, &mut item) };
                    if hr_res >= 0 && !item.is_null() {
                        if let Some(p) = unsafe { shell_item_path(item) } {
                            out.push(p);
                        }
                        unsafe { ((*(*item).lp_vtbl).release)(item) };
                    }
                } else {
                    let mut arr: *mut IShellItemArray = null_mut();
                    let hr_res = unsafe { ((*(*dlg).lp_vtbl).get_results)(dlg, &mut arr) };
                    if hr_res >= 0 && !arr.is_null() {
                        let mut count: u32 = 0;
                        let _ = unsafe { ((*(*arr).lp_vtbl).get_count)(arr, &mut count) };
                        for i in 0..count {
                            let mut item: *mut IShellItem = null_mut();
                            let hr_item =
                                unsafe { ((*(*arr).lp_vtbl).get_item_at)(arr, i, &mut item) };
                            if hr_item >= 0 && !item.is_null() {
                                if let Some(p) = unsafe { shell_item_path(item) } {
                                    out.push(p);
                                }
                                unsafe { ((*(*item).lp_vtbl).release)(item) };
                            }
                        }
                        unsafe { ((*(*arr).lp_vtbl).release)(arr) };
                    }
                }
            }
        }

        unsafe { ((*(*dlg).lp_vtbl).release)(dlg) };
        out
    }

    pub fn pick_folder(title: &str) -> Option<String> {
        run_open_dialog(title, true, true).into_iter().next()
    }

    pub fn pick_files(title: &str) -> Vec<String> {
        run_open_dialog(title, false, true)
    }

    #[cfg(test)]
    pub fn smoke_test_com_setup() -> bool {
        let hr_init = unsafe {
            CoInitializeEx(
                null_mut(),
                COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };
        let _guard = ComInitGuard {
            should_uninit: hr_init >= 0,
        };
        let mut raw_dlg: *mut c_void = null_mut();
        let hr_create = unsafe {
            CoCreateInstance(
                &CLSID_FILE_OPEN_DIALOG,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IFILE_OPEN_DIALOG,
                &mut raw_dlg,
            )
        };
        if hr_create < 0 || raw_dlg.is_null() {
            return false;
        }
        let dlg = raw_dlg.cast::<IFileOpenDialog>();
        let mut opts: u32 = 0;
        let hr_opt = unsafe { ((*(*dlg).lp_vtbl).get_options)(dlg, &mut opts) };
        let hr_set = unsafe {
            ((*(*dlg).lp_vtbl).set_options)(dlg, opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
        };
        let t = to_wide_z("Choose project folder");
        let hr_title = unsafe { ((*(*dlg).lp_vtbl).set_title)(dlg, t.as_ptr()) };
        unsafe { ((*(*dlg).lp_vtbl).release)(dlg) };
        hr_opt >= 0 && hr_set >= 0 && hr_title >= 0
    }
}

#[cfg(target_os = "macos")]
fn os_pick_folder(title: &str) -> Option<String> {
    let escaped = title.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!("POSIX path of (choose folder with prompt \"{escaped}\")");
    let out = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn os_pick_folder(title: &str) -> Option<String> {
    let out = std::process::Command::new("zenity")
        .args(["--file-selection", "--directory", "--title", title])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let trimmed = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

#[cfg(target_os = "macos")]
fn os_pick_files(title: &str) -> Vec<String> {
    let escaped = title.replace('\\', "\\\\").replace('"', "\\\"");
    let script = format!(
        "set chosen to choose file with prompt \"{escaped}\" with multiple selections allowed\nset out to \"\"\nrepeat with f in chosen\nset out to out & POSIX path of f & linefeed\nend repeat\nreturn out"
    );
    let Ok(out) = std::process::Command::new("osascript")
        .args(["-e", &script])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn os_pick_files(title: &str) -> Vec<String> {
    let Ok(out) = std::process::Command::new("zenity")
        .args([
            "--file-selection",
            "--multiple",
            "--separator=\n",
            "--title",
            title,
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Opens the OS's modern native folder picker dialog (`IFileOpenDialog` on Windows), or returns
/// `VECTOCODE_TEST_PICK_FOLDER` deterministically when `VECTOCODE_TEST_ADAPTER=1`.
pub fn pick_folder(title: Option<&str>) -> PickFolderResult {
    if is_test_adapter_mode() {
        let picked = std::env::var("VECTOCODE_TEST_PICK_FOLDER")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        return match picked {
            Some(p) => PickFolderResult {
                canceled: false,
                path: Some(p.replace('\\', "/")),
            },
            None => PickFolderResult {
                canceled: true,
                path: None,
            },
        };
    }

    let safe_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Choose project folder")
        .to_string();

    // Run COM STA / native dialog on a fresh OS thread so it never conflicts with Tokio workers.
    let picked = std::thread::spawn(move || {
        #[cfg(windows)]
        {
            win_dialog::pick_folder(&safe_title)
        }
        #[cfg(not(windows))]
        {
            os_pick_folder(&safe_title)
        }
    })
    .join()
    .ok()
    .flatten();

    match picked {
        Some(p) => PickFolderResult {
            canceled: false,
            path: Some(p.replace('\\', "/")),
        },
        None => PickFolderResult {
            canceled: true,
            path: None,
        },
    }
}

/// Opens the OS's modern native multi-file picker dialog for attaching files or images.
pub fn pick_files(title: Option<&str>) -> Vec<String> {
    if is_test_adapter_mode() {
        return std::env::var("VECTOCODE_TEST_PICK_FILES")
            .ok()
            .map(|s| {
                s.split(';')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(|p| p.replace('\\', "/"))
                    .collect()
            })
            .unwrap_or_default();
    }

    let safe_title = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Attach files or images")
        .to_string();

    std::thread::spawn(move || {
        #[cfg(windows)]
        {
            win_dialog::pick_files(&safe_title)
        }
        #[cfg(not(windows))]
        {
            os_pick_files(&safe_title)
        }
    })
    .join()
    .ok()
    .unwrap_or_default()
    .into_iter()
    .map(|p| p.replace('\\', "/"))
    .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionStatus {
    pub paired: bool,
    pub active_tokens: usize,
    pub last_paired_at: Option<String>,
    pub pairing_code_hint: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionPairResult {
    pub pairing_code: String,
    pub token: String,
    pub expires_at: String,
    pub companion_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompanionOverview {
    pub needs_ok: Vec<Value>,
    pub pending_artifacts: Vec<Value>,
    pub active_threads: Vec<Value>,
    pub quotas: QuotaSnapshot,
}

pub fn companion_status(db: &Db) -> CompanionResult<CompanionStatus> {
    let now = now_ms();
    let (count, last_at, hint) = db.with(|c| {
        let count: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM companion_tokens WHERE revoked = 0 AND expires_at > ?1",
                params![now],
                |r| r.get(0),
            )
            .unwrap_or(0);
        let latest: Option<(i64, String)> = c
            .query_row(
                "SELECT created_at, pairing_code FROM companion_tokens
                 WHERE revoked = 0 AND expires_at > ?1
                 ORDER BY created_at DESC LIMIT 1",
                params![now],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (last_at, hint) = match latest {
            Some((ts, code)) => {
                let h = if code.len() >= 4 {
                    format!("{}**{}", &code[..2], &code[code.len() - 2..])
                } else {
                    "VC****".to_string()
                };
                (Some(ts_to_iso(ts)), Some(h))
            }
            None => (None, None),
        };
        Ok((count.max(0) as usize, last_at, hint))
    })?;

    Ok(CompanionStatus {
        paired: count > 0,
        active_tokens: count,
        last_paired_at: last_at,
        pairing_code_hint: hint,
    })
}

pub fn pair_companion(db: &Db, label: Option<&str>) -> CompanionResult<CompanionPairResult> {
    let mut rand_bytes = [0u8; 24];
    OsRng.fill_bytes(&mut rand_bytes);
    let hex_tok: String = rand_bytes.iter().map(|b| format!("{b:02x}")).collect();
    let token = format!("vcc_{hex_tok}");
    let token_hash = sha256_hex(&token);

    let mut code_bytes = [0u8; 2];
    OsRng.fill_bytes(&mut code_bytes);
    let num = u16::from_be_bytes(code_bytes) % 9000 + 1000;
    let pairing_code = format!("VC{num}");

    let id = format!("cmpk_{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let now = now_ms();
    let expires_at = now + 24 * 3_600_000;
    let clean_label = label.unwrap_or("Phone Companion").trim().to_string();

    db.with(|c| {
        c.execute(
            "INSERT INTO companion_tokens (id, label, pairing_code, token_hash, revoked, expires_at, created_at)
             VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6)",
            params![id, clean_label, pairing_code, token_hash, expires_at, now],
        )?;
        Ok(())
    })?;

    Ok(CompanionPairResult {
        pairing_code,
        token,
        expires_at: ts_to_iso(expires_at),
        companion_url: "/?view=companion".to_string(),
    })
}

pub fn revoke_companion(db: &Db, pairing_code: Option<&str>) -> CompanionResult<usize> {
    let changed = db.with(|c| {
        let n = if let Some(code) = pairing_code.map(str::trim).filter(|s| !s.is_empty()) {
            c.execute(
                "UPDATE companion_tokens SET revoked = 1 WHERE revoked = 0 AND UPPER(pairing_code) = UPPER(?1)",
                params![code],
            )?
        } else {
            c.execute(
                "UPDATE companion_tokens SET revoked = 1 WHERE revoked = 0",
                [],
            )?
        };
        Ok(n)
    })?;
    Ok(changed)
}

pub fn verify_companion_auth(
    db: &Db,
    auth_header: Option<&str>,
    code_header: Option<&str>,
) -> bool {
    let now = now_ms();
    if let Some(auth) = auth_header {
        let trimmed = auth.trim();
        let bearer = trimmed
            .strip_prefix("Bearer ")
            .or_else(|| trimmed.strip_prefix("bearer "))
            .map(str::trim)
            .unwrap_or("");
        if !bearer.is_empty() {
            let hash = sha256_hex(bearer);
            let ok = db
                .with(|c| {
                    Ok(c.query_row(
                        "SELECT 1 FROM companion_tokens WHERE token_hash = ?1 AND revoked = 0 AND expires_at > ?2",
                        params![hash, now],
                        |_| Ok(true),
                    )
                    .optional()?
                    .unwrap_or(false))
                })
                .unwrap_or(false);
            if ok {
                return true;
            }
        }
    }
    if let Some(code) = code_header.map(str::trim).filter(|s| !s.is_empty()) {
        let ok = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT 1 FROM companion_tokens WHERE UPPER(pairing_code) = UPPER(?1) AND revoked = 0 AND expires_at > ?2",
                    params![code, now],
                    |_| Ok(true),
                )
                .optional()?
                .unwrap_or(false))
            })
            .unwrap_or(false);
        if ok {
            return true;
        }
    }
    false
}

pub async fn build_companion_overview(
    db: &Db,
    vault: &SecretVault,
) -> CompanionResult<CompanionOverview> {
    let masker = vault.masker();
    let needs_ok: Vec<Value> = reviewable_triage_items(db, None)
        .await?
        .into_iter()
        .filter(|i| i.bucket == "Needs OK" && i.status == "pending")
        .map(|i| {
            json!({
                "id": i.id,
                "reviewToken": i.review_token,
                "projectId": i.project_id,
                "threadId": i.thread_id,
                "title": masker.mask(&i.title),
                "summary": masker.mask(&i.summary),
                "bucket": i.bucket,
                "status": i.status,
                "createdAt": i.created_at
            })
        })
        .collect();

    let pending_artifacts: Vec<Value> = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project_id, thread_id, title, kind, status, version
             FROM artifacts WHERE status = 'pending' ORDER BY created_at DESC LIMIT 30",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "projectId": r.get::<_, String>(1)?,
                    "threadId": r.get::<_, String>(2)?,
                    "title": masker.mask(&r.get::<_, String>(3)?),
                    "kind": r.get::<_, String>(4)?,
                    "status": r.get::<_, String>(5)?,
                    "version": r.get::<_, i64>(6)?
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })?;

    let active_threads: Vec<Value> = db.with(|c| {
        let mut stmt = c.prepare(
            "SELECT id, project_id, title, mode, status, updated_at
             FROM threads WHERE archived = 0 ORDER BY updated_at DESC LIMIT 20",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(json!({
                    "id": r.get::<_, String>(0)?,
                    "projectId": r.get::<_, String>(1)?,
                    "title": masker.mask(&r.get::<_, String>(2)?),
                    "gear": r.get::<_, String>(3)?,
                    "status": r.get::<_, String>(4)?,
                    "updatedAt": ts_to_iso(r.get::<_, i64>(5)?)
                }))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })?;

    let quotas = fetch_quota_snapshot(db).await;

    Ok(CompanionOverview {
        needs_ok,
        pending_artifacts,
        active_threads,
        quotas,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn companion_pairing_hashing_verification_and_revocation() {
        let dir = std::env::temp_dir().join(format!("vc-comp-test-{}", uuid::Uuid::new_v4()));
        let db = Db::open_in_dir(&dir).unwrap();

        let st0 = companion_status(&db).unwrap();
        assert!(!st0.paired);
        assert_eq!(st0.active_tokens, 0);

        let paired = pair_companion(&db, Some("Test Phone")).unwrap();
        assert!(paired.token.starts_with("vcc_"));
        assert!(paired.pairing_code.starts_with("VC"));

        // Plaintext token is NEVER stored in SQLite
        let raw_hash: String = db
            .with(|c| {
                Ok(c.query_row(
                    "SELECT token_hash FROM companion_tokens WHERE pairing_code = ?1",
                    params![paired.pairing_code],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_ne!(raw_hash, paired.token);
        assert_eq!(raw_hash, sha256_hex(&paired.token));

        assert!(verify_companion_auth(
            &db,
            Some(&format!("Bearer {}", paired.token)),
            None
        ));
        assert!(verify_companion_auth(&db, None, Some(&paired.pairing_code)));
        assert!(!verify_companion_auth(&db, Some("Bearer vcc_wrong"), None));
        assert!(!verify_companion_auth(&db, None, None));

        let st1 = companion_status(&db).unwrap();
        assert!(st1.paired);
        assert_eq!(st1.active_tokens, 1);

        let revoked = revoke_companion(&db, Some(&paired.pairing_code)).unwrap();
        assert_eq!(revoked, 1);
        assert!(!verify_companion_auth(
            &db,
            Some(&format!("Bearer {}", paired.token)),
            None
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn win_file_open_dialog_com_vtables_initialize_cleanly() {
        assert!(
            win_dialog::smoke_test_com_setup(),
            "IFileOpenDialog COM instantiation and vtable setup should succeed on Windows"
        );
    }
}
