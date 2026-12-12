#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{Assets, Manager, Runtime, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tracing_subscriber::EnvFilter;
use url::Url;
use vectocode_core::companion::{PickFolderResult, sha256_hex};
use vectocode_core::db::resolve_data_dir;
use vectocode_server::{AppState, build_router, resolve_ui_dist_dir};

struct DesktopServerInfo {
    base_url: String,
    state: Arc<AppState>,
    data_dir: PathBuf,
}

#[tauri::command]
fn get_server_url(info: tauri::State<'_, DesktopServerInfo>) -> String {
    info.base_url.clone()
}

#[tauri::command]
async fn pick_project_folder(app: tauri::AppHandle, title: Option<String>) -> PickFolderResult {
    let dialog_title = title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Choose project folder")
        .to_string();
    tokio::task::spawn_blocking(move || {
        let picked = app
            .dialog()
            .file()
            .set_title(&dialog_title)
            .blocking_pick_folder();
        match picked.and_then(|fp| fp.into_path().ok()) {
            Some(path) => PickFolderResult {
                canceled: false,
                path: Some(path.to_string_lossy().replace('\\', "/")),
            },
            None => PickFolderResult {
                canceled: true,
                path: None,
            },
        }
    })
    .await
    .unwrap_or(PickFolderResult {
        canceled: true,
        path: None,
    })
}

fn sanitize_asset_rel_path(raw_key: &str) -> Option<PathBuf> {
    let trimmed = raw_key.trim_start_matches(['/', '\\']);
    if trimmed.is_empty() {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

fn extract_embedded_ui_dist<R: Runtime>(assets: &dyn Assets<R>, data_dir: &Path) -> Option<PathBuf> {
    let target_dir = data_dir.join("ui-dist");
    let index_bytes = assets
        .get(&"index.html".into())
        .or_else(|| assets.get(&"/index.html".into()))?;

    let existing_index = std::fs::read(target_dir.join("index.html")).ok();
    let index_changed = existing_index.as_deref() != Some(index_bytes.as_ref());
    if index_changed && target_dir.join("assets").is_dir() {
        let _ = std::fs::remove_dir_all(target_dir.join("assets"));
    }

    std::fs::create_dir_all(&target_dir).ok()?;

    for (key, _) in assets.iter() {
        let Some(rel) = sanitize_asset_rel_path(key.as_ref()) else {
            continue;
        };
        let Some(bytes) = assets.get(&key.as_ref().into()) else {
            continue;
        };
        let dest = target_dir.join(&rel);
        if let Some(parent) = dest.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let needs_write = std::fs::read(&dest)
            .map(|existing| existing.as_slice() != bytes.as_ref())
            .unwrap_or(true);
        if needs_write {
            let tmp = dest.with_extension(format!("tmp.{}", std::process::id()));
            if std::fs::write(&tmp, bytes.as_ref()).is_ok() {
                if std::fs::rename(&tmp, &dest).is_err() {
                    let _ = std::fs::write(&dest, bytes.as_ref());
                    let _ = std::fs::remove_file(&tmp);
                }
            }
        }
    }

    if target_dir.join("index.html").is_file() {
        Some(target_dir)
    } else {
        None
    }
}

fn find_ui_dist<R: Runtime>(assets: &dyn Assets<R>, data_dir: &Path) -> PathBuf {
    let direct = resolve_ui_dist_dir();
    if direct.join("index.html").is_file() {
        return direct;
    }
    if let Ok(exe) = std::env::current_exe() {
        for ancestor in exe.ancestors().skip(1).take(5) {
            let candidate = ancestor.join("ui").join("dist");
            if candidate.join("index.html").is_file() {
                return candidate;
            }
        }
    }
    if let Some(extracted) = extract_embedded_ui_dist(assets, data_dir) {
        tracing::info!(
            "Using embedded VectoCode UI assets extracted to {}",
            extracted.display()
        );
        return extracted;
    }
    direct
}

#[derive(serde::Serialize, serde::Deserialize)]
struct DesktopInstanceLock {
    pid: u32,
    port: u16,
    token: String,
}

struct InstanceLockGuard {
    path: PathBuf,
    pid: u32,
}

fn remove_own_instance_lock(data_dir: &Path, owner_pid: u32) {
    let lock_path = instance_lock_path(data_dir);
    if let Ok(raw) = std::fs::read_to_string(&lock_path)
        && let Ok(lock) = serde_json::from_str::<DesktopInstanceLock>(&raw)
        && lock.pid == owner_pid
    {
        let _ = std::fs::remove_file(&lock_path);
    }
}

fn shutdown_desktop_runtime(state: &AppState, data_dir: &Path) {
    let _ = state.keep_awake.set_enabled(false);
    let browser = state.live_browser.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            rt.block_on(async {
                let _ = tokio::time::timeout(Duration::from_secs(3), browser.stop()).await;
            });
        }
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(Duration::from_secs(4));
    state.live_browser.force_kill_active_tree();
    remove_own_instance_lock(data_dir, std::process::id());
}

impl Drop for InstanceLockGuard {
    fn drop(&mut self) {
        if let Some(data_dir) = self.path.parent() {
            remove_own_instance_lock(data_dir, self.pid);
        }
    }
}

fn instance_lock_path(data_dir: &Path) -> PathBuf {
    data_dir.join("desktop-instance.json")
}

fn present_window<R: Runtime>(win: &WebviewWindow<R>) {
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}

fn try_focus_existing_instance(data_dir: &Path) -> bool {
    if std::env::var("VECTOCODE_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .is_some_and(|p| p != 0)
    {
        return false;
    }
    let path = instance_lock_path(data_dir);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return false;
    };
    let Ok(lock) = serde_json::from_str::<DesktopInstanceLock>(&raw) else {
        let _ = std::fs::remove_file(&path);
        return false;
    };
    if lock.port == 0 || lock.token.trim().is_empty() {
        let _ = std::fs::remove_file(&path);
        return false;
    }

    let addr = SocketAddr::from(([127, 0, 0, 1], lock.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(350)) else {
        let _ = std::fs::remove_file(&path);
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(700)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));

    let body = serde_json::json!({ "token": lock.token }).to_string();
    let req = format!(
        "POST /api/desktop/focus HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        lock.port,
        body.len(),
        body
    );
    if stream.write_all(req.as_bytes()).is_err() {
        return false;
    }
    let mut resp = [0u8; 256];
    let Ok(n) = stream.read(&mut resp) else {
        return false;
    };
    let head = String::from_utf8_lossy(&resp[..n]);
    if head.starts_with("HTTP/1.1 200") || head.starts_with("HTTP/1.0 200") {
        return true;
    }
    false
}

fn new_instance_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    sha256_hex(&format!("vc-desktop:{}:{nanos}", std::process::id()))
}

fn prune_stale_webview_sessions(sessions_root: &Path) {
    let Ok(rd) = std::fs::read_dir(sessions_root) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            // Best-effort cleanup: Windows keeps actively locked WebView2 directories intact.
            let _ = std::fs::remove_dir_all(&p);
        }
    }
}

fn build_main_window<R: Runtime>(
    app: &tauri::App<R>,
    startup_url: &Url,
    data_dir: &Path,
) -> Result<WebviewWindow<R>, String> {
    let primary = WebviewWindowBuilder::new(
        app,
        "main",
        WebviewUrl::External(startup_url.clone()),
    )
    .title("VectoCode")
    .inner_size(1400.0, 880.0)
    .min_inner_size(960.0, 620.0)
    .resizable(true)
    .visible(true)
    .focused(true)
    .build();

    match primary {
        Ok(win) => Ok(win),
        Err(first_err) => {
            tracing::warn!(
                "Primary WebView2 profile unavailable ({}); falling back to isolated session directory",
                first_err
            );
            let sessions_root = data_dir.join("webview-sessions");
            prune_stale_webview_sessions(&sessions_root);
            let session_dir = sessions_root.join(format!("run-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&session_dir);
            let fallback_label = format!("main-{}", std::process::id());
            WebviewWindowBuilder::new(
                app,
                fallback_label,
                WebviewUrl::External(startup_url.clone()),
            )
            .title("VectoCode")
            .inner_size(1400.0, 880.0)
            .min_inner_size(960.0, 620.0)
            .resizable(true)
            .visible(true)
            .focused(true)
            .data_directory(session_dir)
            .build()
            .map_err(|second_err| {
                format!("primary WebView failed ({first_err}); fallback WebView failed ({second_err})")
            })
        }
    }
}

fn report_fatal_startup_error(data_dir: &Path, msg: &str) {
    tracing::error!("{}", msg);
    let _ = std::fs::create_dir_all(data_dir);
    let log_path = data_dir.join("desktop-startup.log");
    let _ = std::fs::write(&log_path, format!("{msg}\n"));

    #[cfg(windows)]
    if std::env::var("VECTOCODE_TEST_ADAPTER").ok().as_deref() != Some("1") {
        unsafe extern "system" {
            fn MessageBoxW(
                hwnd: *mut std::ffi::c_void,
                text: *const u16,
                caption: *const u16,
                kind: u32,
            ) -> i32;
        }
        let body: Vec<u16> = format!(
            "VectoCode could not open its desktop window.\n\n{msg}\n\nLog saved to: {}",
            log_path.display()
        )
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
        let title: Vec<u16> = "VectoCode Startup Error"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            MessageBoxW(std::ptr::null_mut(), body.as_ptr(), title.as_ptr(), 0x10);
        }
    }
}

fn start_embedded_server<R: Runtime>(
    assets: &dyn Assets<R>,
    data_dir: &Path,
) -> Result<(SocketAddr, String, Arc<AppState>), String> {
    let ui_dist = find_ui_dist(assets, data_dir);
    let state = Arc::new(AppState::new(data_dir.to_path_buf(), ui_dist)?);
    let explicit_port: Option<u16> = std::env::var("VECTOCODE_PORT")
        .ok()
        .and_then(|s| s.parse().ok());

    let (tx, rx) = std::sync::mpsc::channel::<Result<SocketAddr, String>>();
    let server_state = state.clone();

    std::thread::spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
        {
            Ok(rt) => rt,
            Err(e) => {
                let _ = tx.send(Err(format!("tokio runtime failed: {e}")));
                return;
            }
        };
        rt.block_on(async move {
            let listener = match explicit_port {
                Some(port) => {
                    let bind_addr = SocketAddr::from(([127, 0, 0, 1], port));
                    match tokio::net::TcpListener::bind(bind_addr).await {
                        Ok(l) => l,
                        Err(e) => {
                            let _ = tx.send(Err(format!("failed to bind {bind_addr}: {e}")));
                            return;
                        }
                    }
                }
                None => {
                    // Default desktop runs prefer 43127 so GitHub OAuth callbacks stay stable across restarts.
                    let preferred = SocketAddr::from(([127, 0, 0, 1], 43127));
                    match tokio::net::TcpListener::bind(preferred).await {
                        Ok(l) => l,
                        Err(_) => {
                            let fallback = SocketAddr::from(([127, 0, 0, 1], 0));
                            match tokio::net::TcpListener::bind(fallback).await {
                                Ok(l) => l,
                                Err(e) => {
                                    let _ = tx.send(Err(format!("failed to bind {fallback}: {e}")));
                                    return;
                                }
                            }
                        }
                    }
                }
            };
            let local_addr = match listener.local_addr() {
                Ok(a) => a,
                Err(e) => {
                    let _ = tx.send(Err(format!("failed to read local_addr: {e}")));
                    return;
                }
            };
            let _ = tx.send(Ok(local_addr));
            let router = build_router(server_state);
            let _ = axum::serve(listener, router).await;
        });
    });

    let addr = rx
        .recv()
        .map_err(|_| "embedded server thread terminated before binding".to_string())??;
    Ok((addr, format!("http://{addr}"), state))
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    unsafe {
        std::env::set_var("VECTOCODE_DESKTOP", "1");
    }

    let data_dir = resolve_data_dir();
    if try_focus_existing_instance(&data_dir) {
        tracing::info!("Focused already-running VectoCode Desktop window cleanly.");
        return;
    }

    let context = tauri::generate_context!();
    let (addr, base_url, server_state) = match start_embedded_server(context.assets(), &data_dir) {
        Ok(res) => res,
        Err(err) => {
            report_fatal_startup_error(&data_dir, &format!("failed to start embedded VectoCode server: {err}"));
            std::process::exit(1);
        }
    };
    let instance_token = new_instance_token();
    *server_state
        .desktop_focus_token
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(instance_token.clone());

    let lock_path = instance_lock_path(&data_dir);
    let lock_payload = DesktopInstanceLock {
        pid: std::process::id(),
        port: addr.port(),
        token: instance_token,
    };
    if let Ok(json_text) = serde_json::to_string(&lock_payload) {
        let _ = std::fs::create_dir_all(&data_dir);
        let _ = std::fs::write(&lock_path, json_text);
    }
    let _lock_guard = InstanceLockGuard {
        path: lock_path,
        pid: std::process::id(),
    };
    tracing::info!("VectoCode Desktop connected to local engine at {}", base_url);

    let launch_v = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let startup_url =
        Url::parse(&format!("{base_url}/?v={launch_v}")).expect("valid localhost url");
    let companion_url = Url::parse(&format!("{base_url}/?view=companion&v={launch_v}"))
        .expect("valid companion url");
    let data_dir_for_setup = data_dir.clone();
    let data_dir_for_err = data_dir.clone();
    let data_dir_for_close = data_dir.clone();

    let run_res = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(DesktopServerInfo {
            base_url: base_url.clone(),
            state: server_state.clone(),
            data_dir: data_dir.clone(),
        })
        .invoke_handler(tauri::generate_handler![get_server_url, pick_project_folder])
        .setup(move |app| {
            let window = build_main_window(app, &startup_url, &data_dir_for_setup)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
            present_window(&window);
            let main_label = window.label().to_string();

            let mut focus_rx = server_state.desktop_focus_tx.subscribe();
            let focus_handle = app.handle().clone();
            let focus_label = main_label.clone();
            tauri::async_runtime::spawn(async move {
                while let Ok(()) = focus_rx.recv().await {
                    if let Some(win) = focus_handle.get_webview_window(&focus_label) {
                        present_window(&win);
                    }
                }
            });

            let show_item = MenuItem::with_id(app, "show", "Show VectoCode", true, None::<&str>)?;
            let comp_item =
                MenuItem::with_id(app, "companion", "Open Phone Companion", true, None::<&str>)?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit VectoCode", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show_item, &comp_item, &quit_item])?;

            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("VectoCode — Local Coding Workbench")
                .on_menu_event({
                    let companion_url = companion_url.clone();
                    let label = main_label.clone();
                    move |app_handle, event| match event.id.as_ref() {
                        "show" => {
                            if let Some(win) = app_handle.get_webview_window(&label) {
                                present_window(&win);
                            }
                        }
                        "companion" => {
                            if let Some(win) = app_handle.get_webview_window(&label) {
                                let _ = win.navigate(companion_url.clone());
                                present_window(&win);
                            }
                        }
                        "quit" => {
                            if let Some(info) = app_handle.try_state::<DesktopServerInfo>() {
                                shutdown_desktop_runtime(&info.state, &info.data_dir);
                            }
                            app_handle.exit(0);
                        }
                        _ => {}
                    }
                })
                .on_tray_icon_event({
                    let label = main_label.clone();
                    move |tray, event| {
                        if let TrayIconEvent::Click {
                            button: MouseButton::Left,
                            button_state: MouseButtonState::Up,
                            ..
                        } = event
                            && let Some(win) = tray.app_handle().get_webview_window(&label)
                        {
                            present_window(&win);
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon() {
                tray_builder = tray_builder.icon(icon.clone());
            }
            let _ = tray_builder.build(app)?;

            let win_clone = window.clone();
            let state_for_close = server_state.clone();
            window.on_window_event(move |event| {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let resolved = state_for_close.settings.resolve(None, None);
                    let run_in_bg = resolved.effective["runInBackground"]
                        .as_bool()
                        .unwrap_or(false);
                    if run_in_bg {
                        api.prevent_close();
                        let _ = win_clone.hide();
                    } else {
                        shutdown_desktop_runtime(&state_for_close, &data_dir_for_close);
                        win_clone.app_handle().exit(0);
                    }
                }
            });

            Ok(())
        })
        .run(context);

    if let Err(err) = run_res {
        report_fatal_startup_error(&data_dir_for_err, &format!("error while running VectoCode desktop: {err}"));
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_ui_assets_extract_cleanly_to_data_dir() {
        assert_eq!(
            sanitize_asset_rel_path("/assets/index.js"),
            Some(PathBuf::from("assets").join("index.js"))
        );
        assert_eq!(sanitize_asset_rel_path("../etc/passwd"), None);

        let context: tauri::Context<tauri::Wry> = tauri::generate_context!();
        let tmp = std::env::temp_dir().join(format!(
            "vectocode-desktop-ui-extract-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let extracted = extract_embedded_ui_dist(context.assets(), &tmp)
            .expect("embedded ui assets should extract");
        let index_html =
            std::fs::read_to_string(extracted.join("index.html")).expect("index.html exists");
        assert!(
            index_html.contains("VectoCode"),
            "extracted index.html should contain VectoCode"
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn shutdown_desktop_runtime_clears_own_lock_and_preserves_foreign_pid() {
        let dir = std::env::temp_dir().join(format!(
            "vectocode-desktop-shutdown-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let ui_dir = dir.join("ui-dist");
        std::fs::create_dir_all(&ui_dir).expect("create temp ui dir");

        let lock_path = instance_lock_path(&dir);
        let foreign_pid = std::process::id().wrapping_add(99_999).max(1);
        std::fs::write(
            &lock_path,
            format!(r#"{{"pid":{foreign_pid},"port":4173,"token":"foreign"}}"#),
        )
        .expect("write foreign lock");
        remove_own_instance_lock(&dir, std::process::id());
        assert!(
            lock_path.is_file(),
            "remove_own_instance_lock must keep lock files owned by another pid"
        );

        std::fs::write(
            &lock_path,
            format!(
                r#"{{"pid":{},"port":4174,"token":"own"}}"#,
                std::process::id()
            ),
        )
        .expect("write own lock");

        let state = AppState::new(dir.clone(), ui_dir).expect("AppState::new");
        shutdown_desktop_runtime(&state, &dir);

        assert!(
            !lock_path.exists(),
            "shutdown_desktop_runtime should remove own desktop-instance.json"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
