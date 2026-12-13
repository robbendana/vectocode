use super::{DesktopServerInfo, request_exit};
use tauri::{Manager, WebviewWindow};
use url::Url;

fn is_workbench(label: &str, url: &Url, base: &str) -> bool {
    (label == "main" || label == format!("main-{}", std::process::id()))
        && url.origin().ascii_serialization() == base
        && url.path() == "/"
        && !url
            .query_pairs()
            .any(|(key, value)| key == "view" && value == "companion")
}

#[tauri::command]
pub(super) async fn request_desktop_quit(window: WebviewWindow) -> Result<(), String> {
    let info = window.state::<DesktopServerInfo>();
    let url = window.url().map_err(|err| err.to_string())?;
    if !is_workbench(window.label(), &url, &info.base_url) {
        return Err("Quit is available from the workbench only.".into());
    }
    request_exit(window.app_handle(), window.label());
    Ok(())
}

// Keep native editing, Services and window management on macOS. Only commands
// from the bundled menu definition can cross into the workbench.
#[cfg(any(target_os = "macos", test))]
pub(super) fn install(window: &WebviewWindow) -> tauri::Result<()> {
    use tauri::menu::{
        HELP_SUBMENU_ID, Menu, MenuItem, PredefinedMenuItem as System, Submenu, WINDOW_SUBMENU_ID,
    };
    let app = window.app_handle();
    let groups: serde_json::Value =
        serde_json::from_str(include_str!("../../../ui/src/desktop-menu.json"))
            .expect("desktop menu");
    let command = |id: &str, text: &str, key: Option<&str>| {
        MenuItem::with_id(app, format!("vc-{id}"), text, true, key)
    };
    let menu = Menu::new(app)?;
    menu.append(&Submenu::with_items(
        app,
        "VectoCode",
        true,
        &[
            &command("about", "About VectoCode", None)?,
            &System::separator(app)?,
            &command("settings", "Settings…", Some("Cmd+,"))?,
            &System::separator(app)?,
            &System::services(app, None)?,
            &System::separator(app)?,
            &System::hide(app, None)?,
            &System::hide_others(app, None)?,
            &System::show_all(app, None)?,
            &System::separator(app)?,
            &command("quit", "Quit VectoCode", Some("Cmd+Q"))?,
        ],
    )?)?;
    let mut allowed = vec!["about".to_owned(), "settings".to_owned()];
    for group in ["file", "edit", "view", "window", "help"] {
        let sub = match group {
            "edit" => Submenu::with_items(
                app,
                "Edit",
                true,
                &[
                    &System::undo(app, None)?,
                    &System::redo(app, None)?,
                    &System::separator(app)?,
                    &System::cut(app, None)?,
                    &System::copy(app, None)?,
                    &System::paste(app, None)?,
                    &System::select_all(app, None)?,
                ],
            )?,
            "window" => Submenu::with_id_and_items(
                app,
                WINDOW_SUBMENU_ID,
                "Window",
                true,
                &[
                    &System::minimize(app, None)?,
                    &System::maximize(app, None)?,
                    &System::separator(app)?,
                    &System::close_window(app, None)?,
                ],
            )?,
            _ => {
                let sub = Submenu::with_id(
                    app,
                    if group == "help" {
                        HELP_SUBMENU_ID
                    } else {
                        group
                    },
                    groups[group]["label"].as_str().unwrap(),
                    true,
                )?;
                let mut separator = false;
                for row in groups[group]["items"].as_array().unwrap() {
                    if row.is_null() {
                        separator = true;
                        continue;
                    }
                    let id = row[0].as_str().unwrap();
                    if matches!(id, "settings" | "about" | "quit") {
                        continue;
                    }
                    if separator {
                        sub.append(&System::separator(app)?)?;
                        separator = false;
                    }
                    let key = row[4].as_str().map(|v| v.replace("Ctrl+", "Cmd+"));
                    sub.append(&command(id, row[1].as_str().unwrap(), key.as_deref())?)?;
                    allowed.push(id.to_owned());
                }
                if group == "view" {
                    sub.append(&System::separator(app)?)?;
                    sub.append(&System::fullscreen(app, None)?)?;
                }
                sub
            }
        };
        menu.append(&sub)?;
    }
    app.set_menu(menu)?;
    let label = window.label().to_owned();
    app.on_menu_event(move |app, event| {
        let Some(id) = event.id.as_ref().strip_prefix("vc-") else {
            return;
        };
        let Some(win) = app.get_webview_window(&label) else {
            return;
        };
        if id == "quit" {
            request_exit(app, &label);
            return;
        }
        if !allowed.iter().any(|item| item == id) || !win.is_focused().unwrap_or(false) {
            return;
        }
        let info = app.state::<DesktopServerInfo>();
        if win
            .url()
            .is_ok_and(|url| is_workbench(&label, &url, &info.base_url))
        {
            let detail = serde_json::to_string(id).unwrap();
            let _ = win.eval(format!(
                "window.dispatchEvent(new CustomEvent('vc-desktop-command',{{detail:{detail}}}))"
            ));
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_workbench_can_request_quit() {
        let _native_menu = install;
        let base = "http://127.0.0.1:32123";
        let allowed = |label: &str, url: &str| is_workbench(label, &Url::parse(url).unwrap(), base);
        assert!(allowed("main", base));
        assert!(allowed(
            &format!("main-{}", std::process::id()),
            &format!("{base}/?v=10")
        ));
        assert!(!allowed("main-other", base));
        assert!(!allowed("main", "http://127.0.0.1:32124"));
        assert!(!allowed("main", &format!("{base}/?view=companion")));
        assert!(!allowed("main", &format!("{base}/api/artifacts/preview")));
    }
}

// Only a local user chooses the destination. Never accept a destination from
// the renderer, overwrite an existing file, or launch an exported build.
fn save_copy(mut source: std::fs::File, destination: &std::path::Path) -> Result<(), String> {
    use std::io::Read;
    let before = source.metadata().map_err(|e| e.to_string())?;
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut out = opts.open(destination).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            "That name already exists. Choose another name.".to_owned()
        } else {
            e.to_string()
        }
    })?;
    let copied = std::io::copy(&mut source.by_ref().take(before.len()), &mut out);
    if matches!(copied,Ok(n) if n==before.len())
        && out.sync_all().is_ok()
        && source.metadata().is_ok_and(|now| {
            now.len() == before.len() && now.modified().ok() == before.modified().ok()
        })
    {
        return Ok(());
    }
    drop(out);
    let _ = std::fs::remove_file(destination);
    Err("The file changed or the copy failed. Check available space and try again.".into())
}

#[tauri::command]
pub(super) async fn save_project_copy(
    window: WebviewWindow,
    project_id: String,
    worktree: String,
    path: String,
) -> Result<bool, String> {
    use tauri_plugin_dialog::DialogExt;
    let info = window.state::<DesktopServerInfo>();
    let url = window.url().map_err(|e| e.to_string())?;
    if !is_workbench(window.label(), &url, &info.base_url) {
        return Err("Save a copy from the workbench.".into());
    }
    let root = info
        .state
        .project_root(Some(&project_id))
        .ok_or("Project unavailable.")?;
    let app = window.app_handle().clone();
    tokio::task::spawn_blocking(move || {
        let wt = vectocode_core::git::resolve_worktree_path(&root, Some(&worktree))
            .map_err(|_| "Working copy unavailable.")?;
        let (name, source) = vectocode_core::review::media::open_media(&wt, &path)
            .map_err(|_| "File unavailable or protected.")?;
        let filename = name.rsplit('/').next().ok_or("Choose a file.")?;
        let Some(chosen) = app
            .dialog()
            .file()
            .set_title("Save a new copy")
            .set_file_name(filename)
            .blocking_save_file()
        else {
            return Ok(false);
        };
        let dest = chosen.into_path().map_err(|_| "Choose a local folder.")?;
        save_copy(source, &dest)?;
        Ok(true)
    })
    .await
    .map_err(|_| "Could not open the save dialog.")?
}

#[test]
fn saving_never_overwrites_or_launches() {
    let root = std::env::temp_dir().join(format!(
        "vecto-copy-{}-{:?}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&root).unwrap();
    let source = root.join("build.apk");
    let dest = root.join("copy.apk");
    let data = vec![42u8; 1_048_577];
    std::fs::write(&source, &data).unwrap();
    save_copy(std::fs::File::open(&source).unwrap(), &dest).unwrap();
    std::fs::write(&source, "new").unwrap();
    assert!(save_copy(std::fs::File::open(&source).unwrap(), &dest).is_err());
    assert_eq!(std::fs::read(dest).unwrap(), data);
    std::fs::remove_dir_all(root).unwrap();
}
