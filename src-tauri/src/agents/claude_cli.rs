use std::collections::HashSet;
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use uuid::Uuid;

use crate::agents::protocol::{AgentEvent, BoundedStderrBuffer};
use crate::error::AppError;

const DEFAULT_STDERR_CAP_BYTES: usize = 64 * 1024;
const MAX_EVENTS: usize = 1000;

/// Client that supervises per-turn invocations of the unmodified `claude` binary
/// using `-p --output-format stream-json --verbose --include-partial-messages`
/// and normalizes emitted events into `AgentEvent` (`session/update`) records.
pub struct ClaudeCliClient {
    program: PathBuf,
    cwd: PathBuf,
    extra_env: Vec<(String, String)>,
    claude_session_id: String,
    has_started_turn: Mutex<bool>,
    events: Arc<Mutex<Vec<AgentEvent>>>,
    next_seq: Arc<AtomicU64>,
    stderr_buffer: Arc<Mutex<BoundedStderrBuffer>>,
    active_child: Arc<Mutex<Option<ActiveProcess>>>,
    closed: Arc<AtomicBool>,
}

struct ActiveProcess {
    child: Child,
    pid: u32,
}

impl ClaudeCliClient {
    pub fn new(program: &Path, cwd: &Path) -> Result<Self, AppError> {
        Self::new_with_env(program, cwd, Vec::new())
    }

    pub fn new_with_env(
        program: &Path,
        cwd: &Path,
        extra_env: Vec<(String, String)>,
    ) -> Result<Self, AppError> {
        if !cwd.is_dir() {
            return Err(AppError::InvalidPath(format!(
                "Agent working directory is not a directory: {}",
                cwd.display()
            )));
        }
        Ok(Self {
            program: program.to_path_buf(),
            cwd: cwd.to_path_buf(),
            extra_env,
            claude_session_id: Uuid::new_v4().to_string(),
            has_started_turn: Mutex::new(false),
            events: Arc::new(Mutex::new(Vec::new())),
            next_seq: Arc::new(AtomicU64::new(1)),
            stderr_buffer: Arc::new(Mutex::new(BoundedStderrBuffer::new(
                DEFAULT_STDERR_CAP_BYTES,
            ))),
            active_child: Arc::new(Mutex::new(None)),
            closed: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn claude_session_id(&self) -> &str {
        &self.claude_session_id
    }

    pub fn events(&self) -> Vec<AgentEvent> {
        self.events.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn stderr_snapshot(&self) -> (String, usize, usize) {
        self.stderr_buffer
            .lock()
            .map(|g| (g.joined(), g.dropped_lines(), g.total_bytes_seen()))
            .unwrap_or_default()
    }

    pub fn prompt(
        &self,
        text: &str,
        model: Option<&str>,
        effort: Option<&str>,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(AppError::AgentError("Claude session is closed".into()));
        }

        let is_resume = {
            let guard = self
                .has_started_turn
                .lock()
                .map_err(|_| AppError::AgentError("Claude turn lock poisoned".into()))?;
            *guard
        };

        let mut args = vec![
            "-p".to_string(),
            text.to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--verbose".to_string(),
            "--include-partial-messages".to_string(),
            "--permission-mode".to_string(),
            "acceptEdits".to_string(),
        ];
        if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) {
            args.push("--model".to_string());
            args.push(m.to_string());
        }
        if let Some(e) = effort.map(str::trim).filter(|e| !e.is_empty()) {
            args.push("--effort".to_string());
            args.push(e.to_string());
        }
        if is_resume {
            args.push("--resume".to_string());
            args.push(self.claude_session_id.clone());
        } else {
            args.push("--session-id".to_string());
            args.push(self.claude_session_id.clone());
        }

        let mut cmd = Command::new(&self.program);
        cmd.args(&args)
            .current_dir(&self.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_clear();

        for var in ["PATH", "HOME", "TERM", "LANG", "TMPDIR", "USER"] {
            if let Ok(val) = std::env::var(var) {
                cmd.env(var, val);
            }
        }
        for (k, v) in &self.extra_env {
            cmd.env(k, v);
        }

        #[cfg(unix)]
        unsafe {
            cmd.pre_exec(|| {
                libc::setpgid(0, 0);
                Ok(())
            });
        }

        let mut child = cmd.spawn().map_err(|e| {
            AppError::AgentError(format!(
                "Failed to spawn Claude CLI {}: {e}",
                self.program.display()
            ))
        })?;
        let pid = child.id();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::AgentError("Claude CLI stdout missing".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AppError::AgentError("Claude CLI stderr missing".into()))?;

        {
            let mut active = self
                .active_child
                .lock()
                .map_err(|_| AppError::AgentError("Active child lock poisoned".into()))?;
            *active = Some(ActiveProcess { child, pid });
        }

        let stderr_buf = Arc::clone(&self.stderr_buffer);
        let stderr_handle = thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut buf) = stderr_buf.lock() {
                    buf.push_line(&line);
                }
            }
        });

        let events_arc = Arc::clone(&self.events);
        let next_seq = Arc::clone(&self.next_seq);
        let stdout_result = Arc::new(Mutex::new(None::<Value>));
        let stdout_result_ref = Arc::clone(&stdout_result);
        let auth_error = Arc::new(Mutex::new(None::<String>));
        let auth_error_ref = Arc::clone(&auth_error);

        let stdout_handle = thread::spawn(move || {
            let reader = BufReader::new(stdout);
            let mut streamed_msg_ids: HashSet<String> = HashSet::new();
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if val.get("type").and_then(|v| v.as_str()) == Some("result") {
                    if val.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
                        let msg = val
                            .get("result")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Claude CLI error")
                            .to_string();
                        if let Ok(mut err_guard) = auth_error_ref.lock() {
                            *err_guard = Some(msg);
                        }
                    }
                    if let Ok(mut res_guard) = stdout_result_ref.lock() {
                        *res_guard = Some(val.clone());
                    }
                }
                if let Some(usage_ev) = extract_claude_usage_event(&val) {
                    push_event(
                        &events_arc,
                        &next_seq,
                        AgentEvent {
                            sequence: 0,
                            method: "claude/usage".to_string(),
                            payload: usage_ev,
                        },
                    );
                }
                for update in normalize_claude_event(&val, &mut streamed_msg_ids) {
                    push_event(
                        &events_arc,
                        &next_seq,
                        AgentEvent {
                            sequence: 0,
                            method: "session/update".to_string(),
                            payload: json!({ "update": update }),
                        },
                    );
                }
            }
        });

        let deadline = Instant::now() + timeout;
        let exit_status = loop {
            if self.closed.load(Ordering::SeqCst) {
                self.terminate_active_child();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(AppError::AgentError("Claude session was closed".into()));
            }
            let try_status = {
                let mut active = self
                    .active_child
                    .lock()
                    .map_err(|_| AppError::AgentError("Active child lock poisoned".into()))?;
                if let Some(proc_entry) = active.as_mut() {
                    proc_entry
                        .child
                        .try_wait()
                        .map_err(|e| AppError::AgentError(format!("Claude wait failed: {e}")))?
                } else {
                    break None;
                }
            };
            if let Some(status) = try_status {
                if let Ok(mut active) = self.active_child.lock() {
                    *active = None;
                }
                break Some(status);
            }
            if Instant::now() >= deadline {
                self.terminate_active_child();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(AppError::AgentError(
                    "Claude CLI prompt timed out".to_string(),
                ));
            }
            thread::sleep(Duration::from_millis(50));
        };

        let _ = stdout_handle.join();
        let _ = stderr_handle.join();

        if let Some(err_msg) = auth_error.lock().ok().and_then(|g| g.clone()) {
            return Err(AppError::AgentError(err_msg));
        }

        if let Some(status) = exit_status {
            if !status.success() {
                let (stderr_preview, _, _) = self.stderr_snapshot();
                let detail = if stderr_preview.trim().is_empty() {
                    format!("Claude CLI exited with status {status}")
                } else {
                    stderr_preview
                };
                return Err(AppError::AgentError(detail));
            }
        }

        if let Ok(mut guard) = self.has_started_turn.lock() {
            *guard = true;
        }

        let result = stdout_result
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| json!({ "status": "completed" }));
        Ok(result)
    }

    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.terminate_active_child();
    }

    fn terminate_active_child(&self) {
        let taken = self.active_child.lock().ok().and_then(|mut g| g.take());
        if let Some(mut proc_entry) = taken {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(proc_entry.pid as libc::pid_t), libc::SIGTERM);
            }
            #[cfg(not(unix))]
            let _ = proc_entry.child.kill();

            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                match proc_entry.child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(25));
                    }
                    _ => break,
                }
            }
            #[cfg(unix)]
            unsafe {
                libc::kill(-(proc_entry.pid as libc::pid_t), libc::SIGKILL);
            }
            let _ = proc_entry.child.kill();
            let _ = proc_entry.child.wait();
        }
    }
}

fn extract_claude_usage_event(val: &Value) -> Option<Value> {
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "system" if val.get("subtype").and_then(|v| v.as_str()) == Some("init") => Some(json!({
            "kind": "init",
            "model": val.get("model"),
            "version": val.get("claude_code_version"),
            "slashCommands": val.get("slash_commands"),
        })),
        "assistant" => {
            let msg = val.get("message")?;
            let usage = msg.get("usage")?;
            Some(json!({
                "kind": "turn",
                "model": msg.get("model"),
                "usage": usage,
            }))
        }
        "rate_limit_event" => Some(json!({
            "kind": "rate_limit",
            "rateLimit": val.get("rate_limit_info"),
        })),
        "result" => Some(json!({
            "kind": "result",
            "usage": val.get("usage"),
            "modelUsage": val.get("modelUsage"),
            "totalCostUsd": val.get("total_cost_usd"),
            "numTurns": val.get("num_turns"),
            "durationMs": val.get("duration_ms"),
        })),
        _ => None,
    }
}

fn push_event(events: &Arc<Mutex<Vec<AgentEvent>>>, next_seq: &Arc<AtomicU64>, mut ev: AgentEvent) {
    let seq = next_seq.fetch_add(1, Ordering::SeqCst);
    ev.sequence = seq;
    if let Ok(mut guard) = events.lock() {
        if guard.len() >= MAX_EVENTS {
            guard.remove(0);
        }
        guard.push(ev);
    }
}

fn normalize_claude_event(val: &Value, streamed_msg_ids: &mut HashSet<String>) -> Vec<Value> {
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "stream_event" => {
            let api_msg_id = val
                .get("api_message_id")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let Some(ev) = val.get("event") else {
                return Vec::new();
            };
            let ev_type = ev.get("type").and_then(|v| v.as_str()).unwrap_or("");
            match ev_type {
                "content_block_delta" => {
                    let Some(delta) = ev.get("delta") else {
                        return Vec::new();
                    };
                    let delta_type = delta.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if delta_type == "text_delta" {
                        if let Some(text) = delta.get("text").and_then(|v| v.as_str()) {
                            if let Some(id) = api_msg_id {
                                streamed_msg_ids.insert(id);
                            }
                            return vec![json!({
                                "sessionUpdate": "agent_message_chunk",
                                "content": { "type": "text", "text": text }
                            })];
                        }
                    } else if delta_type == "thinking_delta" {
                        if let Some(thinking) = delta.get("thinking").and_then(|v| v.as_str()) {
                            return vec![json!({
                                "sessionUpdate": "agent_thought_chunk",
                                "content": { "type": "text", "text": thinking }
                            })];
                        }
                    }
                    Vec::new()
                }
                "content_block_start" => {
                    let Some(block) = ev.get("content_block") else {
                        return Vec::new();
                    };
                    if block.get("type").and_then(|v| v.as_str()) == Some("tool_use") {
                        let id = block
                            .get("id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool-call");
                        let name = block.get("name").and_then(|v| v.as_str()).unwrap_or("tool");
                        return vec![json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": id,
                            "title": name,
                            "status": "in_progress"
                        })];
                    }
                    Vec::new()
                }
                _ => Vec::new(),
            }
        }
        "assistant" => {
            let Some(msg) = val.get("message") else {
                return Vec::new();
            };
            let msg_id = msg
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let already_streamed = !msg_id.is_empty() && streamed_msg_ids.contains(&msg_id);
            let mut out = Vec::new();
            if let Some(blocks) = msg.get("content").and_then(|v| v.as_array()) {
                for block in blocks {
                    match block.get("type").and_then(|v| v.as_str()).unwrap_or("") {
                        "text" if !already_streamed => {
                            if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                                out.push(json!({
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": text }
                                }));
                            }
                        }
                        "tool_use" => {
                            let id = block
                                .get("id")
                                .and_then(|v| v.as_str())
                                .unwrap_or("tool-call");
                            let name = block.get("name").and_then(|v| v.as_str()).unwrap_or("tool");
                            out.push(json!({
                                "sessionUpdate": "tool_call",
                                "toolCallId": id,
                                "title": name,
                                "status": "in_progress"
                            }));
                        }
                        _ => {}
                    }
                }
            }
            out
        }
        "user" => {
            let mut out = Vec::new();
            if let Some(blocks) = val
                .get("message")
                .and_then(|m| m.get("content"))
                .and_then(|v| v.as_array())
            {
                for block in blocks {
                    if block.get("type").and_then(|v| v.as_str()) == Some("tool_result") {
                        let id = block
                            .get("tool_use_id")
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool-call");
                        let is_err = block
                            .get("is_error")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                        out.push(json!({
                            "sessionUpdate": "tool_call_update",
                            "toolCallId": id,
                            "status": if is_err { "failed" } else { "completed" }
                        }));
                    }
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_stream_deltas_without_duplicating_final_assistant_message() {
        let mut streamed = HashSet::new();
        let delta_line: Value = serde_json::from_str(
            r#"{"type":"stream_event","api_message_id":"msg_1","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello"}}}"#,
        )
        .unwrap();
        let updates = normalize_claude_event(&delta_line, &mut streamed);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["sessionUpdate"], "agent_message_chunk");
        assert_eq!(updates[0]["content"]["text"], "Hello");

        let final_assistant: Value = serde_json::from_str(
            r#"{"type":"assistant","message":{"id":"msg_1","content":[{"type":"text","text":"Hello"}]}}"#,
        )
        .unwrap();
        let dup_check = normalize_claude_event(&final_assistant, &mut streamed);
        assert!(dup_check.is_empty());
    }

    #[test]
    fn normalizes_tool_use_and_tool_result_events() {
        let mut streamed = HashSet::new();
        let tool_start: Value = serde_json::from_str(
            r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"tu_1","name":"Read"}}}"#,
        )
        .unwrap();
        let updates = normalize_claude_event(&tool_start, &mut streamed);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["sessionUpdate"], "tool_call");
        assert_eq!(updates[0]["title"], "Read");
        assert_eq!(updates[0]["status"], "in_progress");

        let tool_done: Value = serde_json::from_str(
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu_1","is_error":false}]}}"#,
        )
        .unwrap();
        let done_updates = normalize_claude_event(&tool_done, &mut streamed);
        assert_eq!(done_updates.len(), 1);
        assert_eq!(done_updates[0]["sessionUpdate"], "tool_call_update");
        assert_eq!(done_updates[0]["status"], "completed");
    }
}
