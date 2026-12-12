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

fn default_shell() -> (&'static str, Vec<&'static str>, &'static str) {
    #[cfg(windows)]
    {
        ("powershell.exe", vec!["-NoLogo"], "powershell")
    }
    #[cfg(not(windows))]
    {
        if Path::new("/bin/bash").exists() {
            ("/bin/bash", vec!["-i"], "bash")
        } else {
            ("/bin/sh", vec!["-i"], "sh")
        }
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
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(4),
                cols: cols.max(20),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("Failed to open PTY: {e}"))?;

        let (shell_bin, args, shell_name) = default_shell();
        let mut cmd = CommandBuilder::new(shell_bin);
        for a in args {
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
                if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() {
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

    pub async fn wait_exit_code(&mut self) -> u32 {
        for _ in 0..20 {
            if let Ok(Some(st)) = self.child.try_wait() {
                return st.exit_code();
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        self.child
            .try_wait()
            .ok()
            .flatten()
            .map(|st| st.exit_code())
            .unwrap_or(0)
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
