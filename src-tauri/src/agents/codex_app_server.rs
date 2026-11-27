//! Chat client for the official `codex app-server` (JSON-RPC over stdio).
//!
//! Auth stays inside Codex: the user signs in with the official CLI (ChatGPT
//! sign-in) and nostd never reads `CODEX_HOME` or any token. A session refuses
//! to run when Codex is signed out or signed in with an API key, so plan usage
//! can never silently fall back to metered API billing (provider ledger §5).
//!
//! Codex notifications are normalized into ACP-style `session/update` events so
//! the existing chat timeline renders them unchanged.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::agents::acp::{push_coalesced_event, PermissionCallback, MAX_EVENTS};
use crate::agents::prompt_input::PromptAttachment;
use crate::agents::protocol::{
    AgentEvent, ApprovalMode, BoundedStderrBuffer, PermissionDecision, PermissionRequest,
};
use crate::error::AppError;

const DEFAULT_STDERR_CAP_BYTES: usize = 64 * 1024;
const CLIENT_NAME: &str = "nostd";

/// Context-window usage for the thread (`{ tokenUsage }`), for the usage panel.
pub const CODEX_USAGE_METHOD: &str = "codex/usage";
/// Plan rate-limit windows (`{ rateLimits }`), for the usage panel.
pub const CODEX_RATE_LIMITS_METHOD: &str = "codex/rateLimits";

/// Models Codex offers this account (`{ models: [...] }`), for the model picker.
pub const CODEX_MODELS_METHOD: &str = "codex/models";

/// `turn/start` params. A model or effort override applies to this turn and
/// the following ones, so it is sent every turn to follow the picker.
fn turn_start_params(
    thread_id: &str,
    input: Vec<Value>,
    model: Option<&str>,
    effort: Option<&str>,
    mode: ApprovalMode,
) -> Value {
    let mut params = json!({
        "threadId": thread_id,
        "input": input,
        "approvalPolicy": approval_policy(mode),
    });
    if let Some(m) = model.filter(|m| !m.is_empty() && *m != "default") {
        params["model"] = json!(m);
    }
    if let Some(e) = effort.filter(|e| !e.is_empty() && *e != "default") {
        params["effort"] = json!(e);
    }
    params
}

/// Keeps the picker-relevant fields of `model/list` entries (visible models only).
fn picker_models(result: &Value) -> Vec<Value> {
    result
        .get("data")
        .and_then(|d| d.as_array())
        .map(|models| {
            models
                .iter()
                .filter(|m| m.get("hidden").and_then(|h| h.as_bool()) != Some(true))
                .filter_map(|m| {
                    let id = s(m, "model").or_else(|| s(m, "id"))?;
                    let efforts: Vec<&str> = m
                        .get("supportedReasoningEfforts")
                        .and_then(|e| e.as_array())
                        .map(|a| a.iter().filter_map(|o| s(o, "reasoningEffort")).collect())
                        .unwrap_or_default();
                    Some(json!({
                        "id": id,
                        "displayName": s(m, "displayName").unwrap_or(id),
                        "description": s(m, "description").unwrap_or(""),
                        "isDefault": m.get("isDefault").and_then(|v| v.as_bool()).unwrap_or(false),
                        "defaultReasoningEffort": s(m, "defaultReasoningEffort"),
                        "efforts": efforts,
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Turns Codex usage notifications into nostd usage events.
fn usage_event(method: &str, params: &Value) -> Option<(&'static str, Value)> {
    match method {
        "thread/tokenUsage/updated" => params
            .get("tokenUsage")
            .filter(|v| v.is_object())
            .map(|u| (CODEX_USAGE_METHOD, json!({ "tokenUsage": u }))),
        "account/rateLimits/updated" => params
            .get("rateLimits")
            .filter(|v| v.is_object())
            .map(|r| (CODEX_RATE_LIMITS_METHOD, json!({ "rateLimits": r }))),
        _ => None,
    }
}

/// Outcome of `account/read`, reduced to what decides whether a session may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodexAuth {
    /// Signed in with ChatGPT; plan usage applies.
    ChatGpt { plan: Option<String> },
    /// Signed in with an OpenAI API key (metered billing): refused.
    ApiKey,
    /// Not signed in.
    SignedOut,
    /// Codex does not need OpenAI auth (e.g. a local model provider).
    NotRequired,
}

impl CodexAuth {
    pub fn from_account_read(result: &Value) -> Self {
        let account = result.get("account").filter(|a| !a.is_null());
        match account.and_then(|a| a.get("type")).and_then(|t| t.as_str()) {
            Some("chatgpt") => CodexAuth::ChatGpt {
                plan: account
                    .and_then(|a| a.get("planType"))
                    .and_then(|p| p.as_str())
                    .map(ToString::to_string),
            },
            Some(_) => CodexAuth::ApiKey,
            None => {
                if result
                    .get("requiresOpenaiAuth")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true)
                {
                    CodexAuth::SignedOut
                } else {
                    CodexAuth::NotRequired
                }
            }
        }
    }

    /// `None` when a session may run; otherwise the reason shown to the user.
    pub fn blocking_reason(&self) -> Option<String> {
        match self {
            CodexAuth::ChatGpt { .. } | CodexAuth::NotRequired => None,
            CodexAuth::ApiKey => Some(
                "Codex auth required: it is signed in with an API key (metered billing). nostd only uses ChatGPT sign-in; sign in again with ChatGPT via Subs → Sign in."
                    .into(),
            ),
            CodexAuth::SignedOut => Some(
                "Codex auth required: not signed in. Use Subs → Sign in (runs the official `codex` login), then start a new session."
                    .into(),
            ),
        }
    }
}

/// Codex approval policy for each nostd approval mode. In Ask mode Codex asks
/// before anything outside its trusted read-only set; Auto lets Codex decide
/// and nostd accepts whatever it still asks about.
pub fn approval_policy(mode: ApprovalMode) -> &'static str {
    match mode {
        ApprovalMode::Ask => "untrusted",
        ApprovalMode::Auto => "on-request",
    }
}

#[derive(Default)]
struct TurnState {
    /// Agent-message item ids that already streamed deltas.
    streamed_messages: HashSet<String>,
}

struct TurnResult {
    status: String,
    error: Option<Value>,
}

fn elapsed_ms(epoch: Instant) -> u64 {
    epoch.elapsed().as_millis() as u64
}

fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

/// Splits a unified diff into the old and new snippets it describes.
pub fn unified_diff_to_texts(diff: &str) -> (String, String) {
    let mut old = String::new();
    let mut new = String::new();
    for line in diff.lines() {
        if line.starts_with("---") || line.starts_with("+++") || line.starts_with("@@") {
            continue;
        }
        if line.starts_with("diff ") || line.starts_with("index ") || line.starts_with('\\') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('-') {
            old.push_str(rest);
            old.push('\n');
        } else if let Some(rest) = line.strip_prefix('+') {
            new.push_str(rest);
            new.push('\n');
        } else {
            let rest = line.strip_prefix(' ').unwrap_or(line);
            old.push_str(rest);
            old.push('\n');
            new.push_str(rest);
            new.push('\n');
        }
    }
    (old, new)
}

fn file_change_content(item: &Value) -> Vec<Value> {
    let Some(changes) = item.get("changes").and_then(|c| c.as_array()) else {
        return Vec::new();
    };
    changes
        .iter()
        .filter_map(|ch| {
            let path = s(ch, "path")?;
            let diff = s(ch, "diff").unwrap_or("");
            let kind = ch
                .get("kind")
                .and_then(|k| k.get("type"))
                .and_then(|t| t.as_str())
                .unwrap_or("update");
            let (old, new) = unified_diff_to_texts(diff);
            Some(match kind {
                "add" => json!({ "type": "diff", "path": path, "newText": if new.is_empty() { diff.to_string() } else { new } }),
                "delete" => json!({ "type": "diff", "path": path, "oldText": old, "newText": "" }),
                _ => json!({ "type": "diff", "path": path, "oldText": old, "newText": new }),
            })
        })
        .collect()
}

fn item_status(item: &Value) -> &'static str {
    match s(item, "status") {
        Some("completed") => "completed",
        Some("failed") | Some("declined") => "failed",
        _ => "in_progress",
    }
}

/// Maps a Codex thread item to an ACP `tool_call` update (or `None` for items
/// that are not tool activity).
fn item_tool_call(item: &Value, started: bool) -> Option<Value> {
    let id = s(item, "id")?;
    let status = if started {
        "in_progress"
    } else {
        item_status(item)
    };
    let session_update = if started {
        "tool_call"
    } else {
        "tool_call_update"
    };
    let mut update = match s(item, "type")? {
        "commandExecution" => {
            let command = s(item, "command").unwrap_or("command");
            let mut u = json!({
                "toolCallId": id,
                "title": command,
                "kind": "execute",
                "rawInput": { "command": command },
            });
            if !started {
                if let Some(out) = s(item, "aggregatedOutput").filter(|o| !o.is_empty()) {
                    u["content"] =
                        json!([{ "type": "content", "content": { "type": "text", "text": out } }]);
                }
            }
            u
        }
        "fileChange" => {
            let paths: Vec<&str> = item
                .get("changes")
                .and_then(|c| c.as_array())
                .map(|a| a.iter().filter_map(|c| s(c, "path")).collect())
                .unwrap_or_default();
            json!({
                "toolCallId": id,
                "title": format!("Edit {}", paths.join(", ")),
                "kind": "edit",
                "content": file_change_content(item),
            })
        }
        "mcpToolCall" => json!({
            "toolCallId": id,
            "title": format!("{}.{}", s(item, "server").unwrap_or("mcp"), s(item, "tool").unwrap_or("tool")),
            "kind": "other",
            "rawInput": item.get("arguments").cloned().unwrap_or(Value::Null),
        }),
        "dynamicToolCall" => json!({
            "toolCallId": id,
            "title": s(item, "tool").unwrap_or("tool"),
            "kind": "other",
        }),
        "webSearch" => json!({
            "toolCallId": id,
            "title": format!("Search: {}", s(item, "query").unwrap_or("")),
            "kind": "search",
        }),
        _ => return None,
    };
    update["sessionUpdate"] = json!(session_update);
    update["status"] = json!(status);
    Some(update)
}

/// Normalizes one Codex notification into zero or more ACP `session/update`
/// payloads (the `update` object).
fn normalize_notification(method: &str, params: &Value, turn: &mut TurnState) -> Vec<Value> {
    match method {
        "item/agentMessage/delta" => {
            let Some(delta) = s(params, "delta").filter(|d| !d.is_empty()) else {
                return Vec::new();
            };
            if let Some(item_id) = s(params, "itemId") {
                turn.streamed_messages.insert(item_id.to_string());
            }
            vec![json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": delta } })]
        }
        "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => s(params, "delta")
            .filter(|d| !d.is_empty())
            .map(|d| vec![json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": d } })])
            .unwrap_or_default(),
        "item/started" => params
            .get("item")
            .and_then(|item| item_tool_call(item, true))
            .into_iter()
            .collect(),
        "item/completed" => {
            let Some(item) = params.get("item") else {
                return Vec::new();
            };
            if s(item, "type") == Some("agentMessage") {
                let id = s(item, "id").unwrap_or_default();
                if turn.streamed_messages.contains(id) {
                    return Vec::new();
                }
                return s(item, "text")
                    .filter(|t| !t.is_empty())
                    .map(|t| vec![json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": t } })])
                    .unwrap_or_default();
            }
            item_tool_call(item, false).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// Builds the nostd permission request for a Codex approval request, or `None`
/// for server requests nostd does not support (those are declined).
fn approval_request(method: &str, id: &Value, params: &Value) -> Option<PermissionRequest> {
    let (tool_name, title) = match method {
        "item/commandExecution/requestApproval" => (
            "codex.command",
            match s(params, "command") {
                Some(cmd) => format!("Run: {cmd}"),
                None => s(params, "reason").unwrap_or("Run a command").to_string(),
            },
        ),
        "item/fileChange/requestApproval" => (
            "codex.file-change",
            s(params, "reason")
                .map(ToString::to_string)
                .unwrap_or_else(|| "Apply file changes".to_string()),
        ),
        _ => return None,
    };
    Some(PermissionRequest {
        id: id.clone(),
        session_id: s(params, "threadId").unwrap_or_default().to_string(),
        tool_name: tool_name.to_string(),
        title,
    })
}

fn decision_value(decision: PermissionDecision) -> &'static str {
    match decision {
        PermissionDecision::AllowOnce => "accept",
        PermissionDecision::AllowAlways => "acceptForSession",
        PermissionDecision::Deny => "decline",
    }
}

/// Human-readable message for a failed turn; mentions "auth" for sign-in
/// problems so the session manager moves to `AuthRequired`.
fn turn_error_message(error: Option<&Value>) -> String {
    let message = error
        .and_then(|e| s(e, "message"))
        .unwrap_or("Codex turn failed")
        .to_string();
    let info = error.and_then(|e| e.get("codexErrorInfo"));
    match info.and_then(|i| i.as_str()) {
        Some("unauthorized") => format!("Codex auth required: {message}"),
        Some("usageLimitExceeded") | Some("rateLimitExceeded") => {
            format!("Codex plan usage limit reached: {message}")
        }
        _ => message,
    }
}

pub struct CodexAppServerClient {
    child: Arc<Mutex<Option<Child>>>,
    pid: u32,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    next_id: AtomicU64,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    events: Arc<Mutex<Vec<AgentEvent>>>,
    event_seq: Arc<AtomicU64>,
    coalesce_floor_seq: Arc<AtomicU64>,
    turn_done: Arc<Mutex<Option<mpsc::Sender<TurnResult>>>>,
    active_turn_id: Arc<Mutex<Option<String>>>,
    epoch: Instant,
    last_activity_ms: Arc<AtomicU64>,
    pending_approvals: Arc<AtomicU64>,
    stderr_buffer: Arc<Mutex<BoundedStderrBuffer>>,
    has_started_turn: AtomicBool,
    cancel_requested: AtomicBool,
    stdout_thread: Mutex<Option<JoinHandle<()>>>,
    stderr_thread: Mutex<Option<JoinHandle<()>>>,
}

impl CodexAppServerClient {
    /// Starts `program args…` (normally `codex app-server --listen stdio://`)
    /// with a minimal environment plus `extra_env` (e.g. a profile's `CODEX_HOME`).
    pub fn spawn(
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
            .ok_or_else(|| AppError::AgentError("Failed to capture Codex stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::AgentError("Failed to capture Codex stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AppError::AgentError("Failed to capture Codex stderr".into()))?;

        let epoch = Instant::now();
        let stdin = Arc::new(Mutex::new(Some(stdin)));
        let pending = Arc::new(Mutex::new(HashMap::<u64, mpsc::Sender<Value>>::new()));
        let events = Arc::new(Mutex::new(Vec::<AgentEvent>::new()));
        let event_seq = Arc::new(AtomicU64::new(1));
        let coalesce_floor_seq = Arc::new(AtomicU64::new(0));
        let turn_done = Arc::new(Mutex::new(None::<mpsc::Sender<TurnResult>>));
        let active_turn_id = Arc::new(Mutex::new(None::<String>));
        let last_activity_ms = Arc::new(AtomicU64::new(0));
        let pending_approvals = Arc::new(AtomicU64::new(0));
        let stderr_buffer = Arc::new(Mutex::new(BoundedStderrBuffer::new(
            DEFAULT_STDERR_CAP_BYTES,
        )));

        let stdout_thread = {
            let stdin = Arc::clone(&stdin);
            let pending = Arc::clone(&pending);
            let events = Arc::clone(&events);
            let event_seq = Arc::clone(&event_seq);
            let floor = Arc::clone(&coalesce_floor_seq);
            let turn_done = Arc::clone(&turn_done);
            let active_turn_id = Arc::clone(&active_turn_id);
            let last_activity = Arc::clone(&last_activity_ms);
            let approvals = Arc::clone(&pending_approvals);
            let mut permission_handler = permission_handler;
            thread::Builder::new()
                .name("nostd-codex-stdout".into())
                .spawn(move || {
                    let mut reader = BufReader::new(stdout);
                    let mut line = String::new();
                    let mut turn = TurnState::default();
                    let mut last_error: Option<Value> = None;
                    let reply = |msg: Value| {
                        if let Ok(mut guard) = stdin.lock() {
                            if let Some(w) = guard.as_mut() {
                                let _ = writeln!(w, "{msg}");
                                let _ = w.flush();
                            }
                        }
                    };
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {}
                        }
                        last_activity.store(elapsed_ms(epoch), Ordering::SeqCst);
                        let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
                            continue;
                        };
                        let method = s(&val, "method");
                        let id = val.get("id").filter(|v| !v.is_null());
                        let params = val.get("params").cloned().unwrap_or(Value::Null);
                        match (method, id) {
                            // Response to one of our requests.
                            (None, Some(id)) => {
                                if let Some(n) = id.as_u64() {
                                    if let Some(tx) =
                                        pending.lock().ok().and_then(|mut m| m.remove(&n))
                                    {
                                        let _ = tx.send(val.clone());
                                    }
                                }
                            }
                            // Server → client request (approvals and others).
                            (Some(m), Some(id)) => {
                                let response = match approval_request(m, id, &params) {
                                    Some(req) => {
                                        approvals.fetch_add(1, Ordering::SeqCst);
                                        let decision = permission_handler(&req);
                                        approvals.fetch_sub(1, Ordering::SeqCst);
                                        last_activity.store(elapsed_ms(epoch), Ordering::SeqCst);
                                        json!({ "id": id, "result": { "decision": decision_value(decision) } })
                                    }
                                    None => json!({
                                        "id": id,
                                        "error": { "code": -32601, "message": format!("{m} is not supported by nostd") }
                                    }),
                                };
                                reply(response);
                            }
                            (Some(m), None) => {
                                match m {
                                    "turn/started" => {
                                        turn = TurnState::default();
                                        last_error = None;
                                        if let Ok(mut g) = active_turn_id.lock() {
                                            *g = params
                                                .get("turn")
                                                .and_then(|t| s(t, "id"))
                                                .map(ToString::to_string);
                                        }
                                    }
                                    "error" => {
                                        if params.get("willRetry").and_then(|v| v.as_bool())
                                            != Some(true)
                                        {
                                            last_error = params.get("error").cloned();
                                        }
                                    }
                                    "turn/completed" => {
                                        let t = params.get("turn").cloned().unwrap_or(Value::Null);
                                        let status =
                                            s(&t, "status").unwrap_or("completed").to_string();
                                        let error = t
                                            .get("error")
                                            .filter(|e| !e.is_null())
                                            .cloned()
                                            .or_else(|| last_error.take());
                                        if let Ok(mut g) = active_turn_id.lock() {
                                            *g = None;
                                        }
                                        if let Some(tx) =
                                            turn_done.lock().ok().and_then(|mut g| g.take())
                                        {
                                            let _ = tx.send(TurnResult { status, error });
                                        }
                                    }
                                    "thread/tokenUsage/updated" | "account/rateLimits/updated" => {
                                        if let Some((method, payload)) = usage_event(m, &params) {
                                            push_coalesced_event(
                                                &events, &event_seq, u64::MAX, method, payload,
                                                MAX_EVENTS,
                                            );
                                        }
                                    }
                                    _ => {}
                                }
                                let min_seq = floor.load(Ordering::SeqCst);
                                for update in normalize_notification(m, &params, &mut turn) {
                                    push_coalesced_event(
                                        &events,
                                        &event_seq,
                                        min_seq,
                                        "session/update",
                                        json!({ "update": update }),
                                        MAX_EVENTS,
                                    );
                                }
                            }
                            (None, None) => {}
                        }
                    }
                    if let Ok(mut m) = pending.lock() {
                        m.clear();
                    }
                    if let Some(tx) = turn_done.lock().ok().and_then(|mut g| g.take()) {
                        let _ = tx.send(TurnResult {
                            status: "failed".into(),
                            error: Some(json!({ "message": "Codex app-server exited during the turn" })),
                        });
                    }
                })
                .map_err(|e| AppError::AgentError(format!("Failed to spawn Codex reader: {e}")))?
        };

        let stderr_thread = {
            let buf = Arc::clone(&stderr_buffer);
            thread::Builder::new()
                .name("nostd-codex-stderr".into())
                .spawn(move || {
                    let mut reader = BufReader::new(stderr);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line) {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                if let Ok(mut b) = buf.lock() {
                                    b.push_line(line.trim_end_matches(['\r', '\n']));
                                }
                            }
                        }
                    }
                })
                .map_err(|e| {
                    AppError::AgentError(format!("Failed to spawn Codex stderr reader: {e}"))
                })?
        };

        Ok(Self {
            child: Arc::new(Mutex::new(Some(child))),
            pid,
            stdin,
            next_id: AtomicU64::new(1),
            pending,
            events,
            event_seq,
            coalesce_floor_seq,
            turn_done,
            active_turn_id,
            epoch,
            last_activity_ms,
            pending_approvals,
            stderr_buffer,
            has_started_turn: AtomicBool::new(false),
            cancel_requested: AtomicBool::new(false),
            stdout_thread: Mutex::new(Some(stdout_thread)),
            stderr_thread: Mutex::new(Some(stderr_thread)),
        })
    }

    fn write_message(&self, msg: &Value) -> Result<(), AppError> {
        let mut guard = self
            .stdin
            .lock()
            .map_err(|_| AppError::AgentError("Codex stdin lock poisoned".into()))?;
        let w = guard
            .as_mut()
            .ok_or_else(|| AppError::AgentError("Codex stdin closed".into()))?;
        writeln!(w, "{msg}")
            .and_then(|_| w.flush())
            .map_err(|e| AppError::AgentError(format!("Failed writing to Codex: {e}")))
    }

    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        if let Ok(mut m) = self.pending.lock() {
            m.insert(id, tx);
        }
        if let Err(e) = self.write_message(&json!({ "id": id, "method": method, "params": params }))
        {
            if let Ok(mut m) = self.pending.lock() {
                m.remove(&id);
            }
            return Err(e);
        }
        let resp = rx.recv_timeout(timeout).map_err(|e| {
            if let Ok(mut m) = self.pending.lock() {
                m.remove(&id);
            }
            match e {
                mpsc::RecvTimeoutError::Timeout => AppError::Timeout(format!(
                    "Codex request '{method}' timed out after {} ms",
                    timeout.as_millis()
                )),
                mpsc::RecvTimeoutError::Disconnected => {
                    AppError::AgentError(format!("Codex exited before completing '{method}'"))
                }
            }
        })?;
        if let Some(err) = resp.get("error") {
            let msg = s(err, "message")
                .map(ToString::to_string)
                .unwrap_or_else(|| err.to_string());
            return Err(AppError::AgentError(format!("{method} failed: {msg}")));
        }
        Ok(resp.get("result").cloned().unwrap_or(Value::Null))
    }

    /// `initialize` + `initialized`. Returns the initialize result.
    pub fn initialize(&self, version: &str, timeout: Duration) -> Result<Value, AppError> {
        let res = self.request(
            "initialize",
            json!({ "clientInfo": { "name": CLIENT_NAME, "title": "nostd", "version": version } }),
            timeout,
        )?;
        self.write_message(&json!({ "method": "initialized", "params": {} }))?;
        Ok(res)
    }

    /// Reads the sign-in state without refreshing tokens.
    pub fn read_auth(&self, timeout: Duration) -> Result<CodexAuth, AppError> {
        let res = self.request("account/read", json!({ "refreshToken": false }), timeout)?;
        Ok(CodexAuth::from_account_read(&res))
    }

    pub fn start_thread(
        &self,
        cwd: &Path,
        mode: ApprovalMode,
        timeout: Duration,
    ) -> Result<String, AppError> {
        let res = self.request(
            "thread/start",
            json!({
                "cwd": cwd.to_string_lossy(),
                "approvalPolicy": approval_policy(mode),
                "sandbox": "workspace-write",
                "serviceName": CLIENT_NAME,
            }),
            timeout,
        )?;
        res.get("thread")
            .and_then(|t| s(t, "id"))
            .map(ToString::to_string)
            .ok_or_else(|| AppError::AgentError("thread/start returned no thread id".into()))
    }

    pub fn resume_thread(&self, thread_id: &str, timeout: Duration) -> Result<(), AppError> {
        self.request(
            "thread/resume",
            json!({ "threadId": thread_id, "excludeTurns": true }),
            timeout,
        )
        .map(|_| ())
    }

    /// Runs one turn and blocks until Codex reports it finished. `idle_timeout`
    /// counts only silence; time spent waiting on an approval does not count.
    #[allow(clippy::too_many_arguments)]
    pub fn prompt(
        &self,
        thread_id: &str,
        text: &str,
        attachments: &[PromptAttachment],
        model: Option<&str>,
        effort: Option<&str>,
        mode: ApprovalMode,
        idle_timeout: Duration,
    ) -> Result<Value, AppError> {
        let mut input = vec![json!({ "type": "text", "text": text })];
        for att in attachments {
            if !att.is_image() {
                return Err(AppError::AgentError(format!(
                    "Codex chat supports image attachments only; '{}' is not an image",
                    att.name
                )));
            }
            input.push(json!({
                "type": "image",
                "url": format!("data:{};base64,{}", att.mime_type, att.data),
            }));
        }
        self.coalesce_floor_seq
            .store(self.event_seq.load(Ordering::SeqCst), Ordering::SeqCst);
        self.cancel_requested.store(false, Ordering::SeqCst);
        let (tx, rx) = mpsc::channel();
        if let Ok(mut g) = self.turn_done.lock() {
            *g = Some(tx);
        }
        self.last_activity_ms
            .store(elapsed_ms(self.epoch), Ordering::SeqCst);
        self.request(
            "turn/start",
            turn_start_params(thread_id, input, model, effort, mode),
            Duration::from_secs(30),
        )
        .inspect_err(|_| {
            if let Ok(mut g) = self.turn_done.lock() {
                g.take();
            }
        })?;
        self.has_started_turn.store(true, Ordering::SeqCst);

        let idle_ms = idle_timeout.as_millis().max(1) as u64;
        let result = loop {
            // Stop requested: interrupt once Codex has reported the turn id.
            if self.cancel_requested.load(Ordering::SeqCst)
                && self.active_turn_id.lock().ok().is_some_and(|g| g.is_some())
            {
                self.cancel_requested.store(false, Ordering::SeqCst);
                self.interrupt(thread_id);
            }
            if self.pending_approvals.load(Ordering::SeqCst) > 0 {
                self.last_activity_ms
                    .store(elapsed_ms(self.epoch), Ordering::SeqCst);
            }
            let silent =
                elapsed_ms(self.epoch).saturating_sub(self.last_activity_ms.load(Ordering::SeqCst));
            if silent >= idle_ms {
                self.interrupt(thread_id);
                return Err(AppError::Timeout(format!(
                    "Codex turn timed out after {} ms of inactivity",
                    idle_timeout.as_millis()
                )));
            }
            match rx.recv_timeout(Duration::from_millis((idle_ms - silent).clamp(1, 100))) {
                Ok(r) => break r,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(AppError::AgentError("Codex exited during the turn".into()))
                }
            }
        };
        // Limits move with every turn; refresh them for the usage panel.
        self.refresh_rate_limits();
        match result.status.as_str() {
            "completed" => Ok(json!({ "stopReason": "end_turn" })),
            "interrupted" => Ok(json!({ "stopReason": "cancelled" })),
            _ => Err(AppError::AgentError(turn_error_message(
                result.error.as_ref(),
            ))),
        }
    }

    /// Records the models Codex offers this account as a `codex/models` event
    /// (no quota used). Failures leave the picker on "Default".
    pub fn refresh_models(&self) {
        if let Ok(res) = self.request("model/list", json!({}), Duration::from_secs(10)) {
            let models = picker_models(&res);
            if !models.is_empty() {
                self.push_local_event(CODEX_MODELS_METHOD, json!({ "models": models }));
            }
        }
    }

    /// Reads the plan's rate-limit windows (no quota used) and records them as
    /// a `codex/rateLimits` event. Failures are ignored: the panel just stays empty.
    pub fn refresh_rate_limits(&self) {
        if let Ok(res) = self.request(
            "account/rateLimits/read",
            json!({ "excludeResetCreditDetails": true }),
            Duration::from_secs(10),
        ) {
            if let Some(limits) = res.get("rateLimits").filter(|v| v.is_object()) {
                self.push_local_event(CODEX_RATE_LIMITS_METHOD, json!({ "rateLimits": limits }));
            }
        }
    }

    /// Requests that the running turn stop (`turn/interrupt`). `prompt` then
    /// returns `stopReason: "cancelled"`.
    pub fn cancel(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
    }

    fn interrupt(&self, thread_id: &str) {
        let turn_id = self.active_turn_id.lock().ok().and_then(|g| g.clone());
        if let Some(turn_id) = turn_id {
            let _ = self.request(
                "turn/interrupt",
                json!({ "threadId": thread_id, "turnId": turn_id }),
                Duration::from_secs(5),
            );
        }
    }

    pub fn has_started_turn(&self) -> bool {
        self.has_started_turn.load(Ordering::SeqCst)
    }

    pub fn events(&self) -> Vec<AgentEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }

    /// Prepends a saved transcript; live events continue numbering after it.
    pub fn seed_events(&self, prior: Vec<AgentEvent>) {
        if prior.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.events.lock() {
            let next = prior.iter().map(|e| e.sequence).max().unwrap_or(0) + 1;
            let mut merged = prior;
            let mut seq = next;
            for mut ev in guard.drain(..) {
                ev.sequence = seq;
                seq += 1;
                merged.push(ev);
            }
            if merged.len() > MAX_EVENTS {
                let excess = merged.len() - MAX_EVENTS;
                merged.drain(..excess);
            }
            *guard = merged;
            self.event_seq.store(seq, Ordering::SeqCst);
            self.coalesce_floor_seq.store(seq, Ordering::SeqCst);
        }
        self.has_started_turn.store(true, Ordering::SeqCst);
    }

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

    pub fn stderr_snapshot(&self) -> String {
        self.stderr_buffer
            .lock()
            .map(|b| b.joined())
            .unwrap_or_default()
    }

    pub fn shutdown(&self) {
        if let Ok(mut g) = self.stdin.lock() {
            g.take();
        }
        if let Ok(mut guard) = self.child.lock() {
            if let Some(mut child) = guard.take() {
                #[cfg(unix)]
                unsafe {
                    libc::kill(self.pid as libc::pid_t, libc::SIGTERM);
                }
                let deadline = Instant::now() + Duration::from_millis(500);
                let mut exited = false;
                while Instant::now() < deadline {
                    if let Ok(Some(_)) = child.try_wait() {
                        exited = true;
                        break;
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                if !exited {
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

impl Drop for CodexAppServerClient {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn resolve_node() -> PathBuf {
        if let Ok(p) = std::env::var("NODE_BIN") {
            let p = PathBuf::from(p);
            if p.exists() {
                return p;
            }
        }
        let nvm = PathBuf::from("/Users/rutherbergonia/.nvm/versions/node/v22.23.4/bin/node");
        if nvm.exists() {
            return nvm;
        }
        PathBuf::from("node")
    }

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .to_path_buf()
    }

    fn spawn_fake(mode: &str, perm: PermissionCallback) -> CodexAppServerClient {
        let script = repo_root().join("fixtures/fake-agents/fake_codex_app_server.mjs");
        let args = vec![
            script.to_string_lossy().to_string(),
            "--mode".into(),
            mode.into(),
        ];
        CodexAppServerClient::spawn(&resolve_node(), &args, &repo_root(), &[], perm)
            .expect("spawn fake codex")
    }

    fn texts(events: &[AgentEvent], kind: &str) -> String {
        events
            .iter()
            .filter_map(|e| e.payload.get("update"))
            .filter(|u| s(u, "sessionUpdate") == Some(kind))
            .filter_map(|u| u.get("content").and_then(|c| s(c, "text")))
            .collect()
    }

    #[test]
    fn auth_states_gate_sessions() {
        let chatgpt = CodexAuth::from_account_read(
            &json!({ "account": { "type": "chatgpt", "planType": "plus" }, "requiresOpenaiAuth": true }),
        );
        assert_eq!(
            chatgpt,
            CodexAuth::ChatGpt {
                plan: Some("plus".into())
            }
        );
        assert!(chatgpt.blocking_reason().is_none());

        let api = CodexAuth::from_account_read(
            &json!({ "account": { "type": "apiKey" }, "requiresOpenaiAuth": true }),
        );
        assert_eq!(api, CodexAuth::ApiKey);
        assert!(api.blocking_reason().unwrap().contains("auth"));

        let out =
            CodexAuth::from_account_read(&json!({ "account": null, "requiresOpenaiAuth": true }));
        assert_eq!(out, CodexAuth::SignedOut);
        assert!(out.blocking_reason().unwrap().contains("auth"));
    }

    #[test]
    fn unified_diff_splits_into_old_and_new() {
        let diff = "--- a/x.ts\n+++ b/x.ts\n@@ -1,3 +1,3 @@\n keep\n-old line\n+new line\n tail\n";
        let (old, new) = unified_diff_to_texts(diff);
        assert_eq!(old, "keep\nold line\ntail\n");
        assert_eq!(new, "keep\nnew line\ntail\n");
    }

    #[test]
    fn deltas_are_not_duplicated_by_the_completed_message() {
        let mut turn = TurnState::default();
        let a = normalize_notification(
            "item/agentMessage/delta",
            &json!({ "itemId": "m1", "delta": "Hi" }),
            &mut turn,
        );
        assert_eq!(a.len(), 1);
        let b = normalize_notification(
            "item/completed",
            &json!({ "item": { "type": "agentMessage", "id": "m1", "text": "Hi" } }),
            &mut turn,
        );
        assert!(b.is_empty());
        let c = normalize_notification(
            "item/completed",
            &json!({ "item": { "type": "agentMessage", "id": "m2", "text": "Unstreamed" } }),
            &mut turn,
        );
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn file_changes_become_acp_diffs() {
        let mut turn = TurnState::default();
        let out = normalize_notification(
            "item/completed",
            &json!({ "item": {
                "type": "fileChange", "id": "f1", "status": "completed",
                "changes": [{ "path": "src/a.ts", "kind": { "type": "update" }, "diff": "@@ -1 +1 @@\n-a\n+b\n" }]
            }}),
            &mut turn,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(s(&out[0], "sessionUpdate"), Some("tool_call_update"));
        assert_eq!(s(&out[0], "status"), Some("completed"));
        let diff = &out[0]["content"][0];
        assert_eq!(s(diff, "type"), Some("diff"));
        assert_eq!(s(diff, "oldText"), Some("a\n"));
        assert_eq!(s(diff, "newText"), Some("b\n"));
    }

    #[test]
    fn usage_notifications_become_usage_events() {
        let (m, p) = usage_event(
            "thread/tokenUsage/updated",
            &json!({ "threadId": "t", "turnId": "u", "tokenUsage": { "last": { "totalTokens": 10 }, "total": {}, "modelContextWindow": 100 } }),
        )
        .unwrap();
        assert_eq!(m, CODEX_USAGE_METHOD);
        assert_eq!(p["tokenUsage"]["modelContextWindow"], 100);
        let (m, _) = usage_event(
            "account/rateLimits/updated",
            &json!({ "rateLimits": { "primary": { "usedPercent": 5 } } }),
        )
        .unwrap();
        assert_eq!(m, CODEX_RATE_LIMITS_METHOD);
        assert!(usage_event("turn/started", &json!({})).is_none());
    }

    #[test]
    fn unauthorized_errors_mention_auth() {
        let msg = turn_error_message(Some(
            &json!({ "message": "401", "codexErrorInfo": "unauthorized" }),
        ));
        assert!(msg.contains("auth"));
        let msg = turn_error_message(Some(
            &json!({ "message": "limit", "codexErrorInfo": "usageLimitExceeded" }),
        ));
        assert!(msg.contains("usage limit"));
    }

    #[test]
    fn fake_server_turn_streams_and_honors_approvals() {
        for (decision, expected) in [
            (PermissionDecision::AllowOnce, "accept"),
            (PermissionDecision::Deny, "decline"),
        ] {
            let client = spawn_fake("normal", Box::new(move |_| decision));
            client
                .initialize("test", Duration::from_secs(5))
                .expect("initialize");
            assert!(matches!(
                client.read_auth(Duration::from_secs(5)).unwrap(),
                CodexAuth::ChatGpt { .. }
            ));
            let thread = client
                .start_thread(&repo_root(), ApprovalMode::Ask, Duration::from_secs(5))
                .expect("thread");
            client
                .prompt(
                    &thread,
                    "hello",
                    &[],
                    None,
                    None,
                    ApprovalMode::Ask,
                    Duration::from_secs(5),
                )
                .expect("turn");
            let events = client.events();
            assert_eq!(
                texts(&events, "agent_message_chunk"),
                format!("Hello! decision={expected} model=default effort=default")
            );
            assert!(events.iter().any(|e| {
                e.payload.get("update").and_then(|u| s(u, "sessionUpdate")) == Some("tool_call")
            }));
            assert!(client.has_started_turn());
            assert!(events.iter().any(|e| e.method == CODEX_USAGE_METHOD));
            assert!(events.iter().any(|e| e.method == CODEX_RATE_LIMITS_METHOD
                && e.payload["rateLimits"]["primary"]["usedPercent"] == 12));
            client.shutdown();
        }
    }

    /// Live check against the installed Codex (uses a little plan usage).
    /// Run manually: `cargo test live_codex_turn -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_codex_turn() {
        let bin = crate::agents::providers::resolve_provider_binary(
            crate::agents::protocol::Provider::Codex,
        )
        .expect("codex installed");
        let args = vec![
            "app-server".to_string(),
            "--listen".into(),
            "stdio://".into(),
        ];
        let cwd = repo_root().join("fixtures/sample-workspace");
        let client = CodexAppServerClient::spawn(
            &bin,
            &args,
            &cwd,
            &[],
            Box::new(|_| PermissionDecision::Deny),
        )
        .expect("spawn codex");
        client
            .initialize("live-test", Duration::from_secs(15))
            .expect("initialize");
        let auth = client
            .read_auth(Duration::from_secs(15))
            .expect("account/read");
        assert!(auth.blocking_reason().is_none(), "{auth:?}");
        let thread = client
            .start_thread(&cwd, ApprovalMode::Ask, Duration::from_secs(15))
            .expect("thread/start");
        client
            .prompt(
                &thread,
                "Reply with exactly: OK",
                &[],
                std::env::var("NOSTD_LIVE_CODEX_MODEL").ok().as_deref(),
                std::env::var("NOSTD_LIVE_CODEX_EFFORT").ok().as_deref(),
                ApprovalMode::Ask,
                Duration::from_secs(120),
            )
            .expect("turn");
        let reply = texts(&client.events(), "agent_message_chunk");
        println!("reply: {reply:?}");
        assert!(reply.contains("OK"));
        client.shutdown();
    }

    /// Live stop against the installed Codex (uses a little plan usage).
    /// Run manually: `cargo test live_codex_interrupt -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_codex_interrupt() {
        let bin = crate::agents::providers::resolve_provider_binary(
            crate::agents::protocol::Provider::Codex,
        )
        .expect("codex installed");
        let args = vec![
            "app-server".to_string(),
            "--listen".into(),
            "stdio://".into(),
        ];
        let cwd = repo_root().join("fixtures/sample-workspace");
        let client = Arc::new(
            CodexAppServerClient::spawn(
                &bin,
                &args,
                &cwd,
                &[],
                Box::new(|_| PermissionDecision::Deny),
            )
            .expect("spawn codex"),
        );
        client
            .initialize("live-test", Duration::from_secs(15))
            .unwrap();
        let thread = client
            .start_thread(&cwd, ApprovalMode::Ask, Duration::from_secs(15))
            .unwrap();
        let runner = Arc::clone(&client);
        let t = thread.clone();
        let started = Instant::now();
        let handle = std::thread::spawn(move || {
            runner.prompt(
                &t,
                "Write the numbers from 1 to 400, one per line, with a short fact about each.",
                &[],
                None,
                None,
                ApprovalMode::Ask,
                Duration::from_secs(120),
            )
        });
        std::thread::sleep(Duration::from_secs(4));
        client.cancel();
        let res = handle.join().unwrap().expect("interrupted turn");
        println!(
            "stopReason={} after {:?}",
            res["stopReason"],
            started.elapsed()
        );
        assert_eq!(res["stopReason"], "cancelled");
        assert!(started.elapsed() < Duration::from_secs(30));
        client.shutdown();
    }

    #[test]
    fn models_are_listed_and_picked_model_and_effort_reach_codex() {
        let client = spawn_fake("normal", Box::new(|_| PermissionDecision::AllowOnce));
        client.initialize("test", Duration::from_secs(5)).unwrap();
        client.refresh_models();
        let events = client.events();
        let models = events
            .iter()
            .find(|e| e.method == CODEX_MODELS_METHOD)
            .expect("codex/models event");
        let list = models.payload["models"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["id"], "gpt-fast");
        assert_eq!(list[0]["isDefault"], true);
        assert_eq!(list[0]["efforts"], json!(["low", "medium", "high"]));

        let thread = client
            .start_thread(&repo_root(), ApprovalMode::Ask, Duration::from_secs(5))
            .unwrap();
        client
            .prompt(
                &thread,
                "hi",
                &[],
                Some("gpt-deep"),
                Some("high"),
                ApprovalMode::Ask,
                Duration::from_secs(5),
            )
            .unwrap();
        assert!(
            texts(&client.events(), "agent_message_chunk").ends_with("model=gpt-deep effort=high")
        );
        client.shutdown();
    }

    #[test]
    fn default_model_and_effort_are_not_sent() {
        let p = turn_start_params(
            "t",
            vec![],
            Some("default"),
            Some("default"),
            ApprovalMode::Ask,
        );
        assert!(p.get("model").is_none() && p.get("effort").is_none());
        let p = turn_start_params("t", vec![], Some("gpt-x"), Some("low"), ApprovalMode::Auto);
        assert_eq!(p["model"], "gpt-x");
        assert_eq!(p["effort"], "low");
        assert_eq!(p["approvalPolicy"], "on-request");
    }

    #[test]
    fn fake_server_reports_failed_turns_and_signed_out_state() {
        let client = spawn_fake("signed-out", Box::new(|_| PermissionDecision::Deny));
        client.initialize("test", Duration::from_secs(5)).unwrap();
        assert_eq!(
            client.read_auth(Duration::from_secs(5)).unwrap(),
            CodexAuth::SignedOut
        );
        client.shutdown();

        let client = spawn_fake("usage-limit", Box::new(|_| PermissionDecision::Deny));
        client.initialize("test", Duration::from_secs(5)).unwrap();
        let thread = client
            .start_thread(&repo_root(), ApprovalMode::Ask, Duration::from_secs(5))
            .unwrap();
        let err = client
            .prompt(
                &thread,
                "hi",
                &[],
                None,
                None,
                ApprovalMode::Ask,
                Duration::from_secs(5),
            )
            .unwrap_err();
        assert!(err.to_string().contains("usage limit"));
        client.shutdown();
    }
}
