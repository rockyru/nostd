use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::agents::prompt_input::PromptAttachment;
use crate::agents::protocol::{
    AgentEvent, BoundedStderrBuffer, PermissionDecision, PermissionRequest,
};
use crate::error::AppError;

const DEFAULT_STDERR_CAP_BYTES: usize = 64 * 1024;
pub(crate) const MAX_EVENTS: usize = 800;
const MAX_EVENT_STRING_BYTES: usize = 64 * 1024;
const MAX_COALESCED_CHUNK_BYTES: usize = 256 * 1024;
/// Marker event emitted when a conversation turn compacts context without visible assistant output.
pub const CONTEXT_COMPACT_METHOD: &str = "nostd/context-compact";

pub(crate) fn is_compact_command(text: &str) -> bool {
    text.split_whitespace()
        .next()
        .is_some_and(|cmd| cmd.eq_ignore_ascii_case("/compact"))
}

pub(crate) fn format_compact_tokens(count: u64) -> String {
    if count >= 1_000_000 {
        if count.is_multiple_of(1_000_000) {
            format!("{}M", count / 1_000_000)
        } else {
            format!("{:.1}M", count as f64 / 1_000_000.0)
        }
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

pub(crate) fn format_compact_notice(
    pre_tokens: Option<u64>,
    summary_tokens: Option<u64>,
    auto: bool,
) -> String {
    let prefix = if auto {
        "Context auto-compacted"
    } else {
        "Conversation compacted"
    };
    match (pre_tokens, summary_tokens) {
        (Some(pre), Some(sum)) if pre > 0 && sum > 0 => format!(
            "{prefix} · {} tokens summarized to {}",
            format_compact_tokens(pre),
            format_compact_tokens(sum)
        ),
        (Some(pre), _) if pre > 0 => {
            format!(
                "{prefix} · {} tokens before compaction",
                format_compact_tokens(pre)
            )
        }
        _ => prefix.to_string(),
    }
}

fn update_has_non_empty_text(update: &Value) -> bool {
    if let Some(content) = update.get("content") {
        if let Some(s) = content.as_str() {
            return !s.trim().is_empty();
        }
        if let Some(s) = content.get("text").and_then(|t| t.as_str()) {
            return !s.trim().is_empty();
        }
        if let Some(parts) = content.as_array() {
            return parts.iter().any(|part| {
                part.as_str().is_some_and(|s| !s.trim().is_empty())
                    || part
                        .get("text")
                        .and_then(|t| t.as_str())
                        .is_some_and(|s| !s.trim().is_empty())
            });
        }
        return false;
    }
    update
        .get("text")
        .and_then(|t| t.as_str())
        .is_some_and(|s| !s.trim().is_empty())
}

fn event_has_visible_output(ev: &AgentEvent) -> bool {
    if ev.method == CONTEXT_COMPACT_METHOD || ev.method == "nostd/context-reset" {
        return true;
    }
    if ev.method != "session/update" {
        return false;
    }
    let update = ev.payload.get("update").unwrap_or(&ev.payload);
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("type"))
        .or_else(|| update.get("kind"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if matches!(
        kind,
        "agent_message_chunk" | "agent_message" | "assistant_message"
    ) {
        return update_has_non_empty_text(update);
    }
    matches!(kind, "tool_call" | "tool_call_update")
}

pub type PermissionCallback =
    Box<dyn FnMut(&PermissionRequest) -> PermissionDecision + Send + 'static>;

fn elapsed_ms(epoch: Instant) -> u64 {
    epoch.elapsed().as_millis() as u64
}

struct ApprovalWaitGuard<'a> {
    counter: &'a AtomicU64,
    last_activity_ms: &'a AtomicU64,
    epoch: Instant,
}

impl Drop for ApprovalWaitGuard<'_> {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
        self.last_activity_ms
            .store(elapsed_ms(self.epoch), Ordering::SeqCst);
    }
}

fn extract_coalesceable_chunk(payload: &Value) -> Option<(&str, &str)> {
    let update = payload.get("update").unwrap_or(payload);
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("type"))
        .or_else(|| update.get("kind"))
        .and_then(|v| v.as_str())?;
    if kind != "agent_message_chunk" && kind != "agent_thought_chunk" {
        return None;
    }
    if let Some(content) = update.get("content") {
        if let Some(s) = content.as_str() {
            return Some((kind, s));
        }
        if let Some(s) = content.get("text").and_then(|t| t.as_str()) {
            return Some((kind, s));
        }
        return None;
    }
    update
        .get("text")
        .and_then(|t| t.as_str())
        .map(|s| (kind, s))
}

fn write_coalesced_text(payload: &mut Value, combined: String) {
    if let Some(upd) = payload.get_mut("update").and_then(|u| u.as_object_mut()) {
        if upd.contains_key("content") {
            upd.insert(
                "content".into(),
                json!({ "type": "text", "text": combined }),
            );
        } else {
            upd.insert("text".into(), Value::String(combined));
        }
        return;
    }
    if let Some(obj) = payload.as_object_mut() {
        if obj.contains_key("content") {
            obj.insert(
                "content".into(),
                json!({ "type": "text", "text": combined }),
            );
        } else {
            obj.insert("text".into(), Value::String(combined));
        }
    }
}

fn cap_payload_strings(value: &mut Value, max_bytes: usize) {
    match value {
        Value::String(s) => {
            if s.len() > max_bytes {
                let mut end = max_bytes;
                while end > 0 && !s.is_char_boundary(end) {
                    end -= 1;
                }
                s.truncate(end);
                s.push_str("\n...[truncated for memory budget]");
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                cap_payload_strings(item, max_bytes);
            }
        }
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if k == "data" {
                    continue;
                }
                cap_payload_strings(v, max_bytes);
            }
        }
        _ => {}
    }
}

pub(crate) fn push_coalesced_event(
    events: &Mutex<Vec<AgentEvent>>,
    event_seq: &AtomicU64,
    min_coalesce_seq: u64,
    method: &str,
    mut payload: Value,
    max_events: usize,
) {
    cap_payload_strings(&mut payload, MAX_EVENT_STRING_BYTES);
    let Ok(mut guard) = events.lock() else {
        return;
    };

    if method == "session/update" {
        if let Some((in_kind, in_text)) = extract_coalesceable_chunk(&payload) {
            let merged = guard.last().and_then(|last| {
                if last.method != "session/update" || last.sequence < min_coalesce_seq {
                    return None;
                }
                let (last_kind, last_text) = extract_coalesceable_chunk(&last.payload)?;
                if last_kind != in_kind
                    || last_text.len().saturating_add(in_text.len()) > MAX_COALESCED_CHUNK_BYTES
                {
                    return None;
                }
                let mut combined = String::with_capacity(last_text.len() + in_text.len());
                combined.push_str(last_text);
                combined.push_str(in_text);
                Some(combined)
            });

            if let Some(combined) = merged {
                if let Some(last) = guard.last_mut() {
                    write_coalesced_text(&mut last.payload, combined);
                }
                return;
            }
        }
    }

    let seq = event_seq.fetch_add(1, Ordering::SeqCst);
    if guard.len() >= max_events {
        if let Some(idx) = guard.iter().position(|e| e.method != "acp/models") {
            guard.remove(idx);
        } else {
            guard.remove(0);
        }
    }
    guard.push(AgentEvent {
        sequence: seq,
        method: method.to_string(),
        payload,
    });
}

struct SuppressUpdatesGuard<'a>(&'a AtomicBool);

impl Drop for SuppressUpdatesGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub struct AcpClient {
    child: Arc<Mutex<Option<Child>>>,
    pid: u32,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    next_id: AtomicU64,
    event_seq: Arc<AtomicU64>,
    coalesce_floor_seq: Arc<AtomicU64>,
    suppress_updates: Arc<AtomicBool>,
    epoch: Instant,
    last_activity_ms: Arc<AtomicU64>,
    pending_approvals_count: Arc<AtomicU64>,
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

        let epoch = Instant::now();
        let stdin_arc = Arc::new(Mutex::new(Some(stdin)));
        let event_seq = Arc::new(AtomicU64::new(1));
        let coalesce_floor_seq = Arc::new(AtomicU64::new(0));
        let suppress_updates = Arc::new(AtomicBool::new(false));
        let last_activity_ms = Arc::new(AtomicU64::new(0));
        let pending_approvals_count = Arc::new(AtomicU64::new(0));
        let pending = Arc::new(Mutex::new(HashMap::<u64, mpsc::Sender<Value>>::new()));
        let events = Arc::new(Mutex::new(Vec::<AgentEvent>::new()));
        let malformed_lines = Arc::new(AtomicU64::new(0));
        let stderr_buffer = Arc::new(Mutex::new(BoundedStderrBuffer::new(
            DEFAULT_STDERR_CAP_BYTES,
        )));
        let perm_arc = Arc::new(Mutex::new(permission_handler));

        let pending_stdout = Arc::clone(&pending);
        let events_stdout = Arc::clone(&events);
        let event_seq_stdout = Arc::clone(&event_seq);
        let coalesce_floor_stdout = Arc::clone(&coalesce_floor_seq);
        let suppress_updates_stdout = Arc::clone(&suppress_updates);
        let last_activity_stdout = Arc::clone(&last_activity_ms);
        let approvals_stdout = Arc::clone(&pending_approvals_count);
        let malformed_stdout = Arc::clone(&malformed_lines);
        let perm_stdout = Arc::clone(&perm_arc);
        let stdin_for_reply = Arc::clone(&stdin_arc);

        let stdout_thread = thread::Builder::new()
            .name("nostd-acp-stdout".into())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            last_activity_stdout.store(elapsed_ms(epoch), Ordering::SeqCst);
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
                                    let decision = {
                                        approvals_stdout.fetch_add(1, Ordering::SeqCst);
                                        let _wait_guard = ApprovalWaitGuard {
                                            counter: &approvals_stdout,
                                            last_activity_ms: &last_activity_stdout,
                                            epoch,
                                        };
                                        perm_stdout
                                            .lock()
                                            .map(|mut cb| cb(&req))
                                            .unwrap_or(PermissionDecision::Deny)
                                    };
                                    let options = params
                                        .and_then(|p| p.get("options"))
                                        .and_then(|o| o.as_array());
                                    let outcome_val = if let Some(opts) = options {
                                        let pick_exact = |exact: &str| {
                                            opts.iter()
                                                .find(|o| {
                                                    o.get("kind")
                                                        .and_then(|k| k.as_str())
                                                        == Some(exact)
                                                })
                                                .and_then(|o| o.get("optionId"))
                                                .and_then(|id| id.as_str())
                                        };
                                        let pick_prefix = |prefix: &str| {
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
                                            PermissionDecision::AllowAlways => {
                                                let id = pick_exact("allow_always")
                                                    .or_else(|| pick_prefix("allow"))
                                                    .or_else(|| {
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
                                            PermissionDecision::AllowOnce => {
                                                let id = pick_exact("allow_once")
                                                    .or_else(|| pick_prefix("allow"))
                                                    .or_else(|| {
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
                                                let id = pick_exact("reject_once")
                                                    .or_else(|| pick_prefix("reject"));
                                                if let Some(opt_id) = id {
                                                    json!({ "outcome": "selected", "optionId": opt_id })
                                                } else {
                                                    json!({ "outcome": "cancelled" })
                                                }
                                            }
                                        }
                                    } else {
                                        match decision {
                                            PermissionDecision::AllowOnce
                                            | PermissionDecision::AllowAlways => json!("approved"),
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
                                if !suppress_updates_stdout.load(Ordering::SeqCst) {
                                    let min_seq = coalesce_floor_stdout.load(Ordering::SeqCst);
                                    push_coalesced_event(
                                        &events_stdout,
                                        &event_seq_stdout,
                                        min_seq,
                                        method_name,
                                        val.get("params").cloned().unwrap_or(Value::Null),
                                        MAX_EVENTS,
                                    );
                                }
                            }
                        }
                    }
                }
                if let Ok(mut map) = pending_stdout.lock() {
                    map.clear();
                }
            })
            .map_err(|e| AppError::AgentError(format!("Failed to spawn ACP stdout reader: {e}")))?;

        let stderr_ref = Arc::clone(&stderr_buffer);
        let last_activity_stderr = Arc::clone(&last_activity_ms);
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
                            last_activity_stderr.store(elapsed_ms(epoch), Ordering::SeqCst);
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
            event_seq,
            coalesce_floor_seq,
            suppress_updates,
            epoch,
            last_activity_ms,
            pending_approvals_count,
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

    fn send_rpc_request(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(u64, mpsc::Receiver<Value>), AppError> {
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

        self.last_activity_ms
            .store(elapsed_ms(self.epoch), Ordering::SeqCst);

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

        Ok((id, rx))
    }

    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let (id, rx) = self.send_rpc_request(method, params)?;
        match rx.recv_timeout(timeout) {
            Ok(resp) => {
                if let Some(err) = resp.get("error") {
                    return Err(AppError::AgentError(format!("{method} failed: {err}")));
                }
                Ok(resp.get("result").cloned().unwrap_or(Value::Null))
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                Err(AppError::AgentError(format!(
                    "ACP agent exited before completing '{method}'"
                )))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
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

    pub fn request_with_idle_timeout(
        &self,
        method: &str,
        params: Value,
        idle_timeout: Duration,
    ) -> Result<Value, AppError> {
        let (id, rx) = self.send_rpc_request(method, params)?;
        let idle_ms = idle_timeout.as_millis().max(1) as u64;

        loop {
            if self.pending_approvals_count.load(Ordering::SeqCst) > 0 {
                self.last_activity_ms
                    .store(elapsed_ms(self.epoch), Ordering::SeqCst);
            }
            let now = elapsed_ms(self.epoch);
            let last = self.last_activity_ms.load(Ordering::SeqCst);
            let silent_ms = now.saturating_sub(last);
            if silent_ms >= idle_ms {
                if let Ok(mut map) = self.pending.lock() {
                    map.remove(&id);
                }
                return Err(AppError::Timeout(format!(
                    "ACP request '{method}' timed out after {} ms of inactivity",
                    idle_timeout.as_millis()
                )));
            }

            let wait_ms = (idle_ms - silent_ms).clamp(1, 100);
            match rx.recv_timeout(Duration::from_millis(wait_ms)) {
                Ok(resp) => {
                    if let Some(err) = resp.get("error") {
                        return Err(AppError::AgentError(format!("{method} failed: {err}")));
                    }
                    return Ok(resp.get("result").cloned().unwrap_or(Value::Null));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Ok(mut map) = self.pending.lock() {
                        map.remove(&id);
                    }
                    return Err(AppError::AgentError(format!(
                        "ACP agent exited before completing '{method}'"
                    )));
                }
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
            push_coalesced_event(
                &self.events,
                &self.event_seq,
                u64::MAX,
                "acp/models",
                models.clone(),
                MAX_EVENTS,
            );
        }
        res.get("sessionId")
            .and_then(|s| s.as_str())
            .map(ToString::to_string)
            .ok_or_else(|| AppError::AgentError("Missing sessionId in session/new result".into()))
    }

    /// Reopens a previous agent session (requires the agent's `loadSession`
    /// capability). The agent replays the conversation as `session/update`
    /// notifications before responding; those replayed events are discarded
    /// because the transcript is restored from our own saved copy.
    pub fn load_session(
        &self,
        session_id: &str,
        cwd: &Path,
        timeout: Duration,
    ) -> Result<(), AppError> {
        self.suppress_updates.store(true, Ordering::SeqCst);
        let _suppress_guard = SuppressUpdatesGuard(&self.suppress_updates);
        let replay_floor = self.event_seq.load(Ordering::SeqCst);
        let res = self.request(
            "session/load",
            json!({ "sessionId": session_id, "cwd": cwd.to_string_lossy(), "mcpServers": [] }),
            timeout,
        );
        if let Ok(mut guard) = self.events.lock() {
            guard.retain(|e| e.sequence < replay_floor || e.method == "acp/models");
        }
        let res = res?;
        if let Some(models) = res.get("models") {
            push_coalesced_event(
                &self.events,
                &self.event_seq,
                u64::MAX,
                "acp/models",
                models.clone(),
                MAX_EVENTS,
            );
        }
        Ok(())
    }

    /// Prepends a saved transcript ahead of any live events and continues
    /// numbering after it, so restored and new events stay ordered.
    pub fn seed_events(&self, prior: Vec<AgentEvent>) {
        if prior.is_empty() {
            return;
        }
        let Ok(mut guard) = self.events.lock() else {
            return;
        };
        let mut next = prior.iter().map(|e| e.sequence).max().unwrap_or(0) + 1;
        let live: Vec<AgentEvent> = guard.drain(..).collect();
        let mut merged = prior;
        for mut ev in live {
            ev.sequence = next;
            next += 1;
            merged.push(ev);
        }
        if merged.len() > MAX_EVENTS {
            let excess = merged.len() - MAX_EVENTS;
            merged.drain(..excess);
        }
        *guard = merged;
        // Held under the events lock, like push_coalesced_event's fetch_add.
        self.event_seq.store(next, Ordering::SeqCst);
        self.coalesce_floor_seq.store(next, Ordering::SeqCst);
    }

    /// Appends a client-side marker event (e.g. a context reset notice).
    pub fn push_local_event(&self, method: &str, payload: Value) {
        push_coalesced_event(
            &self.events,
            &self.event_seq,
            u64::MAX,
            method,
            payload,
            MAX_EVENTS,
        );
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
        idle_timeout: Duration,
    ) -> Result<Value, AppError> {
        self.prompt_with_attachments(session_id, text, &[], idle_timeout)
    }

    pub fn prompt_with_attachments(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[PromptAttachment],
        idle_timeout: Duration,
    ) -> Result<Value, AppError> {
        let turn_start_seq = self.event_seq.load(Ordering::SeqCst);
        self.coalesce_floor_seq
            .store(turn_start_seq, Ordering::SeqCst);
        let mut blocks = vec![json!({ "type": "text", "text": text })];
        for att in attachments {
            blocks.push(if att.is_image() {
                json!({
                    "type": "image",
                    "mimeType": att.mime_type,
                    "data": att.data,
                })
            } else {
                // ACP embedded resource (requires the agent's embeddedContext capability).
                json!({
                    "type": "resource",
                    "resource": {
                        "uri": format!("attachment:///{}", att.name),
                        "mimeType": att.mime_type,
                        "blob": att.data,
                    }
                })
            });
        }
        let res = self.request_with_idle_timeout(
            "session/prompt",
            json!({
                "sessionId": session_id,
                "prompt": blocks
            }),
            idle_timeout,
        )?;
        if res.get("usage").is_some() {
            push_coalesced_event(
                &self.events,
                &self.event_seq,
                u64::MAX,
                "acp/usage",
                res.clone(),
                MAX_EVENTS,
            );
        }
        if is_compact_command(text) {
            let has_visible = self
                .events
                .lock()
                .map(|guard| {
                    guard
                        .iter()
                        .any(|ev| ev.sequence >= turn_start_seq && event_has_visible_output(ev))
                })
                .unwrap_or(false);
            if !has_visible {
                let payload = if res.get("stopReason").and_then(|v| v.as_str()) == Some("cancelled")
                {
                    json!({
                        "trigger": "manual",
                        "cancelled": true,
                        "message": "Compaction cancelled."
                    })
                } else {
                    let pre_tokens = res
                        .get("usage")
                        .and_then(|u| u.get("inputTokens"))
                        .and_then(|v| v.as_u64())
                        .filter(|&n| n > 0);
                    let summary_tokens = res
                        .get("usage")
                        .and_then(|u| u.get("outputTokens"))
                        .and_then(|v| v.as_u64())
                        .filter(|&n| n > 0);
                    json!({
                        "trigger": "manual",
                        "preTokens": pre_tokens,
                        "summaryTokens": summary_tokens,
                        "message": format_compact_notice(pre_tokens, summary_tokens, false),
                    })
                };
                self.push_local_event(CONTEXT_COMPACT_METHOD, payload);
            }
        }
        Ok(res)
    }

    /// Asks the agent to stop the running prompt (ACP `session/cancel`
    /// notification). The pending `session/prompt` then returns with
    /// `stopReason: "cancelled"`.
    pub fn cancel(&self, session_id: &str) -> Result<(), AppError> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": { "sessionId": session_id }
        });
        let mut guard = self
            .stdin
            .lock()
            .map_err(|_| AppError::AgentError("ACP stdin lock poisoned".into()))?;
        let writer = guard
            .as_mut()
            .ok_or_else(|| AppError::AgentError("Agent stdin closed".into()))?;
        writeln!(writer, "{payload}")
            .and_then(|_| writer.flush())
            .map_err(|e| AppError::AgentError(format!("Failed writing session/cancel: {e}")))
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

    #[test]
    fn streaming_activity_and_permission_waits_extend_idle_timeout_and_coalesce_chunks() {
        let stream_client = spawn_fake(
            "streaming-keepalive",
            Box::new(|_| PermissionDecision::Deny),
        );
        stream_client.initialize(Duration::from_secs(3)).unwrap();
        let sid = stream_client
            .new_session(&repo_root(), Duration::from_secs(3))
            .unwrap();
        // Total turn takes ~300ms (5 chunks * 60ms), which exceeds the 180ms idle timeout,
        // proving ongoing streaming resets the inactivity timer and coalesces chunks.
        let res = stream_client
            .prompt(&sid, "stream", Duration::from_millis(180))
            .expect("streaming keepalive must not hit idle timeout");
        assert_eq!(res["stopReason"], "end_turn");
        let evs = stream_client.events();
        assert_eq!(evs.len(), 1);
        assert_eq!(
            evs[0].payload["update"]["content"]["text"],
            "chunk-1 chunk-2 chunk-3 chunk-4 chunk-5 "
        );
        stream_client.shutdown();

        // Slow human approval wait (260ms) with a 150ms idle timeout must not time out.
        let slow_perm_client = spawn_fake(
            "permission-flow",
            Box::new(|_| {
                thread::sleep(Duration::from_millis(260));
                PermissionDecision::AllowOnce
            }),
        );
        slow_perm_client.initialize(Duration::from_secs(3)).unwrap();
        let sid2 = slow_perm_client
            .new_session(&repo_root(), Duration::from_secs(3))
            .unwrap();
        let approved = slow_perm_client
            .prompt(&sid2, "run shell", Duration::from_millis(150))
            .expect("permission wait must pause idle timeout");
        assert_eq!(approved["permissionOutcome"], "approved");
        slow_perm_client.shutdown();
    }

    #[test]
    fn push_coalesced_respects_turn_floor_and_evicts_without_dropping_models() {
        let events = Mutex::new(Vec::new());
        let seq = AtomicU64::new(1);

        push_coalesced_event(
            &events,
            &seq,
            u64::MAX,
            "acp/models",
            json!({ "availableModels": [{ "modelId": "m1" }] }),
            4,
        );

        let turn1_floor = seq.load(Ordering::SeqCst);
        for i in 0..1500 {
            push_coalesced_event(
                &events,
                &seq,
                turn1_floor,
                "session/update",
                json!({
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": format!("{i},") }
                    }
                }),
                4,
            );
        }
        assert_eq!(events.lock().unwrap().len(), 2);

        // Turn 2 floor prevents merging into Turn 1's message chunk
        let turn2_floor = seq.load(Ordering::SeqCst);
        for step in ["a", "b", "c", "d"] {
            push_coalesced_event(
                &events,
                &seq,
                turn2_floor,
                "session/update",
                json!({ "update": { "sessionUpdate": "tool_call", "toolCallId": step } }),
                4,
            );
        }

        let snapshot = events.lock().unwrap().clone();
        assert_eq!(snapshot.len(), 4);
        assert_eq!(snapshot[0].method, "acp/models");
        assert_eq!(
            snapshot.last().unwrap().payload["update"]["toolCallId"],
            "d"
        );
    }

    #[test]
    fn compact_command_detection_and_notice_formatting() {
        assert!(is_compact_command("/compact"));
        assert!(is_compact_command("  /COMPACT focus on errors"));
        assert!(!is_compact_command("/compactor"));
        assert!(!is_compact_command("please /compact"));

        assert_eq!(
            format_compact_notice(Some(408_636), Some(3_617), false),
            "Conversation compacted · 408.6k tokens summarized to 3.6k"
        );
        assert_eq!(
            format_compact_notice(Some(120_000), None, true),
            "Context auto-compacted · 120.0k tokens before compaction"
        );
        assert_eq!(
            format_compact_notice(None, None, false),
            "Conversation compacted"
        );
    }

    #[test]
    fn silent_acp_compact_emits_compact_notice_without_duplicating_visible_replies() {
        let silent_client = spawn_fake("silent-compact", Box::new(|_| PermissionDecision::Deny));
        silent_client.initialize(Duration::from_secs(3)).unwrap();
        let sid = silent_client
            .new_session(&repo_root(), Duration::from_secs(3))
            .unwrap();
        silent_client
            .prompt(&sid, "/compact", Duration::from_secs(3))
            .expect("silent compact succeeds");
        let events = silent_client.events();
        let compact_ev = events
            .iter()
            .find(|e| e.method == CONTEXT_COMPACT_METHOD)
            .expect("expected nostd/context-compact event");
        assert_eq!(
            compact_ev.payload["message"],
            "Conversation compacted · 120.0k tokens summarized to 3.2k"
        );
        silent_client.shutdown();

        // When the agent already emits an agent_message_chunk, do not duplicate with a synthetic notice.
        let verbose_client = spawn_fake("normal", Box::new(|_| PermissionDecision::Deny));
        verbose_client.initialize(Duration::from_secs(3)).unwrap();
        let sid2 = verbose_client
            .new_session(&repo_root(), Duration::from_secs(3))
            .unwrap();
        verbose_client
            .prompt(&sid2, "/compact", Duration::from_secs(3))
            .expect("normal compact succeeds");
        assert!(verbose_client
            .events()
            .iter()
            .all(|e| e.method != CONTEXT_COMPACT_METHOD));
        verbose_client.shutdown();
    }

    #[test]
    fn load_session_replay_flood_does_not_evict_seeded_history() {
        let client = spawn_fake("load-session-flood", Box::new(|_| PermissionDecision::Deny));
        let seeded = vec![
            AgentEvent {
                sequence: 1,
                method: "session/update".into(),
                payload: json!({
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": "saved-reply-1" }
                    }
                }),
            },
            AgentEvent {
                sequence: 2,
                method: "acp/usage".into(),
                payload: json!({ "usage": { "totalTokens": 500 } }),
            },
        ];
        client.seed_events(seeded);
        client.initialize(Duration::from_secs(3)).unwrap();
        client
            .load_session("saved-remote-flood", &repo_root(), Duration::from_secs(5))
            .expect("load_session succeeds");
        let events = client.events();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].payload["update"]["content"]["text"],
            "saved-reply-1"
        );
        assert_eq!(events[1].method, "acp/usage");
        client.shutdown();
    }
}
