use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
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

/// Client for one Claude Code chat. It keeps a single long-running
/// `claude -p --input-format stream-json --output-format stream-json` process
/// for the whole chat (like the Claude desktop app), writes each message to its
/// stdin, and normalizes the emitted events into `AgentEvent`
/// (`session/update`) records.
///
/// A turn ends with Claude's `result` line, but the process stays alive, so
/// background agents and shells Claude started keep running and may report
/// back later in a turn Claude starts on its own ("unsolicited" below).
pub struct ClaudeCliClient {
    program: PathBuf,
    cwd: PathBuf,
    extra_env: Vec<(String, String)>,
    claude_session_id: String,
    has_started_turn: Mutex<bool>,
    events: Arc<Mutex<Vec<AgentEvent>>>,
    next_seq: Arc<AtomicU64>,
    stderr_buffer: Arc<Mutex<BoundedStderrBuffer>>,
    live: Arc<Mutex<Option<LiveProcess>>>,
    /// How long a fully idle process is kept before it is ended.
    idle_limit: Duration,
    shared: Arc<Shared>,
    /// Serializes `prompt` calls; the process handles one message at a time.
    turn_gate: Mutex<()>,
    closed: Arc<AtomicBool>,
    cancel_requested: AtomicBool,
}

/// Called with `true` when Claude starts a turn by itself and `false` when
/// that turn ends.
pub type TurnListener = Arc<dyn Fn(bool) + Send + Sync>;

struct LiveProcess {
    child: Child,
    pid: u32,
    stdin: ChildStdin,
    /// Settings currently applied to the process.
    model: Option<String>,
    effort: Option<String>,
    perm: &'static str,
    next_request: u64,
}

/// State shared between the client and the process's reader threads.
struct Shared {
    state: Mutex<TurnState>,
    changed: Condvar,
    listener: Mutex<Option<TurnListener>>,
}

struct TurnState {
    /// Generation of the current process; stale reader threads ignore lines.
    generation: u64,
    /// A turn is in progress (between its first output and its `result`).
    turn_active: bool,
    /// The turn in progress was started by Claude, not by `prompt`.
    turn_unsolicited: bool,
    /// A `prompt` call wrote a message and waits for its `result`.
    awaiting: bool,
    results: u64,
    last_result: Option<Value>,
    /// Message of the last `is_error` result.
    last_error: Option<String>,
    conflict: Option<SessionIdConflict>,
    exited: bool,
    /// The stderr reader reached the end, so all of stderr was seen.
    stderr_closed: bool,
    /// Background tasks (agents, shells) Claude reports as running.
    background_tasks: usize,
    saw_output: bool,
    last_activity: Instant,
    min_coalesce_seq: u64,
    prompt_is_compact: bool,
}

impl Shared {
    fn new() -> Self {
        Self {
            state: Mutex::new(TurnState {
                generation: 0,
                turn_active: false,
                turn_unsolicited: false,
                awaiting: false,
                results: 0,
                last_result: None,
                last_error: None,
                conflict: None,
                exited: true,
                stderr_closed: true,
                background_tasks: 0,
                saw_output: false,
                last_activity: Instant::now(),
                min_coalesce_seq: 0,
                prompt_is_compact: false,
            }),
            changed: Condvar::new(),
            listener: Mutex::new(None),
        }
    }

    fn notify(&self, unsolicited_started: Option<bool>) {
        self.changed.notify_all();
        if let Some(started) = unsolicited_started {
            let listener = self.listener.lock().ok().and_then(|g| g.clone());
            if let Some(cb) = listener {
                cb(started);
            }
        }
    }
}

/// How long Stop waits for Claude to acknowledge an interrupt before the
/// process is ended instead.
const INTERRUPT_GRACE: Duration = Duration::from_secs(3);

/// A chat's process is ended after this long with nothing happening: no reply
/// in progress, no message waiting, no background tasks, no output. The next
/// message starts it again with `--resume`, so the chat just continues.
const CLAUDE_PROCESS_IDLE_LIMIT: Duration = Duration::from_secs(30 * 60);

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
            live: Arc::new(Mutex::new(None)),
            idle_limit: CLAUDE_PROCESS_IDLE_LIMIT,
            shared: Arc::new(Shared::new()),
            turn_gate: Mutex::new(()),
            closed: Arc::new(AtomicBool::new(false)),
            cancel_requested: AtomicBool::new(false),
        })
    }

    /// Rebuilds a client for a conversation from a previous app run: the
    /// process starts with `--resume <claude_session_id>` so Claude continues
    /// with its real context, and `prior_events` keep the transcript visible.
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

    #[cfg(test)]
    fn with_idle_limit(mut self, limit: Duration) -> Self {
        self.idle_limit = limit;
        self
    }

    /// Registers the callback for turns Claude starts by itself.
    pub fn set_turn_listener(&self, listener: TurnListener) {
        if let Ok(mut guard) = self.shared.listener.lock() {
            *guard = Some(listener);
        }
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

    /// True while the process is alive (between turns too).
    pub fn is_process_alive(&self) -> bool {
        self.shared.state.lock().map(|s| !s.exited).unwrap_or(false)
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
        let _gate = self
            .turn_gate
            .lock()
            .map_err(|_| AppError::AgentError("Claude turn lock poisoned".into()))?;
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

    fn lock_state(&self) -> Result<std::sync::MutexGuard<'_, TurnState>, AppError> {
        self.shared
            .state
            .lock()
            .map_err(|_| AppError::AgentError("Claude state lock poisoned".into()))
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
        let result = self.run_turn_inner(
            text,
            attachments,
            model,
            workflow_opts,
            approval_mode,
            timeout,
        );
        let conflict = self.shared.state.lock().ok().and_then(|s| s.conflict);
        (result, conflict)
    }

    fn run_turn_inner(
        &self,
        text: &str,
        attachments: &[PromptAttachment],
        model: Option<&str>,
        workflow_opts: &ClaudeTurnWorkflowOptions,
        approval_mode: ApprovalMode,
        timeout: Duration,
    ) -> Result<Value, AppError> {
        if self.closed.load(Ordering::SeqCst) {
            return Err(AppError::AgentError("Claude session is closed".into()));
        }
        self.cancel_requested.store(false, Ordering::SeqCst);
        let perm = match approval_mode {
            ApprovalMode::Ask => "acceptEdits",
            ApprovalMode::Auto => "bypassPermissions",
        };
        let model = normalized(model);
        let effort = normalized(workflow_opts.effort.as_deref());

        self.ensure_process(perm, model.as_deref(), effort.as_deref(), workflow_opts)?;

        // A turn Claude started by itself (a background agent reporting back)
        // finishes first; the message then goes in as its own turn.
        {
            let mut st = self.lock_state()?;
            while st.turn_active && !st.exited {
                if self.cancel_requested.swap(false, Ordering::SeqCst)
                    || self.closed.load(Ordering::SeqCst)
                {
                    return Ok(json!({ "stopReason": "cancelled" }));
                }
                if st.last_activity.elapsed() >= timeout {
                    // Nothing heard for a long time: don't wait on it forever.
                    st.turn_active = false;
                    st.turn_unsolicited = false;
                    break;
                }
                st = self
                    .shared
                    .changed
                    .wait_timeout(st, Duration::from_millis(100))
                    .map_err(|_| AppError::AgentError("Claude state lock poisoned".into()))?
                    .0;
            }
        }
        // The process may have exited while the other turn ran.
        self.ensure_process(perm, model.as_deref(), effort.as_deref(), workflow_opts)?;
        self.apply_settings(perm, model.as_deref(), effort.as_deref())?;

        let start_results = {
            let mut st = self.lock_state()?;
            st.awaiting = true;
            st.last_error = None;
            st.last_result = None;
            st.last_activity = Instant::now();
            st.min_coalesce_seq = self.next_seq.load(Ordering::SeqCst);
            st.prompt_is_compact = is_compact_command(text);
            st.results
        };
        let message = user_message(text, attachments);
        if let Err(err) = self.write_line(&message) {
            if let Ok(mut st) = self.shared.state.lock() {
                st.awaiting = false;
            }
            return Err(err);
        }

        let outcome = self.wait_for_result(start_results, timeout);
        if let Ok(mut st) = self.shared.state.lock() {
            st.awaiting = false;
        }
        outcome
    }

    fn wait_for_result(&self, start_results: u64, timeout: Duration) -> Result<Value, AppError> {
        let mut interrupt_sent_at: Option<Instant> = None;
        let mut st = self.lock_state()?;
        loop {
            if st.results > start_results {
                let result = st.last_result.clone();
                let error = st.last_error.clone();
                drop(st);
                // Claude saved the conversation once it answered, even with an
                // error result (usage limits, model credits), so the next start
                // must `--resume` it.
                self.set_started_turn(true);
                if self.cancel_requested.swap(false, Ordering::SeqCst) {
                    return Ok(json!({ "stopReason": "cancelled" }));
                }
                if let Some(msg) = error {
                    return Err(AppError::AgentError(msg));
                }
                return Ok(result.unwrap_or_else(|| json!({ "status": "completed" })));
            }
            if st.exited {
                // Let the stderr reader finish so a session-id conflict it
                // reports is seen before deciding whether to retry.
                let deadline = Instant::now() + Duration::from_secs(2);
                while !st.stderr_closed && Instant::now() < deadline {
                    st = self
                        .shared
                        .changed
                        .wait_timeout(st, Duration::from_millis(20))
                        .map_err(|_| AppError::AgentError("Claude state lock poisoned".into()))?
                        .0;
                }
                let saw_output = st.saw_output;
                drop(st);
                let status = self.reap_process();
                if self.cancel_requested.swap(false, Ordering::SeqCst) {
                    if saw_output {
                        self.set_started_turn(true);
                    }
                    return Ok(json!({ "stopReason": "cancelled" }));
                }
                if self.closed.load(Ordering::SeqCst) {
                    return Err(AppError::AgentError("Claude session was closed".into()));
                }
                let (stderr_preview, _, _) = self.stderr_snapshot();
                let detail = if !stderr_preview.trim().is_empty() {
                    stderr_preview
                } else if let Some(status) = status {
                    format!("Claude CLI exited with status {status}")
                } else {
                    "Claude CLI exited before replying".to_string()
                };
                return Err(AppError::AgentError(detail));
            }
            if self.closed.load(Ordering::SeqCst) {
                drop(st);
                self.terminate_process();
                return Err(AppError::AgentError("Claude session was closed".into()));
            }
            if self.cancel_requested.load(Ordering::SeqCst) {
                match interrupt_sent_at {
                    None => {
                        drop(st);
                        let _ = self.send_control(json!({ "subtype": "interrupt" }));
                        interrupt_sent_at = Some(Instant::now());
                        st = self.lock_state()?;
                        continue;
                    }
                    Some(at) if at.elapsed() >= INTERRUPT_GRACE => {
                        // Claude didn't stop the turn: end the process. The
                        // next message starts a new one with `--resume`.
                        drop(st);
                        self.terminate_process();
                        st = self.lock_state()?;
                        continue;
                    }
                    Some(_) => {}
                }
            } else if st.last_activity.elapsed() >= timeout {
                drop(st);
                self.terminate_process();
                return Err(AppError::Timeout(format!(
                    "Claude CLI prompt timed out after {} ms of inactivity",
                    timeout.as_millis()
                )));
            }
            st = self
                .shared
                .changed
                .wait_timeout(st, Duration::from_millis(50))
                .map_err(|_| AppError::AgentError("Claude state lock poisoned".into()))?
                .0;
        }
    }

    /// Starts the process if none is running.
    fn ensure_process(
        &self,
        perm: &'static str,
        model: Option<&str>,
        effort: Option<&str>,
        workflow_opts: &ClaudeTurnWorkflowOptions,
    ) -> Result<(), AppError> {
        let mut live = self
            .live
            .lock()
            .map_err(|_| AppError::AgentError("Claude process lock poisoned".into()))?;
        if live.is_some() && self.is_process_alive() {
            return Ok(());
        }
        if let Some(old) = live.take() {
            reap(old);
        }

        let args = build_claude_cli_args(
            perm,
            model,
            effort,
            workflow_opts,
            self.has_started_turn(),
            &self.claude_session_id,
        );
        let mut cmd = Command::new(&self.program);
        cmd.args(&args)
            .current_dir(&self.cwd)
            .stdin(Stdio::piped())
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
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| AppError::AgentError("Claude CLI stdin missing".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AppError::AgentError("Claude CLI stdout missing".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| AppError::AgentError("Claude CLI stderr missing".into()))?;

        let generation = {
            let mut st = self.lock_state()?;
            st.generation += 1;
            st.turn_active = false;
            st.turn_unsolicited = false;
            st.conflict = None;
            st.exited = false;
            st.stderr_closed = false;
            st.background_tasks = 0;
            st.saw_output = false;
            st.last_activity = Instant::now();
            st.generation
        };
        self.spawn_readers(generation, stdout, stderr);
        self.spawn_idle_watchdog(generation);
        *live = Some(LiveProcess {
            child,
            pid,
            stdin,
            model: model.map(ToString::to_string),
            effort: effort.map(ToString::to_string),
            perm,
            next_request: 1,
        });
        Ok(())
    }

    /// Switches model, effort and permission mode on the running process.
    fn apply_settings(
        &self,
        perm: &'static str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<(), AppError> {
        let (model_changed, effort_changed, perm_changed) = {
            let live = self
                .live
                .lock()
                .map_err(|_| AppError::AgentError("Claude process lock poisoned".into()))?;
            let Some(proc_entry) = live.as_ref() else {
                return Ok(());
            };
            (
                proc_entry.model.as_deref() != model,
                proc_entry.effort.as_deref() != effort,
                proc_entry.perm != perm,
            )
        };
        if model_changed {
            self.send_control(json!({ "subtype": "set_model", "model": model }))?;
        }
        if effort_changed {
            self.send_control(json!({
                "subtype": "apply_flag_settings",
                "settings": { "effortLevel": effort }
            }))?;
        }
        if perm_changed {
            self.send_control(json!({ "subtype": "set_permission_mode", "mode": perm }))?;
        }
        if let Ok(mut live) = self.live.lock() {
            if let Some(proc_entry) = live.as_mut() {
                proc_entry.model = model.map(ToString::to_string);
                proc_entry.effort = effort.map(ToString::to_string);
                proc_entry.perm = perm;
            }
        }
        Ok(())
    }

    fn send_control(&self, request: Value) -> Result<(), AppError> {
        let id = {
            let mut live = self
                .live
                .lock()
                .map_err(|_| AppError::AgentError("Claude process lock poisoned".into()))?;
            let Some(proc_entry) = live.as_mut() else {
                return Ok(());
            };
            let id = proc_entry.next_request;
            proc_entry.next_request += 1;
            id
        };
        self.write_line(
            &json!({
                "type": "control_request",
                "request_id": format!("nostd-{id}"),
                "request": request,
            })
            .to_string(),
        )
    }

    fn write_line(&self, line: &str) -> Result<(), AppError> {
        let mut live = self
            .live
            .lock()
            .map_err(|_| AppError::AgentError("Claude process lock poisoned".into()))?;
        let Some(proc_entry) = live.as_mut() else {
            return Err(AppError::AgentError("Claude CLI is not running".into()));
        };
        proc_entry
            .stdin
            .write_all(line.as_bytes())
            .and_then(|_| proc_entry.stdin.write_all(b"\n"))
            .and_then(|_| proc_entry.stdin.flush())
            .map_err(|e| AppError::AgentError(format!("Failed to write to Claude CLI: {e}")))
    }

    /// Ends this process once it has been fully idle for `idle_limit`, to
    /// free its memory. Never while a reply, a message or a background task
    /// is in progress.
    fn spawn_idle_watchdog(&self, generation: u64) {
        let shared = Arc::clone(&self.shared);
        let live = Arc::clone(&self.live);
        let limit = self.idle_limit;
        let tick = (limit / 4).clamp(Duration::from_millis(20), Duration::from_secs(30));
        thread::spawn(move || loop {
            let Ok(st) = shared.state.lock() else {
                return;
            };
            let Ok((st, _)) = shared.changed.wait_timeout(st, tick) else {
                return;
            };
            if st.generation != generation || st.exited {
                return;
            }
            let idle = !st.turn_active
                && !st.awaiting
                && st.background_tasks == 0
                && st.last_activity.elapsed() >= limit;
            drop(st);
            if !idle {
                continue;
            }
            let taken = live.lock().ok().and_then(|mut g| g.take());
            if let Some(proc_entry) = taken {
                // Closing stdin lets Claude exit cleanly; `reap` ends it if not.
                reap(proc_entry);
            }
            return;
        });
    }

    fn spawn_readers(&self, generation: u64, stdout: ChildStdout, stderr: ChildStderr) {
        let shared_err = Arc::clone(&self.shared);
        let stderr_buf = Arc::clone(&self.stderr_buffer);
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                if let Ok(mut st) = shared_err.state.lock() {
                    if st.generation != generation {
                        return;
                    }
                    st.last_activity = Instant::now();
                    if let Some(found) = SessionIdConflict::detect(&line) {
                        st.conflict.get_or_insert(found);
                    }
                }
                if let Ok(mut buf) = stderr_buf.lock() {
                    buf.push_line(&line);
                }
            }
            if let Ok(mut st) = shared_err.state.lock() {
                if st.generation == generation {
                    st.stderr_closed = true;
                }
            }
            shared_err.changed.notify_all();
        });

        let shared = Arc::clone(&self.shared);
        let events = Arc::clone(&self.events);
        let next_seq = Arc::clone(&self.next_seq);
        thread::spawn(move || {
            let mut parser = TurnParser::default();
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                let parsed = serde_json::from_str::<Value>(trimmed).ok();
                let kind = parsed
                    .as_ref()
                    .and_then(|v| v.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let mut change = None;
                let snapshot = {
                    let Ok(mut st) = shared.state.lock() else {
                        return;
                    };
                    if st.generation != generation {
                        return;
                    }
                    st.last_activity = Instant::now();
                    st.saw_output = true;
                    if let Some(found) = SessionIdConflict::detect(trimmed) {
                        st.conflict.get_or_insert(found);
                    }
                    if let Some(tasks) = background_task_count(parsed.as_ref()) {
                        st.background_tasks = tasks;
                    }
                    if parsed.is_none() || kind == "control_response" || kind == "control_request" {
                        None
                    } else {
                        if !st.turn_active && starts_turn(parsed.as_ref()) {
                            st.turn_active = true;
                            st.turn_unsolicited = !st.awaiting;
                            if st.turn_unsolicited {
                                st.min_coalesce_seq = next_seq.load(Ordering::SeqCst);
                                st.prompt_is_compact = false;
                                change = Some(true);
                            }
                        }
                        Some((st.min_coalesce_seq, st.prompt_is_compact))
                    }
                };
                let (Some(val), Some((min_seq, is_compact))) = (parsed, snapshot) else {
                    shared.changed.notify_all();
                    continue;
                };
                parser.handle(&val, &events, &next_seq, min_seq, is_compact);
                if kind == "result" {
                    let Ok(mut st) = shared.state.lock() else {
                        return;
                    };
                    if st.turn_unsolicited || (!st.turn_active && !st.awaiting) {
                        change = Some(false);
                    }
                    st.turn_active = false;
                    st.turn_unsolicited = false;
                    st.results += 1;
                    st.last_error = (val.get("is_error").and_then(|v| v.as_bool()) == Some(true))
                        .then(|| {
                            val.get("result")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Claude CLI error")
                                .to_string()
                        });
                    st.last_result = Some(val);
                    parser = TurnParser::default();
                }
                shared.notify(change);
            }
            let ended_unsolicited = {
                let Ok(mut st) = shared.state.lock() else {
                    return;
                };
                if st.generation != generation {
                    return;
                }
                st.exited = true;
                let was = st.turn_active && st.turn_unsolicited;
                st.turn_active = false;
                st.turn_unsolicited = false;
                was
            };
            shared.notify(ended_unsolicited.then_some(false));
        });
    }

    /// Waits briefly for the exited process and returns its status.
    fn reap_process(&self) -> Option<std::process::ExitStatus> {
        let taken = self.live.lock().ok().and_then(|mut g| g.take())?;
        reap(taken)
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

    /// Stops the running turn with an `interrupt` request (the process and
    /// its background agents keep running). If Claude doesn't stop within a
    /// few seconds, the process is ended. `prompt` then returns
    /// `stopReason: "cancelled"`. Also stops a turn Claude started by itself.
    pub fn cancel(&self) {
        self.cancel_requested.store(true, Ordering::SeqCst);
        let awaiting = self
            .shared
            .state
            .lock()
            .map(|s| s.awaiting)
            .unwrap_or(false);
        if !awaiting {
            // No prompt is waiting to handle it: interrupt directly.
            let _ = self.send_control(json!({ "subtype": "interrupt" }));
            self.cancel_requested.store(false, Ordering::SeqCst);
        }
        self.shared.changed.notify_all();
    }

    /// Ends the process and everything it started (closing the chat).
    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.terminate_process();
        self.shared.changed.notify_all();
    }

    fn terminate_process(&self) {
        let taken = self.live.lock().ok().and_then(|mut g| g.take());
        if let Some(proc_entry) = taken {
            terminate(proc_entry);
        }
    }
}

impl Drop for ClaudeCliClient {
    fn drop(&mut self) {
        self.terminate_process();
    }
}

/// Number of running background tasks when `val` is Claude's
/// `background_tasks_changed` event (it always carries the full list).
fn background_task_count(val: Option<&Value>) -> Option<usize> {
    let val = val?;
    if val.get("type").and_then(|v| v.as_str()) != Some("system")
        || val.get("subtype").and_then(|v| v.as_str()) != Some("background_tasks_changed")
    {
        return None;
    }
    Some(
        val.get("tasks")
            .and_then(|t| t.as_array())
            .map_or(0, Vec::len),
    )
}

/// Lines that begin a turn. Anything else Claude prints between turns
/// (status, hooks) doesn't.
fn starts_turn(val: Option<&Value>) -> bool {
    let Some(val) = val else {
        return false;
    };
    match val.get("type").and_then(|v| v.as_str()).unwrap_or("") {
        "assistant" | "stream_event" | "user" => true,
        "system" => val.get("subtype").and_then(|v| v.as_str()) == Some("init"),
        _ => false,
    }
}

fn normalized(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty() && *v != "default")
        .map(ToString::to_string)
}

/// One stream-json user message: the text plus native image/document blocks.
fn user_message(text: &str, attachments: &[PromptAttachment]) -> String {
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
    json!({
        "type": "user",
        "message": { "role": "user", "content": content }
    })
    .to_string()
}

fn reap(mut proc_entry: LiveProcess) -> Option<std::process::ExitStatus> {
    drop(proc_entry.stdin);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match proc_entry.child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = proc_entry.child.kill();
                return proc_entry.child.wait().ok();
            }
        }
    }
}

/// Ends the process group: Claude and everything it started.
fn terminate(mut proc_entry: LiveProcess) {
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
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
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

/// Per-turn parsing state; reset after each `result`.
#[derive(Default)]
struct TurnParser {
    streamed_msg_ids: HashSet<String>,
    emitted_visible_output: bool,
    compact_error_msg: Option<String>,
}

impl TurnParser {
    fn handle(
        &mut self,
        val: &Value,
        events: &Arc<Mutex<Vec<AgentEvent>>>,
        next_seq: &Arc<AtomicU64>,
        min_coalesce_seq: u64,
        prompt_is_compact: bool,
    ) {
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
                self.compact_error_msg = Some(err.to_string());
            }
        }
        if let Some(compact_ev) = extract_claude_compact_event(val) {
            push_coalesced_event(
                events,
                next_seq,
                u64::MAX,
                CONTEXT_COMPACT_METHOD,
                compact_ev,
                MAX_EVENTS,
            );
            self.emitted_visible_output = true;
        }
        if let Some(usage_ev) = extract_claude_usage_event(val) {
            push_coalesced_event(
                events,
                next_seq,
                u64::MAX,
                "claude/usage",
                usage_ev,
                MAX_EVENTS,
            );
        }
        for update in normalize_claude_event(val, &mut self.streamed_msg_ids) {
            if matches!(
                update.get("sessionUpdate").and_then(|v| v.as_str()),
                Some("agent_message_chunk" | "tool_call")
            ) {
                self.emitted_visible_output = true;
            }
            push_coalesced_event(
                events,
                next_seq,
                min_coalesce_seq,
                "session/update",
                json!({ "update": update }),
                MAX_EVENTS,
            );
        }
        if val.get("type").and_then(|v| v.as_str()) != Some("result")
            || val.get("is_error").and_then(|v| v.as_bool()) == Some(true)
            || self.emitted_visible_output
        {
            return;
        }
        let text_event = |text: &str| {
            json!({
                "update": {
                    "sessionUpdate": "agent_message_chunk",
                    "content": { "type": "text", "text": text }
                }
            })
        };
        if let Some(res_text) = val
            .get("result")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            push_coalesced_event(
                events,
                next_seq,
                min_coalesce_seq,
                "session/update",
                text_event(res_text),
                MAX_EVENTS,
            );
        } else if let Some(err_msg) = self.compact_error_msg.as_deref() {
            push_coalesced_event(
                events,
                next_seq,
                min_coalesce_seq,
                "session/update",
                text_event(err_msg),
                MAX_EVENTS,
            );
        } else if prompt_is_compact
            || val.get("local_command").and_then(|v| v.as_str()) == Some("compact")
        {
            push_coalesced_event(
                events,
                next_seq,
                u64::MAX,
                CONTEXT_COMPACT_METHOD,
                json!({
                    "trigger": "manual",
                    "message": format_compact_notice(None, None, false)
                }),
                MAX_EVENTS,
            );
        }
        self.emitted_visible_output = true;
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

/// Arguments for the chat's long-running process. Model, effort and
/// permission mode can change later through control requests; bypass is
/// allowed up front so "Auto" approval can be switched on mid-chat.
pub(crate) fn build_claude_cli_args(
    perm_flag: &str,
    model: Option<&str>,
    effort: Option<&str>,
    workflow_opts: &ClaudeTurnWorkflowOptions,
    is_resume: bool,
    claude_session_id: &str,
) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        "--permission-mode",
        perm_flag,
        "--allow-dangerously-skip-permissions",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    if let Some(m) = normalized(model) {
        args.push("--model".to_string());
        args.push(m);
    }
    if let Some(e) = normalized(effort) {
        args.push("--effort".to_string());
        args.push(e);
    }
    if let Some(fb) = normalized(workflow_opts.fallback_model.as_deref()) {
        args.push("--fallback-model".to_string());
        args.push(fb);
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
    } else {
        args.push("--session-id".to_string());
    }
    args.push(claude_session_id.to_string());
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
        assert!(
            started.elapsed() < INTERRUPT_GRACE,
            "Claude acknowledged the interrupt, so nothing was killed"
        );
        assert!(
            client.is_process_alive(),
            "Stop ends the turn, not the process (background agents keep running)"
        );
        assert!(
            client.has_started_turn(),
            "output arrived, so the next turn resumes"
        );
        assert!(client.events().iter().any(|e| e.method == "session/update"));
        client.shutdown();
        assert!(!client.is_process_alive());
    }

    #[cfg(unix)]
    #[test]
    fn keeps_one_process_and_shows_turns_claude_starts_itself() {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("fixtures/fake-agents/fake_claude_background.sh");
        let cwd = script.parent().unwrap().to_path_buf();
        let client = ClaudeCliClient::new(&script, &cwd).expect("client");
        let seen = Arc::new(Mutex::new(Vec::<bool>::new()));
        let seen_ref = Arc::clone(&seen);
        client.set_turn_listener(Arc::new(move |started| {
            seen_ref.lock().unwrap().push(started);
        }));

        // The reply comes back right away; the process keeps running.
        let res = client
            .prompt(
                "hi",
                &[],
                Some("opus"),
                None,
                ApprovalMode::Ask,
                Duration::from_secs(20),
            )
            .expect("first reply");
        assert_eq!(res["result"], "started a background agent");
        assert!(client.is_process_alive());

        // A second later Claude reports back in a turn it starts by itself.
        let deadline = Instant::now() + Duration::from_secs(5);
        while seen.lock().unwrap().len() < 2 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(*seen.lock().unwrap(), vec![true, false]);
        let texts: Vec<String> = client
            .events()
            .iter()
            .filter_map(|e| {
                e.payload["update"]["content"]["text"]
                    .as_str()
                    .map(ToString::to_string)
            })
            .collect();
        assert!(texts
            .iter()
            .any(|t| t.contains("Background agent finished")));

        // The next message goes to the same process; a model change is sent
        // as a control request instead of restarting it.
        let res = client
            .prompt(
                "again",
                &[],
                Some("sonnet"),
                Some("high"),
                ApprovalMode::Auto,
                Duration::from_secs(20),
            )
            .expect("second reply");
        assert_eq!(res["result"], "started a background agent");
        let (stderr, _, _) = client.stderr_snapshot();
        assert!(stderr.contains(r#""subtype":"set_model""#) && stderr.contains("sonnet"));
        assert!(stderr.contains(r#""effortLevel":"high""#));
        assert!(stderr.contains(r#""mode":"bypassPermissions""#));
        client.shutdown();
    }

    /// Talks to the real `claude` CLI (uses a little of the signed-in
    /// account's quota). Run with:
    /// `NOSTD_REAL_CLAUDE=$(which claude) cargo test real_claude -- --ignored`
    #[test]
    #[ignore]
    fn real_claude_keeps_one_process_across_turns() {
        let Ok(bin) = std::env::var("NOSTD_REAL_CLAUDE") else {
            return;
        };
        let cwd = std::env::temp_dir();
        let client = ClaudeCliClient::new(Path::new(&bin), &cwd).expect("client");
        let send = |text: &str, model: &str, effort: &str| {
            client.prompt(
                text,
                &[],
                Some(model),
                Some(effort),
                ApprovalMode::Ask,
                Duration::from_secs(120),
            )
        };
        let one = send("Reply with just the word: one", "haiku", "low").expect("turn 1");
        assert_eq!(one["result"].as_str().map(str::trim), Some("one"));
        assert!(client.is_process_alive());
        let two = send("Reply with just the word: two", "sonnet", "medium").expect("turn 2");
        assert_eq!(two["result"].as_str().map(str::trim), Some("two"));
        assert!(client.is_process_alive(), "same process for the next turn");
        let usage: Vec<String> = client
            .events()
            .iter()
            .filter(|e| e.method == "claude/usage")
            .filter_map(|e| e.payload["model"].as_str().map(ToString::to_string))
            .collect();
        assert!(
            usage.iter().any(|m| m.contains("sonnet")),
            "model switched live: {usage:?}"
        );
        // Slash commands go through stdin too.
        send("/cost", "sonnet", "medium").expect("slash command");
        assert!(client.is_process_alive());

        // Stop interrupts a long reply without ending the process.
        let client = Arc::new(client);
        let runner = Arc::clone(&client);
        let handle = thread::spawn(move || {
            runner.prompt(
                "Count from 1 to 400, one number per line.",
                &[],
                Some("haiku"),
                Some("low"),
                ApprovalMode::Ask,
                Duration::from_secs(120),
            )
        });
        thread::sleep(Duration::from_secs(3));
        let stopped_at = Instant::now();
        client.cancel();
        let res = handle.join().expect("join").expect("stopped turn");
        assert_eq!(res["stopReason"], "cancelled");
        assert!(
            stopped_at.elapsed() < INTERRUPT_GRACE,
            "Claude honoured the interrupt"
        );
        assert!(client.is_process_alive(), "process survives Stop");
        let after = client
            .prompt(
                "Reply with just the word: three",
                &[],
                Some("haiku"),
                Some("low"),
                ApprovalMode::Ask,
                Duration::from_secs(120),
            )
            .expect("turn after stop");
        assert_eq!(after["result"].as_str().map(str::trim), Some("three"));
        client.shutdown();
    }

    #[cfg(unix)]
    fn tasks_client(limit: Duration) -> ClaudeCliClient {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("repo root")
            .join("fixtures/fake-agents/fake_claude_tasks.sh");
        let cwd = script.parent().unwrap().to_path_buf();
        ClaudeCliClient::new(&script, &cwd)
            .expect("client")
            .with_idle_limit(limit)
    }

    #[cfg(unix)]
    fn wait_until(deadline: Duration, cond: impl Fn() -> bool) -> bool {
        let end = Instant::now() + deadline;
        while Instant::now() < end {
            if cond() {
                return true;
            }
            thread::sleep(Duration::from_millis(20));
        }
        cond()
    }

    #[cfg(unix)]
    #[test]
    fn idle_process_is_ended_and_the_next_message_resumes() {
        let client = tasks_client(Duration::from_millis(300));
        let first = send(&client).expect("first reply");
        assert_eq!(first["result"], "ok");
        assert!(client.is_process_alive());
        assert!(
            wait_until(Duration::from_secs(3), || !client.is_process_alive()),
            "ended after being idle"
        );
        let again = send(&client).expect("next message starts it again");
        assert_eq!(again["result"], "ok");
        assert!(client.is_process_alive());
        client.shutdown();
    }

    #[cfg(unix)]
    #[test]
    fn running_background_task_keeps_the_process() {
        let client = tasks_client(Duration::from_millis(300));
        let res = client
            .prompt(
                "start-bg",
                &[],
                None,
                None,
                ApprovalMode::Ask,
                Duration::from_secs(20),
            )
            .expect("reply");
        assert_eq!(res["result"], "started");
        // Well past the idle limit, but a background task is still running.
        thread::sleep(Duration::from_millis(800));
        assert!(
            client.is_process_alive(),
            "kept while a background task runs"
        );
        // The task ends at ~1 s; the process is ended once idle after that.
        assert!(
            wait_until(Duration::from_secs(4), || !client.is_process_alive()),
            "ended once the task finished and it sat idle"
        );
        client.shutdown();
    }

    #[test]
    fn counts_background_tasks_from_claude_events() {
        let changed = json!({
            "type": "system",
            "subtype": "background_tasks_changed",
            "tasks": [{ "task_id": "a" }, { "task_id": "b" }]
        });
        assert_eq!(background_task_count(Some(&changed)), Some(2));
        let empty = json!({ "type": "system", "subtype": "background_tasks_changed", "tasks": [] });
        assert_eq!(background_task_count(Some(&empty)), Some(0));
        let other = json!({ "type": "system", "subtype": "init" });
        assert_eq!(background_task_count(Some(&other)), None);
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
            "acceptEdits",
            Some("opus"),
            opts.effort.as_deref(),
            &opts,
            false,
            "0f8fad5b-d9cb-469f-a165-70867728950e",
        );
        assert!(args
            .windows(2)
            .any(|w| w == ["--input-format", "stream-json"]));
        assert!(args.contains(&"--allow-dangerously-skip-permissions".to_string()));
        assert!(args.windows(2).any(|w| w[0] == "--session-id"));
        assert!(args.contains(&"--effort".to_string()));
        assert!(args.contains(&"low".to_string()));
        assert!(args.contains(&"--fallback-model".to_string()));
        assert!(args.contains(&"sonnet".to_string()));
        assert!(args.contains(&"--append-system-prompt".to_string()));
        assert!(!args.contains(&"--bare".to_string()));
        assert!(!args.contains(&"--system-prompt".to_string()));
    }
}
