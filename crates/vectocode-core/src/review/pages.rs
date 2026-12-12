//! Static, local page previews. Only a fixed extension and the supplied bytes
//! cross the process boundary. No source path, home or project is mounted.
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct Page {
    pub png: Vec<u8>,
    pub text: String,
}

pub struct PageRange {
    /// Full page count of this revision, independent of the selected range.
    pub total: usize,
    /// One-based physical page number, not a printed section label.
    pub first: usize,
    pub pages: Vec<Page>,
}

const RANGE: &str = "Choose an existing page and request 1–12 pages at a time.";
const MIB: usize = 1024 * 1024;
const SCRIPT: &str = include_str!("render_pages.py");
const LIMIT: &str = "Use a file up to 24 MiB and a preview under 30 MiB. Request fewer pages or export smaller images.";
const INVALID: &str =
    "This file could not be rendered. Export an unencrypted PDF or import page images.";
const TIMEOUT: &str = "The local preview took too long. Try fewer pages or import page images.";
const UNAVAILABLE: &str = "Isolated preview requires an installed Linux environment with Bubblewrap, Python 3 and Poppler. On Windows, use an existing WSL 2 distribution. You can also import page images.";
// A comparison can request both versions at once. Let one more render wait
// for the active one, without accumulating an unbounded queue of source bytes.
static RENDER: Mutex<()> = Mutex::new(());
static WAITING: Mutex<()> = Mutex::new(());

fn reserve_renderer() -> Result<std::sync::MutexGuard<'static, ()>, String> {
    if let Ok(active) = RENDER.try_lock() {
        return Ok(active);
    }
    let _waiting = WAITING
        .try_lock()
        .map_err(|_| "Another preview is waiting. Retry when it is ready.")?;
    RENDER.lock().map_err(|_| {
        "The local renderer stopped unexpectedly. Restart VectoCode to retry.".to_owned()
    })
}

#[cfg(target_os = "linux")]
fn launcher() -> Result<Command, String> {
    // Use the system sandbox, never a command found in a project's working tree.
    Ok(Command::new("/usr/bin/bwrap"))
}

#[cfg(target_os = "windows")]
fn launcher() -> Result<Command, String> {
    // Only an installed WSL package. Do not invoke the System32 installer stub.
    let base = std::env::var_os("ProgramFiles").ok_or(UNAVAILABLE)?;
    let exe = std::path::PathBuf::from(base).join("WSL").join("wsl.exe");
    if !exe.is_file() {
        return Err(UNAVAILABLE.into());
    }
    let mut cmd = Command::new(exe);
    cmd.args(["--cd", "/", "--exec", "/usr/bin/bwrap"]);
    Ok(cmd)
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn launcher() -> Result<Command, String> {
    Err("Isolated document conversion is unavailable here. Export each page as a PNG and import the images.".into())
}

#[cfg(target_os = "linux")]
fn optional_office_install(command: &mut Command) {
    // Some /opt distributions ship a launcher two levels above a private
    // runtime. Mount only the application directory, not its wrapper or PATH.
    let Some(path) = crate::adapters::resolve_bin_path("soffice")
        .and_then(|p| p.canonicalize().ok())
        .filter(|p| p.starts_with("/opt"))
    else {
        return;
    };
    for dir in path.ancestors().skip(1).take(4) {
        for root in [
            dir.to_owned(),
            dir.join("native/libreoffice-headless/libreoffice"),
        ] {
            if root.join("program/soffice.bin").is_file() && root.join("share").is_dir() {
                command.arg("--ro-bind").arg(root).arg("/opt/libreoffice");
                return;
            }
        }
    }
}

fn sandbox(ext: &str) -> Result<Command, String> {
    let mut cmd = launcher()?;
    cmd.env_clear();
    #[cfg(windows)]
    for key in ["SystemRoot", "WINDIR", "USERPROFILE", "LOCALAPPDATA"] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--clearenv",
    ]);
    for dir in [
        "/bin",
        "/lib",
        "/lib64",
        "/usr/bin",
        "/usr/lib",
        "/usr/lib64",
        "/usr/share",
        "/etc/ld.so.cache",
        "/etc/fonts",
        "/etc/libreoffice",
        "/var/cache/fontconfig",
    ] {
        cmd.args(["--ro-bind-try", dir, dir]);
    }
    #[cfg(target_os = "linux")]
    if ext != "pdf" {
        optional_office_install(&mut cmd);
    }
    cmd.args([
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--size",
        "201326592",
        "--tmpfs",
        "/tmp",
        "--chdir",
        "/tmp",
    ]);
    for (name, value) in [
        ("HOME", "/tmp"),
        ("TMPDIR", "/tmp"),
        ("LANG", "C.UTF-8"),
        ("PATH", "/opt/libreoffice/program:/usr/bin:/bin"),
        ("SAL_USE_VCLPLUGIN", "svp"),
        ("SAL_DISABLE_OPENCL", "1"),
    ] {
        cmd.args(["--setenv", name, value]);
    }
    cmd.args([
        "--",
        "/usr/bin/python3",
        "-I",
        "-B",
        "-S",
        "-c",
        SCRIPT,
        ext,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    crate::adapters::no_window_std(&mut cmd);
    Ok(cmd)
}

fn take<'a>(buf: &mut &'a [u8], len: usize) -> Result<&'a [u8], String> {
    let (field, rest) = buf.split_at_checked(len).ok_or(INVALID)?;
    *buf = rest;
    Ok(field)
}

fn number(buf: &mut &[u8]) -> Result<usize, String> {
    Ok(u32::from_be_bytes(take(buf, 4)?.try_into().map_err(|_| INVALID)?) as usize)
}

fn decode(mut buf: &[u8], requested: usize, limit: usize) -> Result<PageRange, String> {
    let total = number(&mut buf)?;
    let first = number(&mut buf)?;
    if first == 0 || first != requested || first > total {
        return Err(RANGE.into());
    }
    let count = number(&mut buf)?;
    if !(1..=12).contains(&count) || count != limit.min(total - first + 1) {
        return Err(LIMIT.into());
    }
    let mut size = 0;
    let mut pages = Vec::with_capacity(count);
    for _ in 0..count {
        let image = number(&mut buf)?;
        let text = number(&mut buf)?;
        if image > 30 * MIB - size || text > 32768 {
            return Err(LIMIT.into());
        }
        size += image;
        let png = take(&mut buf, image)?;
        if !png.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR") {
            return Err(INVALID.into());
        }
        let mut dims = &png[16..];
        for _ in 0..2 {
            if !(1..=1600).contains(&number(&mut dims)?) {
                return Err(INVALID.into());
            }
        }
        let text = std::str::from_utf8(take(&mut buf, text)?).map_err(|_| INVALID)?;
        pages.push(Page {
            png: png.to_vec(),
            text: text.to_owned(),
        });
    }
    if !buf.is_empty() {
        return Err(INVALID.into());
    }
    Ok(PageRange {
        total,
        first,
        pages,
    })
}

/// Render only the requested physical pages. The last window can be short.
/// Never iterate through preceding pages or allocate from an untrusted total.
pub fn convert_range(
    file_name: &str,
    bytes: &[u8],
    first: usize,
    limit: usize,
) -> Result<PageRange, String> {
    if first == 0 || first > i32::MAX as usize || !(1..=12).contains(&limit) {
        return Err(RANGE.into());
    }
    if bytes.is_empty() || bytes.len() > 24 * MIB {
        return Err(LIMIT.into());
    }
    if file_name.contains(['/', '\\', '\0']) || file_name.len() > 240 {
        return Err(INVALID.into());
    }
    let ext = file_name
        .rsplit_once('.')
        .ok_or(INVALID)?
        .1
        .to_ascii_lowercase();
    match ext.as_str() {
        "pdf" if bytes.starts_with(b"%PDF-") => (),
        "docx" | "pptx" | "odt" | "odp" if bytes.starts_with(b"PK\x03\x04") => (),
        _ => {
            return Err(
                "Choose a PDF, DOCX, PPTX, ODT or ODP file that matches its extension.".into(),
            );
        }
    }
    let _guard = reserve_renderer()?;
    let mut child = sandbox(&ext)?
        .arg(first.to_string())
        .arg(limit.to_string())
        .spawn()
        .map_err(|_| UNAVAILABLE)?;
    let mut input = child.stdin.take().ok_or(UNAVAILABLE)?;
    let mut output = child
        .stdout
        .take()
        .ok_or(UNAVAILABLE)?
        .take((32 * MIB + 1) as u64);
    let deadline = Instant::now() + Duration::from_secs(80);
    std::thread::scope(|scope| {
        let write = scope.spawn(move || input.write_all(bytes));
        let read = scope.spawn(move || {
            let mut reply = Vec::new();
            output.read_to_end(&mut reply).map(|_| reply)
        });
        let code = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(30))
                }
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(TIMEOUT.into());
                }
            }
        };
        let failure = match code {
            Some(0) => None,
            Some(71) => Some(
                "The local Poppler tools are missing. Install pdfinfo, pdftotext and pdftoppm or import page images.",
            ),
            Some(72) => Some(INVALID),
            Some(73) => Some(
                "This file contains active content, links to external resources or embedded objects. Export a static PDF or import page images.",
            ),
            Some(74) => Some(LIMIT),
            Some(75) => Some(TIMEOUT),
            Some(76) => Some(
                "LibreOffice is unavailable in the local sandbox. Export the document as PDF or import page images.",
            ),
            Some(77) => Some(RANGE),
            _ => Some(UNAVAILABLE),
        };
        if let Some(msg) = failure {
            return Err(msg.into());
        }
        write.join().map_err(|_| INVALID)?.map_err(|_| INVALID)?;
        let reply = read.join().map_err(|_| INVALID)?.map_err(|_| INVALID)?;
        decode(&reply, first, limit)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_names_and_content_before_starting_tools() {
        for name in [
            "deck.pptm",
            "../file.pdf",
            "a\\file.pdf",
            "b.pdf\0",
            "mismatch.docx",
        ] {
            assert!(convert_range(name, b"%PDF-1.6", 1, 1).is_err());
        }
        assert!(convert_range("file.pdf", &[], 1, 1).is_err());
        assert!(convert_range("file.pptx", b"not office", 1, 1).is_err());
    }

    #[test]
    fn decoder_rejects_truncated_or_invalid_windows() {
        for data in [
            &[][..],
            &[0, 0, 0, 0],
            &[0, 0, 0, 31],
            &[0, 0, 0, 1, 0, 0, 0, 4],
            &[0, 0, 0, 1, 255, 255, 255, 255, 0, 0, 0, 0],
            &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 128, 1],
        ] {
            assert!(decode(data, 1, 1).is_err());
        }
    }

    #[test]
    fn invalid_ranges_never_launch_a_renderer() {
        for (first, limit) in [(0, 1), (1, 0), (1, 13), (usize::MAX, 1)] {
            assert_eq!(
                convert_range("file.pdf", b"%PDF-", first, limit)
                    .err()
                    .as_deref(),
                Some(RANGE)
            );
        }
    }

    #[test]
    fn jumps_directly_to_the_last_page_of_a_long_pdf_or_reports_missing_tools() {
        // Build the fixture in memory. No downloader, app data, or test assets are needed.
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!(
                "<< /Type /Pages /Count 31 /Kids [{}] >>",
                (0..31)
                    .map(|i| format!("{} 0 R", 4 + 2 * i))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        ];
        for page in 1..=31 {
            let text = format!("BT /F1 16 Tf 10 45 Td (Page {page}) Tj ET");
            objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 150 90] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>", 3+2*page));
            objects.push(format!(
                "<< /Length {} >>\nstream\n{text}\nendstream",
                text.len()
            ));
        }
        let mut file = String::from("%PDF-1.5\n");
        let mut xref = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
        for (i, object) in objects.iter().enumerate() {
            xref += &format!("{:010} 00000 n \n", file.len());
            file += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
        }
        file += &format!(
            "{xref}trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            objects.len() + 1,
            file.len()
        );
        match convert_range("long.pdf", file.as_bytes(), 31, 6) {
            Ok(result) => {
                assert_eq!(
                    (result.total, result.first, result.pages.len()),
                    (31, 31, 1)
                );
                assert_eq!(result.pages[0].text, "Page 31");
                assert!(result.pages[0].png.len() > 64);
            }
            Err(message) => assert!(
                message == UNAVAILABLE
                    || message.contains("Poppler")
                    || message.contains("unavailable here"),
                "{message}"
            ),
        }
    }
}
