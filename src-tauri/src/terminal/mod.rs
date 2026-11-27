use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use uuid::Uuid;

use crate::error::AppError;
use crate::ssh::client::{build_interactive_ssh_args, SshTarget};

#[cfg(unix)]
const ALLOWED_SHELLS: &[&str] = &[
    "/bin/zsh",
    "/usr/bin/zsh",
    "/bin/bash",
    "/usr/bin/bash",
    "/bin/sh",
    "/opt/homebrew/bin/fish",
    "/usr/local/bin/fish",
    "/usr/bin/fish",
];

#[cfg(windows)]
const ALLOWED_SHELLS: &[&str] = &[
    r"C:\Program Files\PowerShell\7\pwsh.exe",
    r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe",
    r"C:\Windows\System32\cmd.exe",
];

struct PtySession {
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Mutex<Box<dyn Write + Send>>,
    child: Arc<Mutex<Option<Box<dyn Child + Send + Sync>>>>,
    pid: Option<u32>,
    closed: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct PtyManager {
    sessions: Arc<Mutex<HashMap<String, Arc<PtySession>>>>,
}

impl PtyManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn spawn_session<FData, FExit>(
        &self,
        cwd: PathBuf,
        cols: u16,
        rows: u16,
        on_data: FData,
        on_exit: FExit,
    ) -> Result<String, AppError>
    where
        FData: Fn(String, String) + Send + 'static,
        FExit: Fn(String, Option<u32>) + Send + 'static,
    {
        if !cwd.is_dir() {
            return Err(AppError::InvalidPath(format!(
                "PTY working directory is not a directory: {}",
                cwd.display()
            )));
        }

        let safe_cols = cols.max(10);
        let safe_rows = rows.max(4);
        let shell = resolve_allowlisted_shell();

        let mut cmd = CommandBuilder::new(&shell);
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        self.spawn_command_session(cmd, safe_cols, safe_rows, on_data, on_exit)
    }

    pub fn spawn_ssh_session<FData, FExit>(
        &self,
        target: &SshTarget,
        cols: u16,
        rows: u16,
        on_data: FData,
        on_exit: FExit,
    ) -> Result<String, AppError>
    where
        FData: Fn(String, String) + Send + 'static,
        FExit: Fn(String, Option<u32>) + Send + 'static,
    {
        let args = build_interactive_ssh_args(target)?;
        let ssh_bin = crate::platform::resolve_ssh_binary("ssh")?;
        let mut cmd = CommandBuilder::new(ssh_bin);
        cmd.args(&args);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        self.spawn_command_session(cmd, cols.max(10), rows.max(4), on_data, on_exit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_program_session<FData, FExit>(
        &self,
        program: &std::path::Path,
        args: &[String],
        cwd: PathBuf,
        cols: u16,
        rows: u16,
        on_data: FData,
        on_exit: FExit,
    ) -> Result<String, AppError>
    where
        FData: Fn(String, String) + Send + 'static,
        FExit: Fn(String, Option<u32>) + Send + 'static,
    {
        self.spawn_program_session_with_env(program, args, cwd, &[], cols, rows, on_data, on_exit)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_program_session_with_env<FData, FExit>(
        &self,
        program: &std::path::Path,
        args: &[String],
        cwd: PathBuf,
        extra_env: &[(String, String)],
        cols: u16,
        rows: u16,
        on_data: FData,
        on_exit: FExit,
    ) -> Result<String, AppError>
    where
        FData: Fn(String, String) + Send + 'static,
        FExit: Fn(String, Option<u32>) + Send + 'static,
    {
        if !cwd.is_dir() {
            return Err(AppError::InvalidPath(format!(
                "PTY working directory is not a directory: {}",
                cwd.display()
            )));
        }
        let mut cmd = CommandBuilder::new(program);
        cmd.args(args);
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }

        self.spawn_command_session(cmd, cols.max(10), rows.max(4), on_data, on_exit)
    }

    fn spawn_command_session<FData, FExit>(
        &self,
        cmd: CommandBuilder,
        safe_cols: u16,
        safe_rows: u16,
        on_data: FData,
        on_exit: FExit,
    ) -> Result<String, AppError>
    where
        FData: Fn(String, String) + Send + 'static,
        FExit: Fn(String, Option<u32>) + Send + 'static,
    {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: safe_rows,
                cols: safe_cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::PtyError(format!("Failed to open PTY: {e}")))?;

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| AppError::PtyError(format!("Failed to spawn PTY process: {e}")))?;
        drop(pair.slave);

        let pid = child.process_id();
        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| AppError::PtyError(format!("Failed to clone PTY reader: {e}")))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| AppError::PtyError(format!("Failed to obtain PTY writer: {e}")))?;

        let session_id = Uuid::new_v4().to_string();
        let child_arc = Arc::new(Mutex::new(Some(child)));
        let closed = Arc::new(AtomicBool::new(false));

        let session = Arc::new(PtySession {
            master: Mutex::new(pair.master),
            writer: Mutex::new(writer),
            child: Arc::clone(&child_arc),
            pid,
            closed: Arc::clone(&closed),
        });

        {
            let mut map = self
                .sessions
                .lock()
                .map_err(|_| AppError::PtyError("PTY session registry poisoned".into()))?;
            map.insert(session_id.clone(), Arc::clone(&session));
        }

        let sessions_ref = Arc::clone(&self.sessions);
        let sid_thread = session_id.clone();

        thread::Builder::new()
            .name(format!("nostd-pty-reader-{}", &session_id[..8]))
            .spawn(move || {
                let mut buf = [0u8; 4096];
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            let text = String::from_utf8_lossy(&buf[..n]).to_string();
                            on_data(sid_thread.clone(), text);
                        }
                        Err(_) => break,
                    }
                }

                let exit_code = {
                    if let Ok(mut guard) = child_arc.lock() {
                        guard
                            .take()
                            .and_then(|mut c| c.wait().ok())
                            .map(|status| status.exit_code())
                    } else {
                        None
                    }
                };

                if let Ok(mut map) = sessions_ref.lock() {
                    map.remove(&sid_thread);
                }

                let _was_closed = closed.load(Ordering::SeqCst);
                on_exit(sid_thread, exit_code);
            })
            .map_err(|e| AppError::PtyError(format!("Failed to spawn PTY reader thread: {e}")))?;

        Ok(session_id)
    }

    pub fn write(&self, session_id: &str, data: &str) -> Result<(), AppError> {
        let session = self.get_session(session_id)?;
        let mut writer = session
            .writer
            .lock()
            .map_err(|_| AppError::PtyError("PTY writer lock poisoned".into()))?;
        writer
            .write_all(data.as_bytes())
            .map_err(|e| AppError::PtyError(format!("Failed writing to PTY: {e}")))?;
        writer
            .flush()
            .map_err(|e| AppError::PtyError(format!("Failed flushing PTY: {e}")))?;
        Ok(())
    }

    pub fn resize(&self, session_id: &str, cols: u16, rows: u16) -> Result<(), AppError> {
        let session = self.get_session(session_id)?;
        let master = session
            .master
            .lock()
            .map_err(|_| AppError::PtyError("PTY master lock poisoned".into()))?;
        master
            .resize(PtySize {
                rows: rows.max(4),
                cols: cols.max(10),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| AppError::PtyError(format!("Failed resizing PTY: {e}")))?;
        Ok(())
    }

    pub fn interrupt(&self, session_id: &str) -> Result<(), AppError> {
        self.write(session_id, "\x03")
    }

    pub fn session_pid(&self, session_id: &str) -> Option<u32> {
        self.sessions
            .lock()
            .ok()
            .and_then(|m| m.get(session_id).and_then(|s| s.pid))
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn close(&self, session_id: &str) -> Result<(), AppError> {
        let session = {
            let mut map = self
                .sessions
                .lock()
                .map_err(|_| AppError::PtyError("PTY session registry poisoned".into()))?;
            map.remove(session_id)
        };

        if let Some(session) = session {
            terminate_session(&session);
        }
        Ok(())
    }

    pub fn shutdown_all(&self) {
        let sessions = {
            if let Ok(mut map) = self.sessions.lock() {
                map.drain().map(|(_, v)| v).collect::<Vec<_>>()
            } else {
                Vec::new()
            }
        };

        for session in sessions {
            terminate_session(&session);
        }
    }

    fn get_session(&self, session_id: &str) -> Result<Arc<PtySession>, AppError> {
        let map = self
            .sessions
            .lock()
            .map_err(|_| AppError::PtyError("PTY session registry poisoned".into()))?;
        map.get(session_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("PTY session {session_id}")))
    }
}

fn resolve_allowlisted_shell() -> String {
    #[cfg(unix)]
    if let Ok(env_shell) = std::env::var("SHELL") {
        if ALLOWED_SHELLS.contains(&env_shell.as_str()) && std::path::Path::new(&env_shell).exists()
        {
            return env_shell;
        }
    }
    #[cfg(windows)]
    if let Ok(comspec) = std::env::var("COMSPEC") {
        if ALLOWED_SHELLS
            .iter()
            .any(|s| s.eq_ignore_ascii_case(&comspec))
            && std::path::Path::new(&comspec).exists()
        {
            return comspec;
        }
    }
    for shell in ALLOWED_SHELLS {
        if std::path::Path::new(shell).exists() {
            return (*shell).to_string();
        }
    }
    #[cfg(windows)]
    {
        "cmd.exe".to_string()
    }
    #[cfg(not(windows))]
    {
        "/bin/sh".to_string()
    }
}

fn terminate_session(session: &PtySession) {
    session.closed.store(true, Ordering::SeqCst);

    if let Some(pid) = session.pid {
        crate::platform::terminate_process_group(pid, false);
    }

    let deadline = Instant::now() + Duration::from_millis(250);
    loop {
        if let Ok(mut guard) = session.child.lock() {
            if let Some(child) = guard.as_mut() {
                if let Ok(Some(_)) = child.try_wait() {
                    guard.take();
                    return;
                }
            } else {
                return;
            }
        }
        if Instant::now() >= deadline {
            break;
        }
        thread::sleep(Duration::from_millis(15));
    }

    if let Some(pid) = session.pid {
        crate::platform::terminate_process_group(pid, true);
    }

    if let Ok(mut guard) = session.child.lock() {
        if let Some(mut child) = guard.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use tempfile::tempdir;

    #[test]
    fn spawns_writes_resizes_interrupts_and_cleans_up_pid() {
        let dir = tempdir().expect("tempdir");
        let mgr = PtyManager::new();
        let (tx_data, rx_data) = mpsc::channel::<String>();
        let (tx_exit, rx_exit) = mpsc::channel::<Option<u32>>();

        let sid = mgr
            .spawn_session(
                dir.path().to_path_buf(),
                80,
                24,
                move |_, chunk| {
                    let _ = tx_data.send(chunk);
                },
                move |_, code| {
                    let _ = tx_exit.send(code);
                },
            )
            .expect("spawn PTY");

        #[cfg_attr(not(unix), allow(unused_variables))]
        let pid = mgr.session_pid(&sid).expect("pid present");
        mgr.resize(&sid, 120, 40).expect("resize PTY");
        mgr.write(&sid, "echo NOSTD_PTY_OK\n").expect("write echo");

        let mut output = String::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok(chunk) = rx_data.recv_timeout(Duration::from_millis(100)) {
                output.push_str(&chunk);
                if output.contains("NOSTD_PTY_OK") {
                    break;
                }
            }
        }
        assert!(
            output.contains("NOSTD_PTY_OK"),
            "expected echo marker in PTY output, got: {output:?}"
        );

        // Start a long sleep and verify interrupt stops it so a subsequent marker runs
        #[cfg(unix)]
        {
            mgr.write(&sid, "sleep 30; echo AFTER_SLEEP\n")
                .expect("write sleep");
            thread::sleep(Duration::from_millis(200));
            mgr.interrupt(&sid).expect("interrupt PTY");
            mgr.write(&sid, "echo AFTER_SIGINT\n")
                .expect("write after sigint");

            let mut interrupted_output = String::new();
            let wait_start = Instant::now();
            while wait_start.elapsed() < Duration::from_secs(5) {
                if let Ok(chunk) = rx_data.recv_timeout(Duration::from_millis(100)) {
                    interrupted_output.push_str(&chunk);
                    if interrupted_output.contains("AFTER_SIGINT") {
                        break;
                    }
                }
            }
            assert!(
                interrupted_output.contains("AFTER_SIGINT"),
                "expected AFTER_SIGINT after Ctrl+C, got: {interrupted_output:?}"
            );
        }

        mgr.close(&sid).expect("close PTY");
        let _ = rx_exit.recv_timeout(Duration::from_secs(2));

        #[cfg(unix)]
        {
            // Give OS a brief moment to release PID table entry after wait()
            thread::sleep(Duration::from_millis(50));
            let alive = unsafe { libc::kill(pid as libc::pid_t, 0) };
            assert_ne!(alive, 0, "PTY child PID {pid} survived cleanup!");
        }
    }

    #[test]
    fn spawns_multiple_sessions_and_shuts_down_all_cleanly() {
        let dir = tempdir().expect("tempdir");
        let mgr = PtyManager::new();
        let (tx_data, rx_data) = mpsc::channel::<(String, String)>();

        let tx1 = tx_data.clone();
        let sid1 = mgr
            .spawn_session(
                dir.path().to_path_buf(),
                80,
                24,
                move |sid, chunk| {
                    let _ = tx1.send((sid, chunk));
                },
                |_, _| {},
            )
            .expect("spawn PTY 1");

        let tx2 = tx_data;
        let sid2 = mgr
            .spawn_session(
                dir.path().to_path_buf(),
                80,
                24,
                move |sid, chunk| {
                    let _ = tx2.send((sid, chunk));
                },
                |_, _| {},
            )
            .expect("spawn PTY 2");

        assert_ne!(sid1, sid2);
        assert_eq!(mgr.active_session_count(), 2);

        #[cfg_attr(not(unix), allow(unused_variables))]
        let pid1 = mgr.session_pid(&sid1).expect("pid1");
        #[cfg_attr(not(unix), allow(unused_variables))]
        let pid2 = mgr.session_pid(&sid2).expect("pid2");

        mgr.write(&sid1, "echo NOSTD_MULTI_ONE\n").expect("write 1");
        mgr.write(&sid2, "echo NOSTD_MULTI_TWO\n").expect("write 2");

        let mut out1 = String::new();
        let mut out2 = String::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if let Ok((sid, chunk)) = rx_data.recv_timeout(Duration::from_millis(100)) {
                if sid == sid1 {
                    out1.push_str(&chunk);
                } else if sid == sid2 {
                    out2.push_str(&chunk);
                }
                if out1.contains("NOSTD_MULTI_ONE") && out2.contains("NOSTD_MULTI_TWO") {
                    break;
                }
            }
        }

        assert!(out1.contains("NOSTD_MULTI_ONE"), "out1={out1:?}");
        assert!(out2.contains("NOSTD_MULTI_TWO"), "out2={out2:?}");

        mgr.shutdown_all();
        assert_eq!(mgr.active_session_count(), 0);

        #[cfg(unix)]
        {
            thread::sleep(Duration::from_millis(80));
            assert_ne!(
                unsafe { libc::kill(pid1 as libc::pid_t, 0) },
                0,
                "PTY child PID1 {pid1} survived shutdown_all!"
            );
            assert_ne!(
                unsafe { libc::kill(pid2 as libc::pid_t, 0) },
                0,
                "PTY child PID2 {pid2} survived shutdown_all!"
            );
        }
    }
}
