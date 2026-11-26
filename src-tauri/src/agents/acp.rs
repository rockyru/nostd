use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::agents::protocol::{
    AgentEvent, BoundedStderrBuffer, PermissionDecision, PermissionRequest,
};
use crate::error::AppError;

const DEFAULT_STDERR_CAP_BYTES: usize = 64 * 1024;
const MAX_EVENTS: usize = 1000;

pub type PermissionCallback =
    Box<dyn FnMut(&PermissionRequest) -> PermissionDecision + Send + 'static>;

pub struct AcpClient {
    child: Arc<Mutex<Option<Child>>>,
    pid: u32,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    next_id: AtomicU64,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    events: Arc<Mutex<Vec<AgentEvent>>>,
    malformed_lines: Arc<AtomicU64>,
    stderr_buffer: Arc<Mutex<BoundedStderrBuffer>>,
    permission_handler: Arc<Mutex<PermissionCallback>>,
    stdout_thread: Mutex<Option<JoinHandle<()>>>,
    stderr_thread: Mutex<Option<JoinHandle<()>>>,
}

impl AcpClient {
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: &Path,
        permission_handler: PermissionCallback,
    ) -> Result<Self, AppError> {
        Self::spawn_with_env(program, args, cwd, &[], permission_handler)
    }

    pub fn spawn_with_env(
        program: &Path,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
        permission_handler: PermissionCallback,
    ) -> Result<Self, AppError> {
        if !cwd.is_dir() {
            return Err(AppError::InvalidPath(format!(
                "Agent working directory is not a directory: {}",
                cwd.display()
            )));
        }

        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_clear();

        for var in ["PATH", "HOME", "TERM"] {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn().map_err(|e| {
            AppError::AgentError(format!("Failed to spawn {}: {e}", program.display()))
        })?;
        let pid = child.id();

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::AgentError("Failed to capture agent stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::AgentError("Failed to capture agent stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AppError::AgentError("Failed to capture agent stderr".into()))?;

        let stdin_arc = Arc::new(Mutex::new(Some(stdin)));
        let pending = Arc::new(Mutex::new(HashMap::<u64, mpsc::Sender<Value>>::new()));
        let events = Arc::new(Mutex::new(Vec::<AgentEvent>::new()));
        let malformed_lines = Arc::new(AtomicU64::new(0));
        let stderr_buffer = Arc::new(Mutex::new(BoundedStderrBuffer::new(
            DEFAULT_STDERR_CAP_BYTES,
        )));
        let perm_arc = Arc::new(Mutex::new(permission_handler));

        let pending_stdout = Arc::clone(&pending);
        let events_stdout = Arc::clone(&events);
        let malformed_stdout = Arc::clone(&malformed_lines);
        let perm_stdout = Arc::clone(&perm_arc);
        let stdin_for_reply = Arc::clone(&stdin_arc);

        let stdout_thread = thread::Builder::new()
            .name("nostd-acp-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut seq: u64 = 0;
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                                malformed_stdout.fetch_add(1, Ordering::SeqCst);
                                continue;
                            };

                            let method = val.get("method").and_then(|m| m.as_str());
                            let id_val = val.get("id");

                            if let (Some(method_name), Some(req_id)) = (method, id_val) {
                                if method_name == "session/request_permission" {
                                    let params = val.get("params");
                                    let tool_call = params.and_then(|p| p.get("toolCall"));
                                    let tool_name = params
                                        .and_then(|p| p.get("toolName"))
                                        .and_then(|s| s.as_str())
                                        .or_else(|| {
                                            tool_call
                                                .and_then(|tc| tc.get("kind"))
                                                .and_then(|s| s.as_str())
                                        })
                                        .unwrap_or("unknown")
                                        .to_string();
                                    let title = params
                                        .and_then(|p| p.get("title"))
                                        .and_then(|s| s.as_str())
                                        .or_else(|| {
                                            tool_call
                                                .and_then(|tc| tc.get("title"))
                                                .and_then(|s| s.as_str())
                                        })
                                        .unwrap_or("Permission request")
                                        .to_string();
                                    let req = PermissionRequest {
                                        id: req_id.clone(),
                                        session_id: params
                                            .and_then(|p| p.get("sessionId"))
                                            .and_then(|s| s.as_str())
                                            .unwrap_or_default()
                                            .to_string(),
                                        tool_name,
                                        title,
                                    };
                                    let decision = perm_stdout
                                        .lock()
                                        .map(|mut cb| cb(&req))
                                        .unwrap_or(PermissionDecision::Deny);
                                    let options = params
                                        .and_then(|p| p.get("options"))
                                        .and_then(|o| o.as_array());
                                    let outcome_val = if let Some(opts) = options {
                                        let pick_id = |prefix: &str| {
                                            opts.iter()
                                                .find(|o| {
                                                    o.get("kind")
                                                        .and_then(|k| k.as_str())
                                                        .is_some_and(|k| k.starts_with(prefix))
                                                })
                                                .and_then(|o| o.get("optionId"))
                                                .and_then(|id| id.as_str())
                                        };
                                        match decision {
                                            PermissionDecision::AllowOnce => {
                                                let id = pick_id("allow").or_else(|| {
                                                    opts.first()
                                                        .and_then(|o| o.get("optionId"))
                                                        .and_then(|id| id.as_str())
                                                });
                                                if let Some(opt_id) = id {
                                                    json!({ "outcome": "selected", "optionId": opt_id })
                                                } else {
                                                    json!({ "outcome": "cancelled" })
                                                }
                                            }
                                            PermissionDecision::Deny => {
                                                if let Some(opt_id) = pick_id("reject") {
                                                    json!({ "outcome": "selected", "optionId": opt_id })
                                                } else {
                                                    json!({ "outcome": "cancelled" })
                                                }
                                            }
                                        }
                                    } else {
                                        match decision {
                                            PermissionDecision::AllowOnce => json!("approved"),
                                            PermissionDecision::Deny => json!("denied"),
                                        }
                                    };
                                    let reply = json!({
                                        "jsonrpc": "2.0",
                                        "id": req_id,
                                        "result": { "outcome": outcome_val }
                                    });
                                    if let Ok(mut guard) = stdin_for_reply.lock() {
                                        if let Some(writer) = guard.as_mut() {
                                            let _ = writeln!(writer, "{reply}");
                                            let _ = writer.flush();
                                        }
                                    }
                                }
                                continue;
                            }

                            if method.is_none() {
                                if let Some(num_id) = id_val.and_then(|v| v.as_u64()) {
                                    if let Ok(mut map) = pending_stdout.lock() {
                                        if let Some(tx) = map.remove(&num_id) {
                                            let _ = tx.send(val);
                                        }
                                    }
                                    continue;
                                }
                            }

                            if let Some(method_name) = method {
                                seq += 1;
                                if let Ok(mut ev) = events_stdout.lock() {
                                    if ev.len() < MAX_EVENTS {
                                        ev.push(AgentEvent {
                                            sequence: seq,
                                            method: method_name.to_string(),
                                            payload: val
                                                .get("params")
                                                .cloned()
                                                .unwrap_or(Value::Null),
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            })
            .map_err(|e| AppError::AgentError(format!("Failed to spawn ACP stdout reader: {e}")))?;

        let stderr_ref = Arc::clone(&stderr_buffer);
        let stderr_thread = thread::Builder::new()
            .name("nostd-acp-stderr".into())
            .spawn(move || {
                let mut reader = BufReader::new(stderr);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            let clean = line.trim_end_matches(['\r', '\n']);
                            if let Ok(mut buf) = stderr_ref.lock() {
                                buf.push_line(clean);
                            }
                        }
                    }
                }
            })
            .map_err(|e| AppError::AgentError(format!("Failed to spawn ACP stderr reader: {e}")))?;

        Ok(Self {
            child: Arc::new(Mutex::new(Some(child))),
            pid,
            stdin: stdin_arc,
            next_id: AtomicU64::new(1),
            pending,
            events,
            malformed_lines,
            stderr_buffer,
            permission_handler: perm_arc,
            stdout_thread: Mutex::new(Some(stdout_thread)),
            stderr_thread: Mutex::new(Some(stderr_thread)),
        })
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn set_permission_handler(&self, cb: PermissionCallback) {
        if let Ok(mut guard) = self.permission_handler.lock() {
            *guard = cb;
        }
    }

    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        {
            let mut map = self
                .pending
                .lock()
                .map_err(|_| AppError::AgentError("Pending map lock poisoned".into()))?;
            map.insert(id, tx);
        }

        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params
        });

        {
            let mut stdin_guard = self
                .stdin
                .lock()
                .map_err(|_| AppError::AgentError("ACP stdin lock poisoned".into()))?;
            let Some(writer) = stdin_guard.as_mut() else {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                return Err(AppError::AgentError("Agent stdin closed".into()));
            };
            if let Err(err) = writeln!(writer, "{payload}").and_then(|_| writer.flush()) {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                return Err(AppError::AgentError(format!(
                    "Failed writing ACP request {method}: {err}"
                )));
            }
        }

        match rx.recv_timeout(timeout) {
            Ok(resp) => {
                if let Some(err) = resp.get("error") {
                    return Err(AppError::AgentError(format!("{method} failed: {err}")));
                }
                Ok(resp.get("result").cloned().unwrap_or(Value::Null))
            }
            Err(_) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(AppError::Timeout(format!(
                    "ACP request '{method}' timed out after {} ms",
                    timeout.as_millis()
                )))
            }
        }
    }

    pub fn initialize(&self, timeout: Duration) -> Result<Value, AppError> {
        self.request(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": { "readTextFile": false, "writeTextFile": false },
                    "terminal": false
                },
                "clientInfo": { "name": "nostd", "version": "0.1.0" }
            }),
            timeout,
        )
    }

    pub fn new_session(&self, cwd: &Path, timeout: Duration) -> Result<String, AppError> {
        let res = self.request(
            "session/new",
            json!({ "cwd": cwd.to_string_lossy() }),
            timeout,
        )?;
        if let Some(models) = res.get("models") {
            if let Ok(mut ev) = self.events.lock() {
                if ev.len() < MAX_EVENTS {
                    let next_seq = ev.last().map(|e| e.sequence + 1).unwrap_or(1);
                    ev.push(AgentEvent {
                        sequence: next_seq,
                        method: "acp/models".to_string(),
                        payload: models.clone(),
                    });
                }
            }
        }
        res.get("sessionId")
            .and_then(|s| s.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| AppError::AgentError("Missing sessionId in session/new result".into()))
    }

    pub fn set_model(
        &self,
        session_id: &str,
        model_id: &str,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        self.request(
            "session/set_model",
            json!({
                "sessionId": session_id,
                "modelId": model_id
            }),
            timeout,
        )
    }

    pub fn prompt(
        &self,
        session_id: &str,
        text: &str,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let res = self.request(
            "session/prompt",
            json!({
                "sessionId": session_id,
                "prompt": [{ "type": "text", "text": text }]
            }),
            timeout,
        )?;
        if res.get("usage").is_some() {
            if let Ok(mut ev) = self.events.lock() {
                if ev.len() < MAX_EVENTS {
                    let next_seq = ev.last().map(|e| e.sequence + 1).unwrap_or(1);
                    ev.push(AgentEvent {
                        sequence: next_seq,
                        method: "acp/usage".to_string(),
                        payload: res.clone(),
                    });
                }
            }
        }
        Ok(res)
    }

    pub fn malformed_line_count(&self) -> u64 {
        self.malformed_lines.load(Ordering::SeqCst)
    }

    pub fn events(&self) -> Vec<AgentEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }

    pub fn stderr_snapshot(&self) -> (String, usize, usize, usize) {
        if let Ok(buf) = self.stderr_buffer.lock() {
            (
                buf.joined(),
                buf.current_bytes(),
                buf.dropped_lines(),
                buf.total_bytes_seen(),
            )
        } else {
            (String::new(), 0, 0, 0)
        }
    }

    pub fn shutdown(&self) {
        if let Ok(mut guard) = self.stdin.lock() {
            guard.take();
        }

        if let Ok(mut child_guard) = self.child.lock() {
            if let Some(mut child) = child_guard.take() {
                #[cfg(unix)]
                unsafe {
                    libc::kill(self.pid as libc::pid_t, libc::SIGTERM);
                }

                let deadline = Instant::now() + Duration::from_millis(250);
                let mut exited = false;
                while Instant::now() < deadline {
                    if let Ok(Some(_)) = child.try_wait() {
                        exited = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(15));
                }

                if !exited {
                    #[cfg(unix)]
                    unsafe {
                        libc::kill(self.pid as libc::pid_t, libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                }
            }
        }

        if let Some(h) = self.stdout_thread.lock().ok().and_then(|mut g| g.take()) {
            let _ = h.join();
        }
        if let Some(h) = self.stderr_thread.lock().ok().and_then(|mut g| g.take()) {
            let _ = h.join();
        }
    }
}

impl Drop for AcpClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn resolve_node() -> PathBuf {
        if let Ok(env_bin) = std::env::var("NODE_BIN") {
            let p = PathBuf::from(env_bin);
            if p.exists() {
                return p;
            }
        }
        let nvm_node = PathBuf::from("/Users/rutherbergonia/.nvm/versions/node/v22.23.4/bin/node");
        if nvm_node.exists() {
            return nvm_node;
        }
        PathBuf::from("node")
    }

    fn fake_agent_script() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("fixtures/fake-agents/fake_acp_agent.mjs")
    }

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .to_path_buf()
    }

    fn spawn_fake(mode: &str, perm: PermissionCallback) -> AcpClient {
        let args = vec![
            fake_agent_script().to_string_lossy().to_string(),
            "--mode".to_string(),
            mode.to_string(),
        ];
        AcpClient::spawn(&resolve_node(), &args, &repo_root(), perm).expect("spawn fake acp agent")
    }

    #[test]
    fn normal_fragmented_and_out_of_order_modes_succeed() {
        for mode in ["normal", "fragmented", "out-of-order"] {
            let client = spawn_fake(mode, Box::new(|_| PermissionDecision::Deny));
            let init = client
                .initialize(Duration::from_secs(3))
                .expect("initialize must pass");
            assert_eq!(init["protocolVersion"], 1);
            let sid = client
                .new_session(&repo_root(), Duration::from_secs(3))
                .expect("new_session");
            let res = client
                .prompt(&sid, "hello", Duration::from_secs(3))
                .expect("prompt");
            assert_eq!(res["stopReason"], "end_turn");
            client.shutdown();
        }
    }

    #[test]
    fn invalid_json_noise_is_counted_without_crashing() {
        let client = spawn_fake("invalid-json", Box::new(|_| PermissionDecision::Deny));
        let init = client
            .initialize(Duration::from_secs(3))
            .expect("initialize recovers past invalid json");
        assert_eq!(init["protocolVersion"], 1);
        assert_eq!(client.malformed_line_count(), 2);
        client.shutdown();
    }

    #[test]
    fn stderr_flood_is_bounded_and_secrets_are_redacted() {
        let client = spawn_fake("stderr-flood", Box::new(|_| PermissionDecision::Deny));
        let init = client
            .initialize(Duration::from_secs(5))
            .expect("initialize during stderr flood");
        assert_eq!(init["protocolVersion"], 1);
        let deadline = Instant::now() + Duration::from_secs(1);
        let (mut joined, mut current_bytes, mut dropped, mut total_seen) = client.stderr_snapshot();
        while total_seen < 400_000 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
            (joined, current_bytes, dropped, total_seen) = client.stderr_snapshot();
        }
        assert!(
            total_seen >= 400_000,
            "expected large stderr flood, saw {total_seen}"
        );
        assert!(current_bytes <= DEFAULT_STDERR_CAP_BYTES);
        assert!(dropped > 0);
        assert!(!joined.contains("998877665544332211"));
        assert!(!joined.contains("supersecretvalue123"));
        client.shutdown();
    }

    #[test]
    fn permission_denial_and_approval_are_honored() {
        let denied_client = spawn_fake("permission-flow", Box::new(|_| PermissionDecision::Deny));
        denied_client.initialize(Duration::from_secs(3)).unwrap();
        let sid = denied_client
            .new_session(&repo_root(), Duration::from_secs(3))
            .unwrap();
        let denied_res = denied_client
            .prompt(&sid, "run shell", Duration::from_secs(3))
            .unwrap();
        assert_eq!(denied_res["permissionOutcome"], "denied");
        assert_eq!(denied_res["stopReason"], "permission_denied");
        denied_client.shutdown();

        let approved_client = spawn_fake(
            "permission-flow",
            Box::new(|_| PermissionDecision::AllowOnce),
        );
        approved_client.initialize(Duration::from_secs(3)).unwrap();
        let sid2 = approved_client
            .new_session(&repo_root(), Duration::from_secs(3))
            .unwrap();
        let approved_res = approved_client
            .prompt(&sid2, "run shell", Duration::from_secs(3))
            .unwrap();
        assert_eq!(approved_res["permissionOutcome"], "approved");
        assert_eq!(approved_res["stopReason"], "end_turn");
        approved_client.shutdown();
    }

    #[test]
    fn timeout_triggers_error_and_shutdown_kills_process_cleanly() {
        let client = spawn_fake("timeout", Box::new(|_| PermissionDecision::Deny));
        let pid = client.pid();
        client.initialize(Duration::from_secs(3)).unwrap();
        let sid = client
            .new_session(&repo_root(), Duration::from_secs(3))
            .unwrap();
        let err = client
            .prompt(&sid, "hang", Duration::from_millis(200))
            .expect_err("must time out");
        assert_eq!(err.code(), "TIMEOUT");

        client.shutdown();

        #[cfg(unix)]
        {
            thread::sleep(Duration::from_millis(50));
            let alive = unsafe { libc::kill(pid as libc::pid_t, 0) };
            assert_ne!(alive, 0, "fake ACP child PID {pid} survived shutdown");
        }
    }
}
