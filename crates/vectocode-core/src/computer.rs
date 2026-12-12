//! Local OS desktop screen capture, active window enumeration, and mouse/keyboard control
//! with VectoCode Shield confirmation gating.
//!
//! - Windows: windowless PowerShell (`no_window_tokio`) + `System.Drawing` PNG screen capture +
//!   P/Invoke `user32.dll` (`EnumWindows`, `SetCursorPos`, `mouse_event`, `SetProcessDPIAware`) and
//!   `System.Windows.Forms.SendKeys`.
//! - macOS: `screencapture` and `osascript`.
//! - Linux: `grim` / `scrot` and `xdotool` / `wmctrl`.

use crate::adapters::{is_test_adapter_mode, no_window_tokio, resolve_bin_path};
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerStatus {
    pub available: bool,
    pub platform: String,
    pub screen_width: u32,
    pub screen_height: u32,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerScreenshot {
    pub width: u32,
    pub height: u32,
    pub png_base64: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DesktopWindow {
    pub title: String,
    pub process_name: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerActionReq {
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub approved: bool,
    pub shield_mode: Option<String>,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub delta_y: Option<i32>,
    pub text: Option<String>,
    pub key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComputerActionResp {
    pub ok: bool,
    pub needs_confirmation: bool,
    pub reason: Option<String>,
    pub screenshot: Option<ComputerScreenshot>,
    pub windows: Option<Vec<DesktopWindow>>,
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetSystemMetrics(n_index: i32) -> i32;
}

/// Returns whether a computer action modifies OS input state and therefore requires Shield approval.
pub fn is_mutating_action(action: &str) -> bool {
    matches!(
        action.trim().to_ascii_lowercase().as_str(),
        "click" | "double_click" | "move" | "scroll" | "type" | "press"
    )
}

/// Checks OS desktop control availability and primary screen dimensions.
pub fn status() -> ComputerStatus {
    #[cfg(windows)]
    {
        let available = resolve_bin_path("powershell").is_some();
        let (w, h) = unsafe {
            let sw = GetSystemMetrics(0);
            let sh = GetSystemMetrics(1);
            (sw.max(0) as u32, sh.max(0) as u32)
        };
        let note = if available {
            "Windows screen capture, window inspection, and input control ready.".to_string()
        } else {
            "PowerShell was not found on PATH for Windows desktop control.".to_string()
        };
        ComputerStatus {
            available,
            platform: "windows".to_string(),
            screen_width: w,
            screen_height: h,
            note,
        }
    }
    #[cfg(target_os = "macos")]
    {
        let has_sc = resolve_bin_path("screencapture").is_some();
        let has_osa = resolve_bin_path("osascript").is_some();
        let available = has_sc && has_osa;
        let note = if available {
            "macOS screencapture and osascript ready (grant Screen Recording & Accessibility permissions if prompted).".to_string()
        } else {
            "macOS screencapture or osascript was not found.".to_string()
        };
        ComputerStatus {
            available,
            platform: "macos".to_string(),
            screen_width: 0,
            screen_height: 0,
            note,
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let has_cap = resolve_bin_path("grim").is_some()
            || resolve_bin_path("scrot").is_some()
            || resolve_bin_path("import").is_some();
        let has_input = resolve_bin_path("xdotool").is_some();
        let available = has_cap && has_input;
        let note = if available {
            "Linux screen capture and xdotool desktop control ready.".to_string()
        } else if has_cap {
            "Screen capture is ready; install xdotool for mouse and keyboard control.".to_string()
        } else {
            "Install scrot (or grim) and xdotool for Linux desktop control.".to_string()
        };
        ComputerStatus {
            available,
            platform: "linux".to_string(),
            screen_width: 0,
            screen_height: 0,
            note,
        }
    }
}

/// Captures the primary desktop screen as a base64-encoded PNG image.
pub async fn screenshot_png_base64() -> Result<ComputerScreenshot, String> {
    if is_test_adapter_mode() {
        // Valid 1x1 transparent PNG bytes for deterministic integration testing
        const TEST_PNG_1X1: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00,
            0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0A, 0x49, 0x44, 0x41, 0x54, 0x78,
            0x9C, 0x63, 0x00, 0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0D, 0x0A, 0x2D, 0xB4, 0x00,
            0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        return Ok(ComputerScreenshot {
            width: 1,
            height: 1,
            png_base64: B64.encode(TEST_PNG_1X1),
        });
    }

    let tmp_path = std::env::temp_dir().join(format!("vc-screen-{}.png", uuid::Uuid::new_v4()));
    let _cleanup = TempFileGuard(tmp_path.clone());

    #[cfg(windows)]
    {
        let script = r#"
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class VcDpi {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
"@
[VcDpi]::SetProcessDPIAware() | Out-Null
$bounds = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap($bounds.Width, $bounds.Height)
$gfx = [System.Drawing.Graphics]::FromImage($bmp)
$gfx.CopyFromScreen($bounds.Location, [System.Drawing.Point]::Empty, $bounds.Size)
$bmp.Save($env:VC_SCREEN_OUT, [System.Drawing.Imaging.ImageFormat]::Png)
$gfx.Dispose()
$bmp.Dispose()
Write-Output "$($bounds.Width),$($bounds.Height)"
"#;
        let out_str = tmp_path.to_string_lossy().into_owned();
        let stdout = run_ps_script(script, &[("VC_SCREEN_OUT", &out_str)], 12).await?;
        let bytes = tokio::fs::read(&tmp_path)
            .await
            .map_err(|e| format!("Screen capture file could not be read: {e}"))?;
        let (w, h) = parse_png_dimensions(&bytes)
            .or_else(|| parse_wh_pair(&stdout))
            .unwrap_or((0, 0));
        Ok(ComputerScreenshot {
            width: w,
            height: h,
            png_base64: B64.encode(&bytes),
        })
    }

    #[cfg(target_os = "macos")]
    {
        let out_str = tmp_path.to_string_lossy().into_owned();
        run_simple_cmd("screencapture", &["-x", "-t", "png", &out_str], 10).await?;
        let bytes = tokio::fs::read(&tmp_path)
            .await
            .map_err(|e| format!("macOS screen capture could not be read: {e}"))?;
        let (w, h) = parse_png_dimensions(&bytes).unwrap_or((0, 0));
        Ok(ComputerScreenshot {
            width: w,
            height: h,
            png_base64: B64.encode(&bytes),
        })
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let out_str = tmp_path.to_string_lossy().into_owned();
        if resolve_bin_path("grim").is_some() {
            run_simple_cmd("grim", &["-t", "png", &out_str], 10).await?;
        } else if resolve_bin_path("scrot").is_some() {
            run_simple_cmd("scrot", &["-o", &out_str], 10).await?;
        } else if resolve_bin_path("import").is_some() {
            run_simple_cmd("import", &["-window", "root", &out_str], 10).await?;
        } else {
            return Err("No Linux screen capture tool (grim, scrot, or import) found.".into());
        }
        let bytes = tokio::fs::read(&tmp_path)
            .await
            .map_err(|e| format!("Linux screen capture could not be read: {e}"))?;
        let (w, h) = parse_png_dimensions(&bytes).unwrap_or((0, 0));
        Ok(ComputerScreenshot {
            width: w,
            height: h,
            png_base64: B64.encode(&bytes),
        })
    }
}

/// Lists visible desktop windows with their title, process name, and PID.
pub async fn list_windows() -> Result<Vec<DesktopWindow>, String> {
    if is_test_adapter_mode() {
        return Ok(vec![DesktopWindow {
            title: "VectoCode Workbench".to_string(),
            process_name: "vectocode".to_string(),
            pid: std::process::id(),
        }]);
    }

    #[cfg(windows)]
    {
        let script = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type @"
using System;
using System.Text;
using System.Collections.Generic;
using System.Diagnostics;
using System.Runtime.InteropServices;
public class VcWinList {
  public delegate bool EnumProc(IntPtr hWnd, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc lpEnumFunc, IntPtr lParam);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hWnd);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
  [DllImport("user32.dll")] public static extern int GetWindowTextLength(IntPtr hWnd);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
  public static List<object> List() {
    var res = new List<object>();
    EnumWindows((hWnd, lParam) => {
      if (!IsWindowVisible(hWnd)) return true;
      int len = GetWindowTextLength(hWnd);
      if (len <= 0) return true;
      var sb = new StringBuilder(len + 1);
      GetWindowText(hWnd, sb, sb.Capacity);
      string title = sb.ToString().Trim();
      if (string.IsNullOrEmpty(title)) return true;
      uint pid = 0;
      GetWindowThreadProcessId(hWnd, out pid);
      string proc = "";
      try { proc = Process.GetProcessById((int)pid).ProcessName; } catch {}
      res.Add(new { title = title, processName = proc, pid = pid });
      return true;
    }, IntPtr.Zero);
    return res;
  }
}
"@
$list = [VcWinList]::List()
if ($list.Count -eq 0) { Write-Output "[]" } else { $list | ConvertTo-Json -Compress }
"#;
        let stdout = run_ps_script(script, &[], 10).await?;
        parse_windows_json(&stdout)
    }

    #[cfg(target_os = "macos")]
    {
        let osa = r#"tell application "System Events"
set out to ""
repeat with p in (every application process whose visible is true)
  set pname to name of p
  set pidv to unix id of p
  repeat with w in (every window of p)
    set wname to name of w
    if wname is not "" then
      set out to out & wname & tab & pname & tab & (pidv as string) & linefeed
    end if
  end repeat
end repeat
return out
end tell"#;
        let stdout = run_simple_cmd("osascript", &["-e", osa], 8).await?;
        Ok(parse_tab_windows(&stdout))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if resolve_bin_path("wmctrl").is_some() {
            let stdout = run_simple_cmd("wmctrl", &["-lp"], 8).await?;
            let mut wins = Vec::new();
            for line in stdout.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                if parts.len() >= 5 {
                    let pid = parts[2].parse::<u32>().unwrap_or(0);
                    let title = parts[4..].join(" ");
                    if !title.is_empty() {
                        wins.push(DesktopWindow {
                            title,
                            process_name: String::new(),
                            pid,
                        });
                    }
                }
            }
            return Ok(wins);
        }
        if resolve_bin_path("xdotool").is_some() {
            let ids_raw =
                run_simple_cmd("xdotool", &["search", "--onlyvisible", "--name", "."], 8).await?;
            let mut wins = Vec::new();
            for wid in ids_raw
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(50)
            {
                let title = run_simple_cmd("xdotool", &["getwindowname", wid], 3)
                    .await
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                if title.is_empty() {
                    continue;
                }
                let pid = run_simple_cmd("xdotool", &["getwindowpid", wid], 3)
                    .await
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok())
                    .unwrap_or(0);
                wins.push(DesktopWindow {
                    title,
                    process_name: String::new(),
                    pid,
                });
            }
            return Ok(wins);
        }
        Err("Install wmctrl or xdotool to list visible Linux windows.".into())
    }
}

/// Executes a desktop computer-use action while enforcing Shield confirmation gating.
/// Mutating actions (`click`, `double_click`, `move`, `scroll`, `type`, `press`) require
/// `req.approved == true` or `shield == "Full Auto"`.
pub async fn perform_action(
    req: ComputerActionReq,
    default_shield: &str,
) -> Result<ComputerActionResp, String> {
    let act = req.action.trim().to_ascii_lowercase();
    if act.is_empty() {
        return Err("Computer action name is required.".into());
    }

    match act.as_str() {
        "screenshot" => {
            let shot = screenshot_png_base64().await?;
            return Ok(ComputerActionResp {
                ok: true,
                needs_confirmation: false,
                reason: None,
                screenshot: Some(shot),
                windows: None,
            });
        }
        "windows" | "list_windows" => {
            let wins = list_windows().await?;
            return Ok(ComputerActionResp {
                ok: true,
                needs_confirmation: false,
                reason: None,
                screenshot: None,
                windows: Some(wins),
            });
        }
        _ if is_mutating_action(&act) => {}
        _ => return Err(format!("Unknown computer action: {act}")),
    }

    let shield = req
        .shield_mode
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_shield)
        .trim();

    if !req.approved && !shield.eq_ignore_ascii_case("Full Auto") {
        return Ok(ComputerActionResp {
            ok: false,
            needs_confirmation: true,
            reason: Some(format!(
                "Allow desktop '{act}' action? Shield mode '{shield}' asks before controlling mouse or keyboard."
            )),
            screenshot: None,
            windows: None,
        });
    }

    // Validate required parameters before running OS input commands.
    match act.as_str() {
        "click" | "double_click" | "move" => {
            if req.x.is_none() || req.y.is_none() {
                return Err(format!(
                    "Computer action '{act}' requires x and y coordinates."
                ));
            }
        }
        "type" => {
            if req.text.as_deref().is_none_or(|s| s.is_empty()) {
                return Err("Computer action 'type' requires non-empty text.".into());
            }
        }
        "press" => {
            if req
                .key
                .as_deref()
                .map(str::trim)
                .is_none_or(|s| s.is_empty())
            {
                return Err("Computer action 'press' requires a key name.".into());
            }
        }
        "scroll" => {}
        _ => unreachable!(),
    }

    if is_test_adapter_mode() {
        return Ok(ComputerActionResp {
            ok: true,
            needs_confirmation: false,
            reason: None,
            screenshot: None,
            windows: None,
        });
    }

    execute_os_input(&act, &req).await?;

    Ok(ComputerActionResp {
        ok: true,
        needs_confirmation: false,
        reason: None,
        screenshot: None,
        windows: None,
    })
}

#[cfg(windows)]
async fn execute_os_input(act: &str, req: &ComputerActionReq) -> Result<(), String> {
    let mouse_preamble = r#"
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class VcInput {
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int X, int Y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint dwFlags, int dx, int dy, int dwData, UIntPtr dwExtraInfo);
}
"@
[VcInput]::SetProcessDPIAware() | Out-Null
"#;

    match act {
        "move" => {
            let x = req.x.unwrap_or(0);
            let y = req.y.unwrap_or(0);
            let script = format!("{mouse_preamble}\n[VcInput]::SetCursorPos({x}, {y}) | Out-Null");
            run_ps_script(&script, &[], 8).await?;
        }
        "click" => {
            let x = req.x.unwrap_or(0);
            let y = req.y.unwrap_or(0);
            let script = format!(
                "{mouse_preamble}\n[VcInput]::SetCursorPos({x}, {y}) | Out-Null\n[VcInput]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)\n[VcInput]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)"
            );
            run_ps_script(&script, &[], 8).await?;
        }
        "double_click" => {
            let x = req.x.unwrap_or(0);
            let y = req.y.unwrap_or(0);
            let script = format!(
                "{mouse_preamble}\n[VcInput]::SetCursorPos({x}, {y}) | Out-Null\n[VcInput]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)\n[VcInput]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)\nStart-Sleep -Milliseconds 40\n[VcInput]::mouse_event(0x0002, 0, 0, 0, [UIntPtr]::Zero)\n[VcInput]::mouse_event(0x0004, 0, 0, 0, [UIntPtr]::Zero)"
            );
            run_ps_script(&script, &[], 8).await?;
        }
        "scroll" => {
            let dy = req.delta_y.unwrap_or(240).clamp(-4800, 4800);
            // Web/screen delta_y > 0 means scroll down; Win32 MOUSEEVENTF_WHEEL negative scrolls down.
            let wheel_delta = -dy;
            let move_line = match (req.x, req.y) {
                (Some(x), Some(y)) => format!("[VcInput]::SetCursorPos({x}, {y}) | Out-Null\n"),
                _ => String::new(),
            };
            let script = format!(
                "{mouse_preamble}\n{move_line}[VcInput]::mouse_event(0x0800, 0, 0, {wheel_delta}, [UIntPtr]::Zero)"
            );
            run_ps_script(&script, &[], 8).await?;
        }
        "type" => {
            let text = req.text.as_deref().unwrap_or("");
            let escaped = escape_sendkeys_text(text);
            let script = "Add-Type -AssemblyName System.Windows.Forms\n[System.Windows.Forms.SendKeys]::SendWait($env:VC_SENDKEYS_ARG)";
            run_ps_script(script, &[("VC_SENDKEYS_ARG", &escaped)], 10).await?;
        }
        "press" => {
            let key = req.key.as_deref().unwrap_or("");
            let seq = map_key_to_sendkeys(key)?;
            let script = "Add-Type -AssemblyName System.Windows.Forms\n[System.Windows.Forms.SendKeys]::SendWait($env:VC_SENDKEYS_ARG)";
            run_ps_script(script, &[("VC_SENDKEYS_ARG", &seq)], 8).await?;
        }
        _ => return Err(format!("Unknown computer action: {act}")),
    }
    Ok(())
}

#[cfg(target_os = "macos")]
async fn execute_os_input(act: &str, req: &ComputerActionReq) -> Result<(), String> {
    match act {
        "move" => {
            let x = req.x.unwrap_or(0);
            let y = req.y.unwrap_or(0);
            let jxa = format!(
                "ObjC.import('CoreGraphics'); $.CGWarpMouseCursorPosition({{x: {x}, y: {y}}});"
            );
            run_simple_cmd("osascript", &["-l", "JavaScript", "-e", &jxa], 8).await?;
        }
        "click" | "double_click" => {
            let x = req.x.unwrap_or(0);
            let y = req.y.unwrap_or(0);
            let clicks = if act == "double_click" { 2 } else { 1 };
            let jxa = format!(
                "ObjC.import('CoreGraphics');\n\
                 var pt = {{x: {x}, y: {y}}};\n\
                 for (var i = 1; i <= {clicks}; i++) {{\n\
                   var down = $.CGEventCreateMouseEvent(null, $.kCGEventLeftMouseDown, pt, $.kCGMouseButtonLeft);\n\
                   $.CGEventSetIntegerValueField(down, $.kCGMouseEventClickState, i);\n\
                   var up = $.CGEventCreateMouseEvent(null, $.kCGEventLeftMouseUp, pt, $.kCGMouseButtonLeft);\n\
                   $.CGEventSetIntegerValueField(up, $.kCGMouseEventClickState, i);\n\
                   $.CGEventPost($.kCGHIDEventTap, down);\n\
                   $.CGEventPost($.kCGHIDEventTap, up);\n\
                 }}"
            );
            run_simple_cmd("osascript", &["-l", "JavaScript", "-e", &jxa], 8).await?;
        }
        "scroll" => {
            let dy = -(req.delta_y.unwrap_or(240).clamp(-4800, 4800) / 40);
            let jxa = format!(
                "ObjC.import('CoreGraphics');\n\
                 var ev = $.CGEventCreateScrollWheelEvent(null, $.kCGScrollEventUnitLine, 1, {dy});\n\
                 $.CGEventPost($.kCGHIDEventTap, ev);"
            );
            run_simple_cmd("osascript", &["-l", "JavaScript", "-e", &jxa], 8).await?;
        }
        "type" => {
            let text = req.text.as_deref().unwrap_or("");
            let script = "on run argv\ntell application \"System Events\" to keystroke (item 1 of argv)\nend run";
            run_simple_cmd("osascript", &["-e", script, text], 8).await?;
        }
        "press" => {
            let key = req.key.as_deref().unwrap_or("");
            if let Some(code) = macos_key_code(key) {
                let script = format!("tell application \"System Events\" to key code {code}");
                run_simple_cmd("osascript", &["-e", &script], 8).await?;
            } else if key.chars().count() == 1 {
                let script = "on run argv\ntell application \"System Events\" to keystroke (item 1 of argv)\nend run";
                run_simple_cmd("osascript", &["-e", script, key], 8).await?;
            } else {
                return Err(format!("Unsupported macOS key '{key}'."));
            }
        }
        _ => return Err(format!("Unknown computer action: {act}")),
    }
    Ok(())
}

#[cfg(all(unix, not(target_os = "macos")))]
async fn execute_os_input(act: &str, req: &ComputerActionReq) -> Result<(), String> {
    if resolve_bin_path("xdotool").is_none() {
        return Err("xdotool is required for Linux mouse and keyboard input.".into());
    }
    match act {
        "move" => {
            let x = req.x.unwrap_or(0).to_string();
            let y = req.y.unwrap_or(0).to_string();
            run_simple_cmd("xdotool", &["mousemove", &x, &y], 8).await?;
        }
        "click" => {
            let x = req.x.unwrap_or(0).to_string();
            let y = req.y.unwrap_or(0).to_string();
            run_simple_cmd("xdotool", &["mousemove", &x, &y, "click", "1"], 8).await?;
        }
        "double_click" => {
            let x = req.x.unwrap_or(0).to_string();
            let y = req.y.unwrap_or(0).to_string();
            run_simple_cmd(
                "xdotool",
                &[
                    "mousemove",
                    &x,
                    &y,
                    "click",
                    "--repeat",
                    "2",
                    "--delay",
                    "40",
                    "1",
                ],
                8,
            )
            .await?;
        }
        "scroll" => {
            let dy = req.delta_y.unwrap_or(240);
            let btn = if dy >= 0 { "5" } else { "4" };
            let clicks = ((dy.abs() / 80).clamp(1, 10)).to_string();
            if let (Some(x), Some(y)) = (req.x, req.y) {
                let xs = x.to_string();
                let ys = y.to_string();
                run_simple_cmd("xdotool", &["mousemove", &xs, &ys], 5).await?;
            }
            run_simple_cmd("xdotool", &["click", "--repeat", &clicks, btn], 8).await?;
        }
        "type" => {
            let text = req.text.as_deref().unwrap_or("");
            run_simple_cmd("xdotool", &["type", "--clearmodifiers", "--", text], 10).await?;
        }
        "press" => {
            let key = req.key.as_deref().unwrap_or("");
            let xkey = map_key_to_xdotool(key);
            run_simple_cmd("xdotool", &["key", "--clearmodifiers", &xkey], 8).await?;
        }
        _ => return Err(format!("Unknown computer action: {act}")),
    }
    Ok(())
}

#[cfg(windows)]
fn encode_ps_utf16le(script: &str) -> String {
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    B64.encode(bytes)
}

#[cfg(windows)]
async fn run_ps_script(
    script: &str,
    envs: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<String, String> {
    let ps = resolve_bin_path("powershell")
        .ok_or_else(|| "PowerShell was not found on PATH.".to_string())?;
    let encoded = encode_ps_utf16le(script);
    let mut cmd = Command::new(ps);
    no_window_tokio(&mut cmd);
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-EncodedCommand",
        &encoded,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| "Windows desktop command timed out.".to_string())?
        .map_err(|e| format!("Failed to run PowerShell desktop command: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            "Windows desktop command failed.".into()
        } else {
            err.chars().take(280).collect()
        })
    }
}

#[cfg(not(windows))]
async fn run_simple_cmd(bin: &str, args: &[&str], timeout_secs: u64) -> Result<String, String> {
    let resolved =
        resolve_bin_path(bin).ok_or_else(|| format!("Tool '{bin}' not found on PATH."))?;
    let mut cmd = Command::new(resolved);
    no_window_tokio(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
        .await
        .map_err(|_| format!("Command '{bin}' timed out."))?
        .map_err(|e| format!("Failed to run '{bin}': {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("Command '{bin}' failed.")
        } else {
            err.chars().take(280).collect()
        })
    }
}

struct TempFileGuard(std::path::PathBuf);
impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Parses width and height from a PNG IHDR chunk.
pub fn parse_png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || &bytes[0..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

#[cfg(windows)]
fn parse_wh_pair(raw: &str) -> Option<(u32, u32)> {
    let line = raw.lines().rev().find(|l| !l.trim().is_empty())?.trim();
    let (w, h) = line.split_once(',')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Parses PowerShell `ConvertTo-Json` window list output (handling empty, single object, or array).
pub fn parse_windows_json(raw: &str) -> Result<Vec<DesktopWindow>, String> {
    let trimmed = raw.trim().trim_start_matches('\u{feff}');
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    let v: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("Could not parse desktop window list: {e}"))?;
    match v {
        Value::Array(items) => Ok(items
            .into_iter()
            .filter_map(|item| serde_json::from_value::<DesktopWindow>(item).ok())
            .collect()),
        Value::Object(_) => Ok(serde_json::from_value::<DesktopWindow>(v)
            .map(|w| vec![w])
            .unwrap_or_default()),
        _ => Ok(Vec::new()),
    }
}

#[cfg(any(target_os = "macos", test))]
fn parse_tab_windows(raw: &str) -> Vec<DesktopWindow> {
    raw.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            let title = parts.next()?.trim().to_string();
            let process_name = parts.next().unwrap_or("").trim().to_string();
            let pid = parts
                .next()
                .unwrap_or("0")
                .trim()
                .parse::<u32>()
                .unwrap_or(0);
            if title.is_empty() {
                None
            } else {
                Some(DesktopWindow {
                    title,
                    process_name,
                    pid,
                })
            }
        })
        .collect()
}

/// Escapes literal text so `System.Windows.Forms.SendKeys` types special characters verbatim.
pub fn escape_sendkeys_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '+' | '^' | '%' | '~' | '(' | ')' | '[' | ']' | '{' | '}' => {
                out.push('{');
                out.push(ch);
                out.push('}');
            }
            '\n' => out.push_str("{ENTER}"),
            '\r' => {}
            '\t' => out.push_str("{TAB}"),
            c => out.push(c),
        }
    }
    out
}

/// Maps a logical key or shortcut (e.g. `Enter`, `Tab`, `Ctrl+C`, `Alt+F4`) to a `SendKeys` token.
pub fn map_key_to_sendkeys(raw_key: &str) -> Result<String, String> {
    let trimmed = raw_key.trim();
    if trimmed.is_empty() {
        return Err("Key name cannot be empty.".into());
    }
    let parts: Vec<&str> = trimmed
        .split('+')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return Err("Key name cannot be empty.".into());
    }
    let mut prefix = String::new();
    for mod_part in &parts[..parts.len() - 1] {
        match mod_part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => prefix.push('^'),
            "alt" | "option" => prefix.push('%'),
            "shift" => prefix.push('+'),
            other => return Err(format!("Unsupported key modifier '{other}'.")),
        }
    }
    let base = parts[parts.len() - 1];
    let token = match base.to_ascii_lowercase().as_str() {
        "enter" | "return" => "{ENTER}".to_string(),
        "tab" => "{TAB}".to_string(),
        "escape" | "esc" => "{ESC}".to_string(),
        "backspace" => "{BACKSPACE}".to_string(),
        "delete" | "del" => "{DELETE}".to_string(),
        "insert" | "ins" => "{INSERT}".to_string(),
        "home" => "{HOME}".to_string(),
        "end" => "{END}".to_string(),
        "pageup" | "pgup" => "{PGUP}".to_string(),
        "pagedown" | "pgdn" => "{PGDN}".to_string(),
        "arrowup" | "up" => "{UP}".to_string(),
        "arrowdown" | "down" => "{DOWN}".to_string(),
        "arrowleft" | "left" => "{LEFT}".to_string(),
        "arrowright" | "right" => "{RIGHT}".to_string(),
        "space" => " ".to_string(),
        "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12" => {
            format!("{{{}}}", base.to_ascii_uppercase())
        }
        _ if base.chars().count() == 1 => escape_sendkeys_text(base),
        other => return Err(format!("Unsupported key '{other}'.")),
    };
    Ok(format!("{prefix}{token}"))
}

#[cfg(target_os = "macos")]
fn macos_key_code(key: &str) -> Option<u16> {
    match key.trim().to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(36),
        "tab" => Some(48),
        "space" => Some(49),
        "delete" | "backspace" => Some(51),
        "escape" | "esc" => Some(53),
        "arrowleft" | "left" => Some(123),
        "arrowright" | "right" => Some(124),
        "arrowdown" | "down" => Some(125),
        "arrowup" | "up" => Some(126),
        _ => None,
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn map_key_to_xdotool(key: &str) -> String {
    let mut mapped = Vec::new();
    for part in key.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        let tok = match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => "ctrl",
            "alt" => "alt",
            "shift" => "shift",
            "enter" | "return" => "Return",
            "escape" | "esc" => "Escape",
            "tab" => "Tab",
            "backspace" => "BackSpace",
            "delete" | "del" => "Delete",
            "space" => "space",
            "arrowup" | "up" => "Up",
            "arrowdown" | "down" => "Down",
            "arrowleft" | "left" => "Left",
            "arrowright" | "right" => "Right",
            "home" => "Home",
            "end" => "End",
            "pageup" | "pgup" => "Page_Up",
            "pagedown" | "pgdn" => "Page_Down",
            _ => part,
        };
        mapped.push(tok.to_string());
    }
    mapped.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_reports_current_platform() {
        let st = status();
        assert!(!st.platform.is_empty());
        assert!(!st.note.is_empty());
    }

    #[tokio::test]
    async fn shield_gating_blocks_unapproved_mutating_actions() {
        for act in ["click", "double_click", "move", "scroll", "type", "press"] {
            let resp = perform_action(
                ComputerActionReq {
                    action: act.into(),
                    approved: false,
                    x: Some(100),
                    y: Some(200),
                    text: Some("hi".into()),
                    key: Some("Enter".into()),
                    ..Default::default()
                },
                "Balanced",
            )
            .await
            .unwrap();
            assert!(!resp.ok, "{act} should require confirmation under Balanced");
            assert!(resp.needs_confirmation, "{act} must set needs_confirmation");
            assert!(resp.reason.is_some());
        }

        // Full Auto overrides confirmation gate and reaches parameter validation
        let missing_coords = perform_action(
            ComputerActionReq {
                action: "click".into(),
                approved: false,
                shield_mode: Some("Full Auto".into()),
                ..Default::default()
            },
            "Balanced",
        )
        .await;
        assert!(missing_coords.is_err());

        // Unknown action rejects cleanly
        let unknown = perform_action(
            ComputerActionReq {
                action: "format_disk".into(),
                ..Default::default()
            },
            "Full Auto",
        )
        .await;
        assert!(unknown.is_err());
    }

    #[test]
    fn sendkeys_escaping_and_parsers_work() {
        assert_eq!(
            escape_sendkeys_text("a+b^(1)%~{}\n"),
            "a{+}b{^}{(}1{)}{%}{~}{{}{}}{ENTER}"
        );
        assert_eq!(map_key_to_sendkeys("Enter").unwrap(), "{ENTER}");
        assert_eq!(map_key_to_sendkeys("Ctrl+c").unwrap(), "^c");
        assert_eq!(map_key_to_sendkeys("Alt+F4").unwrap(), "%{F4}");
        assert!(map_key_to_sendkeys("UnknownKeyName").is_err());

        let single =
            parse_windows_json(r#"{"title":"Notes","processName":"notepad","pid":42}"#).unwrap();
        assert_eq!(single.len(), 1);
        assert_eq!(single[0].title, "Notes");
        assert_eq!(single[0].pid, 42);

        let arr = parse_windows_json(r#"[{"title":"A","processName":"p1","pid":1},{"title":"B","processName":"p2","pid":2}]"#).unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(parse_windows_json("").unwrap().len(), 0);

        let tabs = parse_tab_windows("Editor\tCode\t1234\n");
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].process_name, "Code");

        let png_hdr = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00, 0x03, 0x20,
        ];
        assert_eq!(parse_png_dimensions(&png_hdr), Some((1280, 800)));
    }
}
