use crate::vault::SecretMasker;
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::Mutex;
use tokio::sync::mpsc;

pub struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    input_tx: Option<std::sync::mpsc::Sender<Vec<u8>>>,
    output_rx: mpsc::Receiver<String>,
    child: Box<dyn Child + Send + Sync>,
    pub shell_name: String,
}

type Shell<'a> = (&'a str, &'a [&'a str], &'a str);

fn interactive_shell(windows: bool, bash_available: bool) -> Shell<'static> {
    if windows {
        ("powershell.exe", &["-NoLogo"], "powershell")
    } else if bash_available {
        ("/bin/bash", &["-i"], "bash")
    } else {
        ("/bin/sh", &["-i"], "sh")
    }
}

impl PtySession {
    pub fn spawn(
        cwd: &Path,
        env_vars: &[(String, String)],
        masker: SecretMasker,
        cols: u16,
        rows: u16,
    ) -> Result<Self, String> {
        let bash_available = cfg!(unix) && Path::new("/bin/bash").is_file();
        Self::spawn_with_shell(
            cwd,
            env_vars,
            masker,
            cols,
            rows,
            interactive_shell(cfg!(windows), bash_available),
        )
    }

    fn spawn_with_shell(
        cwd: &Path,
        env_vars: &[(String, String)],
        masker: SecretMasker,
        cols: u16,
        rows: u16,
        (shell_bin, args, shell_name): Shell<'_>,
    ) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to open PTY: {e}"))?;

        let mut cmd = CommandBuilder::new(shell_bin);
        for &a in args {
            cmd.arg(a);
        }
        cmd.cwd(cwd);
        for (k, v) in env_vars {
            cmd.env(k, v);
        }

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("Failed to start shell '{shell_bin}': {e}"))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("PTY reader failed: {e}"))?;
        let mut writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("PTY writer failed: {e}"))?;

        let (out_tx, out_rx) = mpsc::channel::<String>(128);
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let raw = String::from_utf8_lossy(&buf[..n]);
                        let masked = masker.mask(&raw);
                        if out_tx.blocking_send(masked).is_err() {
                            break;
                        }
                    }
                }
            }
        });

        let (in_tx, in_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(bytes) = in_rx.recv() {
                if writer
                    .write_all(&bytes)
                    .and_then(|_| writer.flush())
                    .is_err()
                {
                    break;
                }
            }
        });

        Ok(Self {
            master: Mutex::new(pair.master),
            input_tx: Some(in_tx),
            output_rx: out_rx,
            child,
            shell_name: shell_name.to_string(),
        })
    }

    pub fn write_input(&self, data: &str) {
        if let Some(tx) = &self.input_tx {
            let _ = tx.send(data.as_bytes().to_vec());
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self
            .master
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resize(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            });
    }

    pub async fn read_output(&mut self) -> Option<String> {
        self.output_rx.recv().await
    }

    pub async fn wait_exit_code(&mut self) -> Option<u32> {
        pending_exit(|| {
            self.child
                .try_wait()
                .ok()
                .flatten()
                .map(|st| st.exit_code())
        })
        .await
    }

    pub fn close(&mut self) {
        self.input_tx.take();
        if let Ok(None) = self.child.try_wait() {
            if let Some(pid) = self.child.process_id() {
                crate::adapters::kill_process_tree_by_pid(pid);
            }
            let _ = self.child.kill();
            for _ in 0..5 {
                if let Ok(Some(_)) = self.child.try_wait() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

impl Drop for PtySession {
    fn drop(&mut self) {
        self.close();
    }
}

// A terminal stream can close before the process exits. Neither a timeout
// nor a failed status lookup is evidence that an operation succeeded.
async fn pending_exit(mut check: impl FnMut() -> Option<u32>) -> Option<u32> {
    for _ in 0..20 {
        if let Some(code) = check() {
            return Some(code);
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    check()
}

#[cfg(test)]
mod tests {
    #[test]
    fn interactive_shell_fallback_and_unavailable_executable_are_explicit() {
        use super::*;
        assert_eq!(interactive_shell(false, true).0, "/bin/bash");
        assert_eq!(interactive_shell(false, false).0, "/bin/sh");
        let windows = interactive_shell(true, true);
        assert_eq!(windows.0, "powershell.exe");
        assert_eq!(windows.1, ["-NoLogo"]);
        let cwd = std::env::temp_dir();
        let missing = cwd.join(format!("vc-missing-shell-{}", uuid::Uuid::new_v4()));
        let result = PtySession::spawn_with_shell(
            &cwd,
            &[],
            SecretMasker::new(),
            80,
            24,
            (missing.to_str().unwrap(), windows.1, "powershell"),
        );
        assert!(matches!(result, Err(message) if message.contains("Failed to start shell")));
    }

    #[tokio::test]
    async fn unavailable_terminal_exit_is_distinct_from_success() {
        assert_eq!(super::pending_exit(|| None).await, None);
        assert_eq!(super::pending_exit(|| Some(0)).await, Some(0));
        let mut delayed = [None, Some(3)].into_iter();
        assert_eq!(
            super::pending_exit(|| delayed.next().flatten()).await,
            Some(3)
        );
    }
}
