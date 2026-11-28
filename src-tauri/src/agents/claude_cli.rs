use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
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

use crate::agents::acp::{
    format_compact_notice, is_compact_command, push_coalesced_event, CONTEXT_COMPACT_METHOD,
    MAX_EVENTS,
};
use crate::agents::prompt_input::PromptAttachment;
use crate::agents::protocol::{AgentEvent, ApprovalMode, BoundedStderrBuffer};
use crate::agents::workflow::ClaudeTurnWorkflowOptions;
use crate::error::AppError;

const DEFAULT_STDERR_CAP_BYTES: usize = 64 * 1024;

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
    cancel_requested: AtomicBool,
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
            cancel_requested: AtomicBool::new(false),
        })
    }

    /// Rebuilds a client for a conversation from a previous app run: the next
    /// turn runs with `--resume <claude_session_id>` so Claude continues with its
    /// real context, and `prior_events` keep the transcript / usage visible.
    pub fn new_resumed(
        program: &Path,
        cwd: &Path,
        extra_env: Vec<(String, String)>,
        claude_session_id: &str,
        prior_events: Vec<AgentEvent>,
    ) -> Result<Self, AppError> {
        // Passed as a CLI argument: only accept a canonical UUID.
        let parsed = Uuid::parse_str(claude_session_id).map_err(|_| {
            AppError::AgentError("Saved Claude session id is not a valid UUID".into())
        })?;
        let mut client = Self::new_with_env(program, cwd, extra_env)?;
        client.claude_session_id = parsed.hyphenated().to_string();
        client.has_started_turn = Mutex::new(true);
        let next = prior_events.iter().map(|e| e.sequence).max().unwrap_or(0) + 1;
        client.next_seq = Arc::new(AtomicU64::new(next));
        client.events = Arc::new(Mutex::new(prior_events));
        Ok(client)
    }

    pub fn claude_session_id(&self) -> &str {
        &self.claude_session_id
    }

    /// True once a turn completed, i.e. Claude has persisted the conversation
    /// and it can be resumed with `--resume`.
    pub fn has_started_turn(&self) -> bool {
        self.has_started_turn.lock().map(|g| *g).unwrap_or(false)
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
        attachments: &[PromptAttachment],
        model: Option<&str>,
        effort: Option<&str>,
        approval_mode: ApprovalMode,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let opts = ClaudeTurnWorkflowOptions {
            effort: effort
                .map(str::trim)
                .filter(|e| !e.is_empty() && *e != "default")
                .map(ToString::to_string),
            ..Default::default()
        };
        self.prompt_with_workflow(text, attachments, model, &opts, approval_mode, timeout)
    }

    pub fn prompt_with_workflow(
        &self,
        text: &str,
        attachments: &[PromptAttachment],
        model: Option<&str>,
        workflow_opts: &ClaudeTurnWorkflowOptions,
        approval_mode: ApprovalMode,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        let was_resume = self.has_started_turn();
        let (result, conflict) = self.run_turn(
            text,
            attachments,
            model,
            workflow_opts,
            approval_mode,
            timeout,
        );
        match conflict {
            // Our idea of whether Claude has saved this conversation was wrong
            // (e.g. an earlier turn failed after Claude saved it). Flip between
            // `--session-id` and `--resume` and try once more.
            Some(conflict) if conflict.applies_to(was_resume) && result.is_err() => {
                self.set_started_turn(!was_resume);
                self.run_turn(
                    text,
                    attachments,
                    model,
                    workflow_opts,
                    approval_mode,
                    timeout,
                )
                .0
            }
            _ => result,
        }
    }

    fn set_started_turn(&self, started: bool) {
        if let Ok(mut guard) = self.has_started_turn.lock() {
            *guard = started;
        }
    }

    fn run_turn(
        &self,
        text: &str,
        attachments: &[PromptAttachment],
        model: Option<&str>,
        workflow_opts: &ClaudeTurnWorkflowOptions,
        approval_mode: ApprovalMode,
        timeout: Duration,
    ) -> (Result<Value, AppError>, Option<SessionIdConflict>) {
        let conflict = Arc::new(Mutex::new(None::<SessionIdConflict>));
        let result = self.run_turn_inner(
            text,
            attachments,
            model,
            workflow_opts,
            approval_mode,
            timeout,
            &conflict,
        );
        let seen = conflict.lock().ok().and_then(|g| *g);
        (result, seen)
    }

    #[allow(clippy::too_many_arguments)]
    fn run_turn_inner(
        &self,
        text: &str,
        attachments: &[PromptAttachment],
        model: Option<&str>,
        workflow_opts: &ClaudeTurnWorkflowOptions,
        approval_mode: ApprovalMode,
        timeout: Duration,
        conflict: &Arc<Mutex<Option<SessionIdConflict>>>,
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

        self.cancel_requested.store(false, Ordering::SeqCst);
        let perm_flag = match approval_mode {
            ApprovalMode::Ask => "acceptEdits",
            ApprovalMode::Auto => "bypassPermissions",
        };

        // Binary attachments cannot travel as a CLI argument; send the turn as a
        // single stream-json user message on stdin with native image/document
        // content blocks.
        let stdin_message = if attachments.is_empty() {
            None
        } else {
            let mut content: Vec<Value> = attachments
                .iter()
                .map(|att| {
                    json!({
                        "type": if att.is_image() { "image" } else { "document" },
                        "source": {
                            "type": "base64",
                            "media_type": att.mime_type,
                            "data": att.data,
                        }
                    })
                })
                .collect();
            content.push(json!({ "type": "text", "text": text }));
            Some(
                json!({
                    "type": "user",
                    "message": { "role": "user", "content": content }
                })
                .to_string(),
            )
        };

        let args = build_claude_cli_args(
            text,
            stdin_message.is_some(),
            perm_flag,
            model,
            workflow_opts,
            is_resume,
            &self.claude_session_id,
        );

        let mut cmd = Command::new(&self.program);
        cmd.args(&args)
            .current_dir(&self.cwd)
            .stdin(if stdin_message.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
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
        if let Some(message) = stdin_message {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| AppError::AgentError("Claude CLI stdin missing".into()))?;
            // Write off-thread so a large payload can't deadlock against an
            // undrained stdout pipe; dropping stdin signals end of input.
            thread::spawn(move || {
                let _ = stdin.write_all(message.as_bytes());
                let _ = stdin.write_all(b"\n");
            });
        }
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

        let turn_start = Instant::now();
        let last_activity_ms = Arc::new(AtomicU64::new(0));
        let saw_stdout = Arc::new(AtomicBool::new(false));
        let min_coalesce_seq = self.next_seq.load(Ordering::SeqCst);

        let stderr_buf = Arc::clone(&self.stderr_buffer);
        let last_activity_stderr = Arc::clone(&last_activity_ms);
        let conflict_stderr = Arc::clone(conflict);
        let conflict_stdout = Arc::clone(conflict);
        let stderr_handle = thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                last_activity_stderr
                    .store(turn_start.elapsed().as_millis() as u64, Ordering::SeqCst);
                note_session_id_conflict(&conflict_stderr, &line);
                if let Ok(mut buf) = stderr_buf.lock() {
                    buf.push_line(&line);
                }
            }
        });

        let events_arc = Arc::clone(&self.events);
        let next_seq = Arc::clone(&self.next_seq);
        let last_activity_stdout = Arc::clone(&last_activity_ms);
        let saw_stdout_reader = Arc::clone(&saw_stdout);
        let stdout_result = Arc::new(Mutex::new(None::<Value>));
        let stdout_result_ref = Arc::clone(&stdout_result);
        let auth_error = Arc::new(Mutex::new(None::<String>));
        let auth_error_ref = Arc::clone(&auth_error);
        let prompt_is_compact = is_compact_command(text);

        let stdout_handle = thread::spawn(move || {
            let reader = BufReader::new(stdout);
            let mut streamed_msg_ids: HashSet<String> = HashSet::new();
            let mut emitted_visible_output = false;
            let mut compact_error_msg: Option<String> = None;
            for line in reader.lines().map_while(Result::ok) {
                saw_stdout_reader.store(true, Ordering::SeqCst);
                last_activity_stdout
                    .store(turn_start.elapsed().as_millis() as u64, Ordering::SeqCst);
                note_session_id_conflict(&conflict_stdout, &line);
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
                    continue;
                };
                if val.get("type").and_then(|v| v.as_str()) == Some("system")
                    && val.get("subtype").and_then(|v| v.as_str()) == Some("status")
                    && val.get("compact_result").and_then(|v| v.as_str()) == Some("failed")
                {
                    if let Some(err) = val
                        .get("compact_error")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        compact_error_msg = Some(err.to_string());
                    }
                }
                if let Some(compact_ev) = extract_claude_compact_event(&val) {
                    push_coalesced_event(
                        &events_arc,
                        &next_seq,
                        u64::MAX,
                        CONTEXT_COMPACT_METHOD,
                        compact_ev,
                        MAX_EVENTS,
                    );
                    emitted_visible_output = true;
                }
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
                    push_coalesced_event(
                        &events_arc,
                        &next_seq,
                        u64::MAX,
                        "claude/usage",
                        usage_ev,
                        MAX_EVENTS,
                    );
                }
                for update in normalize_claude_event(&val, &mut streamed_msg_ids) {
                    if matches!(
                        update.get("sessionUpdate").and_then(|v| v.as_str()),
                        Some("agent_message_chunk" | "tool_call")
                    ) {
                        emitted_visible_output = true;
                    }
                    push_coalesced_event(
                        &events_arc,
                        &next_seq,
                        min_coalesce_seq,
                        "session/update",
                        json!({ "update": update }),
                        MAX_EVENTS,
                    );
                }
                if val.get("type").and_then(|v| v.as_str()) == Some("result")
                    && val.get("is_error").and_then(|v| v.as_bool()) != Some(true)
                    && !emitted_visible_output
                {
                    if let Some(res_text) = val
                        .get("result")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        push_coalesced_event(
                            &events_arc,
                            &next_seq,
                            min_coalesce_seq,
                            "session/update",
                            json!({
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": res_text }
                                }
                            }),
                            MAX_EVENTS,
                        );
                        emitted_visible_output = true;
                    } else if let Some(err_msg) = compact_error_msg.as_deref() {
                        push_coalesced_event(
                            &events_arc,
                            &next_seq,
                            min_coalesce_seq,
                            "session/update",
                            json!({
                                "update": {
                                    "sessionUpdate": "agent_message_chunk",
                                    "content": { "type": "text", "text": err_msg }
                                }
                            }),
                            MAX_EVENTS,
                        );
                        emitted_visible_output = true;
                    } else if prompt_is_compact
                        || val.get("local_command").and_then(|v| v.as_str()) == Some("compact")
                    {
                        push_coalesced_event(
                            &events_arc,
                            &next_seq,
                            u64::MAX,
                            CONTEXT_COMPACT_METHOD,
                            json!({
                                "trigger": "manual",
                                "message": format_compact_notice(None, None, false)
                            }),
                            MAX_EVENTS,
                        );
                        emitted_visible_output = true;
                    }
                }
            }
        });

        let exit_status = loop {
            // A stop that arrived before the process was registered.
            if self.cancel_requested.load(Ordering::SeqCst) {
                self.terminate_active_child();
            }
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
            let now_ms = turn_start.elapsed().as_millis() as u64;
            let last_ms = last_activity_ms.load(Ordering::SeqCst);
            // Once Claude has replied, a process that is still alive is
            // running background agents or shells it started; they can be
            // silent for a long time, so only Stop or closing the chat ends them.
            let replied = stdout_result.lock().map(|g| g.is_some()).unwrap_or(false);
            if !replied && Duration::from_millis(now_ms.saturating_sub(last_ms)) >= timeout {
                self.terminate_active_child();
                let _ = stdout_handle.join();
                let _ = stderr_handle.join();
                return Err(AppError::Timeout(format!(
                    "Claude CLI prompt timed out after {} ms of inactivity",
                    timeout.as_millis()
                )));
            }
            thread::sleep(Duration::from_millis(50));
        };

        let _ = stdout_handle.join();
        let _ = stderr_handle.join();

        if self.cancel_requested.swap(false, Ordering::SeqCst) {
            // Claude saves the conversation once it starts answering; resume it
            // next turn when any output arrived, otherwise reuse the fresh id.
            if saw_stdout.load(Ordering::SeqCst) || last_activity_ms.load(Ordering::SeqCst) > 0 {
                if let Ok(mut guard) = self.has_started_turn.lock() {
                    *guard = true;
                }
            }
            return Ok(json!({ "stopReason": "cancelled" }));
        }

        if let Some(err_msg) = auth_error.lock().ok().and_then(|g| g.clone()) {
            // An error `result` (usage limits, model credits, API errors) comes
            // after Claude saved the conversation under our id, so the next
            // turn must `--resume` it; `--session-id` would be "already in use".
            self.set_started_turn(true);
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

    /// Appends a client-side marker event (e.g. "stopped by you").
    pub fn push_local_event(&self, method: &str, payload: Value) {
        push_coalesced_event(
            &self.events,
            &self.next_seq,
            u64::MAX,
            method,
            payload,
            MAX_EVENTS,
        );
    }

    /// Stops the running turn by terminating the `claude` process group.
    /// `prompt` then returns `stopReason: "cancelled"`.
    pub fn cancel(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
        self.terminate_active_child();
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

/// Claude rejected the session id because our resume state was out of sync
/// with what it has saved on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionIdConflict {
    /// `--session-id` for a conversation Claude already saved.
    AlreadyInUse,
    /// `--resume` for a conversation Claude never saved.
    NotFound,
}

impl SessionIdConflict {
    fn detect(line: &str) -> Option<Self> {
        if line.contains("Session ID") && line.contains("is already in use") {
            Some(Self::AlreadyInUse)
        } else if line.contains("No conversation found with session ID") {
            Some(Self::NotFound)
        } else {
            None
        }
    }

    /// True when this conflict means the flag we sent was the wrong one.
    fn applies_to(self, was_resume: bool) -> bool {
        match self {
            Self::AlreadyInUse => !was_resume,
            Self::NotFound => was_resume,
        }
    }
}

fn note_session_id_conflict(slot: &Arc<Mutex<Option<SessionIdConflict>>>, line: &str) {
    if let Some(found) = SessionIdConflict::detect(line) {
        if let Ok(mut guard) = slot.lock() {
            guard.get_or_insert(found);
        }
    }
}

pub(crate) fn build_claude_cli_args(
    text: &str,
    uses_stdin: bool,
    perm_flag: &str,
    model: Option<&str>,
    workflow_opts: &ClaudeTurnWorkflowOptions,
    is_resume: bool,
    claude_session_id: &str,
) -> Vec<String> {
    let mut args = vec!["-p".to_string()];
    if uses_stdin {
        args.push("--input-format".to_string());
        args.push("stream-json".to_string());
    } else {
        args.push(text.to_string());
    }
    args.extend([
        "--output-format".to_string(),
        "stream-json".to_string(),
        "--verbose".to_string(),
        "--include-partial-messages".to_string(),
        "--permission-mode".to_string(),
        perm_flag.to_string(),
    ]);
    if let Some(m) = model
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "default")
    {
        args.push("--model".to_string());
        args.push(m.to_string());
    }
    if let Some(e) = workflow_opts
        .effort
        .as_deref()
        .map(str::trim)
        .filter(|e| !e.is_empty() && *e != "default")
    {
        args.push("--effort".to_string());
        args.push(e.to_string());
    }
    if let Some(fb) = workflow_opts
        .fallback_model
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty() && *m != "default")
    {
        args.push("--fallback-model".to_string());
        args.push(fb.to_string());
    }
    if let Some(sys) = workflow_opts
        .append_system_prompt
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        args.push("--append-system-prompt".to_string());
        args.push(sys.to_string());
    }
    if is_resume {
        args.push("--resume".to_string());
        args.push(claude_session_id.to_string());
    } else {
        args.push("--session-id".to_string());
        args.push(claude_session_id.to_string());
    }
    args
}

fn extract_claude_compact_event(val: &Value) -> Option<Value> {
    if val.get("type").and_then(|v| v.as_str()) != Some("system")
        || val.get("subtype").and_then(|v| v.as_str()) != Some("compact_boundary")
    {
        return None;
    }
    let meta = val.get("compact_metadata");
    let trigger = meta
        .and_then(|m| m.get("trigger"))
        .and_then(|v| v.as_str())
        .unwrap_or("manual");
    let pre_tokens = meta
        .and_then(|m| m.get("pre_tokens"))
        .and_then(|v| v.as_u64())
        .filter(|&n| n > 0);
    Some(json!({
        "trigger": trigger,
        "preTokens": pre_tokens,
        "message": format_compact_notice(pre_tokens, None, trigger == "auto"),
    }))
}

fn extract_local_command_stdout(text: &str) -> Option<String> {
    const OPEN: &str = "<local-command-stdout>";
    const CLOSE: &str = "</local-command-stdout>";
    let start = text.find(OPEN)? + OPEN.len();
    let rest = text.get(start..)?;
    let end = rest.find(CLOSE)?;
    let inner = rest[..end].trim();
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_string())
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
                            let mut update = json!({
                                "sessionUpdate": "tool_call",
                                "toolCallId": id,
                                "title": name,
                                "status": "in_progress"
                            });
                            // Full tool input (e.g. Edit old/new strings) so the UI can
                            // render file diffs for the agent's turn.
                            if let Some(input) = block.get("input").filter(|v| v.is_object()) {
                                update["rawInput"] = input.clone();
                            }
                            out.push(update);
                        }
                        _ => {}
                    }
                }
            }
            out
        }
        "user" => {
            let mut out = Vec::new();
            let content = val.get("message").and_then(|m| m.get("content"));
            if let Some(blocks) = content.and_then(|v| v.as_array()) {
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
            } else if let Some(content_str) = content.and_then(|v| v.as_str()) {
                if let Some(stdout_text) = extract_local_command_stdout(content_str) {
                    out.push(json!({
                        "sessionUpdate": "agent_message_chunk",
                        "content": { "type": "text", "text": stdout_text }
                    }));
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

    #[cfg(unix)]
    #[test]
    fn cancel_stops_a_running_turn_and_keeps_the_session_resumable() {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("fixtures/fake-agents/fake_claude_slow.sh");
        let cwd = script.parent().unwrap().to_path_buf();
        let client = Arc::new(ClaudeCliClient::new(&script, &cwd).expect("client"));
        let runner = Arc::clone(&client);
        let started = Instant::now();
        let handle = thread::spawn(move || {
            runner.prompt(
                "hi",
                &[],
                None,
                None,
                ApprovalMode::Ask,
                Duration::from_secs(60),
            )
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while client.events().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        client.cancel();
        let res = handle
            .join()
            .expect("join")
            .expect("cancelled turn is not an error");
        assert_eq!(res["stopReason"], "cancelled");
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(
            client.has_started_turn(),
            "output arrived, so the next turn resumes"
        );
        assert!(client.events().iter().any(|e| e.method == "session/update"));
    }

    #[cfg(unix)]
    #[test]
    fn silent_background_work_after_the_reply_is_not_timed_out() {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("fixtures/fake-agents/fake_claude_background.sh");
        let cwd = script.parent().unwrap().to_path_buf();
        let client = ClaudeCliClient::new(&script, &cwd).expect("client");
        // Idle limit far shorter than the silent background phase.
        let res = client
            .prompt(
                "hi",
                &[],
                None,
                None,
                ApprovalMode::Ask,
                Duration::from_millis(400),
            )
            .expect("not killed for inactivity after replying");
        assert_eq!(res["result"], "started a background agent");
    }

    #[cfg(unix)]
    fn session_tracking_client(resume_id: Option<&str>) -> (ClaudeCliClient, PathBuf) {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("fixtures/fake-agents/fake_claude_sessions.sh");
        let state = std::env::temp_dir().join(format!("nostd-fake-claude-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&state).unwrap();
        let env = vec![(
            "FAKE_CLAUDE_STATE".to_string(),
            state.to_string_lossy().into_owned(),
        )];
        let cwd = script.parent().unwrap().to_path_buf();
        let client = match resume_id {
            Some(id) => ClaudeCliClient::new_resumed(&script, &cwd, env, id, Vec::new()),
            None => ClaudeCliClient::new_with_env(&script, &cwd, env),
        }
        .expect("client");
        (client, state)
    }

    #[cfg(unix)]
    fn send(client: &ClaudeCliClient) -> Result<Value, AppError> {
        client.prompt(
            "hi",
            &[],
            None,
            None,
            ApprovalMode::Ask,
            Duration::from_secs(20),
        )
    }

    #[cfg(unix)]
    #[test]
    fn error_result_on_first_turn_still_resumes_next_turn() {
        let (client, state) = session_tracking_client(None);
        let err = send(&client).expect_err("first turn reports the error result");
        assert!(err.to_string().contains("Out of usage credits"));
        assert!(client.has_started_turn(), "Claude saved the session");
        let ok = send(&client).expect("second turn resumes instead of reusing --session-id");
        assert_eq!(ok["result"], "resumed ok");
        let _ = std::fs::remove_dir_all(state);
    }

    #[cfg(unix)]
    #[test]
    fn already_in_use_switches_to_resume_and_retries() {
        let (client, state) = session_tracking_client(None);
        // Claude has the session saved, but we think no turn has run yet.
        std::fs::write(state.join(client.claude_session_id()), "").unwrap();
        let ok = send(&client).expect("retried with --resume");
        assert_eq!(ok["result"], "resumed ok");
        assert!(client.has_started_turn());
        let _ = std::fs::remove_dir_all(state);
    }

    #[cfg(unix)]
    #[test]
    fn missing_conversation_on_resume_starts_it_with_session_id() {
        let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let (client, state) = session_tracking_client(Some(id));
        let err = send(&client).expect_err("fresh session gets the error result");
        assert!(err.to_string().contains("Out of usage credits"));
        assert!(state.join(id).exists(), "retried with --session-id");
        assert!(client.has_started_turn());
        let _ = std::fs::remove_dir_all(state);
    }

    #[test]
    fn detects_session_id_conflicts() {
        assert_eq!(
            SessionIdConflict::detect("Error: Session ID 50fc8cff is already in use."),
            Some(SessionIdConflict::AlreadyInUse)
        );
        assert_eq!(
            SessionIdConflict::detect("No conversation found with session ID: abc"),
            Some(SessionIdConflict::NotFound)
        );
        assert_eq!(SessionIdConflict::detect("rate limited"), None);
        assert!(SessionIdConflict::AlreadyInUse.applies_to(false));
        assert!(!SessionIdConflict::AlreadyInUse.applies_to(true));
        assert!(SessionIdConflict::NotFound.applies_to(true));
    }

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

    #[test]
    fn resumed_client_keeps_transcript_and_resumes_session_id() {
        let cwd = std::env::temp_dir();
        let prior = vec![
            AgentEvent {
                sequence: 4,
                method: "session/update".into(),
                payload: json!({}),
            },
            AgentEvent {
                sequence: 9,
                method: "claude/usage".into(),
                payload: json!({}),
            },
        ];
        let id = "0f8fad5b-d9cb-469f-a165-70867728950e";
        let client = ClaudeCliClient::new_resumed(Path::new("claude"), &cwd, Vec::new(), id, prior)
            .expect("resume");
        assert_eq!(client.claude_session_id(), id);
        assert!(client.has_started_turn());
        assert_eq!(client.events().len(), 2);
        assert_eq!(client.next_seq.load(Ordering::SeqCst), 10);

        // Only canonical UUIDs may reach the CLI as a --resume argument.
        assert!(ClaudeCliClient::new_resumed(
            Path::new("claude"),
            &cwd,
            Vec::new(),
            "--dangerous-flag",
            Vec::new()
        )
        .is_err());
    }

    #[test]
    fn tool_use_in_assistant_message_carries_raw_input() {
        let mut streamed = HashSet::new();
        let msg: Value = serde_json::from_str(
            r#"{"type":"assistant","message":{"id":"msg_2","content":[{"type":"tool_use","id":"tu_2","name":"Edit","input":{"file_path":"/w/a.ts","old_string":"a","new_string":"b"}}]}}"#,
        )
        .unwrap();
        let updates = normalize_claude_event(&msg, &mut streamed);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["rawInput"]["file_path"], "/w/a.ts");
        assert_eq!(updates[0]["rawInput"]["new_string"], "b");
    }

    #[test]
    fn extracts_claude_compact_boundary_events() {
        let manual: Value = serde_json::from_str(
            r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"manual","pre_tokens":142500}}"#,
        )
        .unwrap();
        let ev = extract_claude_compact_event(&manual).expect("manual compact");
        assert_eq!(ev["trigger"], "manual");
        assert_eq!(ev["preTokens"], 142500);
        assert_eq!(
            ev["message"],
            "Conversation compacted · 142.5k tokens before compaction"
        );

        let auto: Value = serde_json::from_str(
            r#"{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto"}}"#,
        )
        .unwrap();
        let auto_ev = extract_claude_compact_event(&auto).expect("auto compact");
        assert_eq!(auto_ev["trigger"], "auto");
        assert_eq!(auto_ev["message"], "Context auto-compacted");
    }

    #[test]
    fn normalizes_local_command_stdout_from_user_event() {
        let mut streamed = HashSet::new();
        let msg: Value = serde_json::from_str(
            r#"{"type":"user","message":{"role":"user","content":"<local-command-stdout>Compacted conversation</local-command-stdout>"}}"#,
        )
        .unwrap();
        let updates = normalize_claude_event(&msg, &mut streamed);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0]["sessionUpdate"], "agent_message_chunk");
        assert_eq!(updates[0]["content"]["text"], "Compacted conversation");
    }

    #[test]
    fn builds_workflow_flags_without_bare_or_system_override() {
        let opts = ClaudeTurnWorkflowOptions {
            effort: Some("low".into()),
            append_system_prompt: Some("Delegate read search to subagents.".into()),
            fallback_model: Some("sonnet".into()),
        };
        let args = build_claude_cli_args(
            "Explain main.rs",
            false,
            "acceptEdits",
            Some("opus"),
            &opts,
            false,
            "0f8fad5b-d9cb-469f-a165-70867728950e",
        );
        assert!(args.contains(&"--effort".to_string()));
        assert!(args.contains(&"low".to_string()));
        assert!(args.contains(&"--fallback-model".to_string()));
        assert!(args.contains(&"sonnet".to_string()));
        assert!(args.contains(&"--append-system-prompt".to_string()));
        assert!(!args.contains(&"--bare".to_string()));
        assert!(!args.contains(&"--system-prompt".to_string()));
    }
}
