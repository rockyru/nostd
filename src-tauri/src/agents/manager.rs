use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::agents::acp::AcpClient;
use crate::agents::claude_cli::ClaudeCliClient;
use crate::agents::codex_app_server::CodexAppServerClient;
use crate::agents::http_provider::HttpProviderClient;
use crate::agents::prompt_input::{
    validate_prompt_attachments, validate_prompt_text, PromptAttachment,
};
use crate::agents::protocol::{
    AgentEvent, ApprovalMode, BillingMode, PermissionDecision, PermissionRequest, Provider,
    SessionState,
};
use crate::agents::providers::resolve_provider_binary;
use crate::agents::workflow::{
    pick_antigravity_orchestrator_model, resolve_claude_turn_options, resolve_codex_turn_effort,
    AgentWorkflowConfig,
};
use crate::error::AppError;

/// Set on every agent process to its chat id, and so inherited by everything
/// the agent starts. Ending the chat ends those processes too, including dev
/// servers it detached from its process group.
pub(crate) const SESSION_ENV_VAR: &str = "NOSTD_AGENT_SESSION";
/// How long processes an ended chat left running get to exit before SIGKILL.
const SESSION_PROCESS_GRACE: Duration = Duration::from_secs(2);

const ACP_INIT_TIMEOUT: Duration = Duration::from_secs(15);
const ACP_PROMPT_TIMEOUT: Duration = Duration::from_secs(300);
/// Claude Code prints nothing while a tool runs, and its Bash tool allows
/// commands of up to 10 minutes, so wait longer than that before giving up.
const CLAUDE_IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const PERMISSION_WAIT_TIMEOUT: Duration = Duration::from_secs(300);
/// Approval wait for a chat shared with a phone that may approve (ADR 0004).
const REMOTE_PERMISSION_WAIT_TIMEOUT: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPermissionItem {
    pub session_id: String,
    pub request_id: Value,
    pub tool_name: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionSummary {
    pub id: String,
    pub provider: Provider,
    pub billing_mode: BillingMode,
    pub approval_mode: ApprovalMode,
    pub state: SessionState,
    pub remote_session_id: Option<String>,
    pub auth_methods: Vec<String>,
    pub agent_name: Option<String>,
    pub agent_version: Option<String>,
    pub last_error: Option<String>,
    /// The user shared this chat with paired phones (ADR 0004). Off until
    /// they opt in, and not kept across restarts.
    pub remote_shared: bool,
    /// Directory the agent process runs in (workspace root or an isolated worktree).
    pub workdir: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionDetail {
    pub summary: AgentSessionSummary,
    pub events: Vec<AgentEvent>,
    pub pending_permissions: Vec<PendingPermissionItem>,
    pub stderr_preview: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPromptResult {
    pub session_id: String,
    pub state: SessionState,
    pub result: Value,
}

/// A conversation saved by a previous app run, to be reopened.
pub struct RestoreSpec {
    /// Local session id; kept so the frontend's saved prompts still line up.
    pub session_id: String,
    pub remote_session_id: String,
    pub events: Vec<AgentEvent>,
}

/// What gets persisted for a live session.
pub struct SessionSnapshot {
    pub provider: Provider,
    pub remote_session_id: String,
    pub events: Vec<AgentEvent>,
    pub workdir: String,
}

/// Marker event telling the UI the agent's context restarted (the old
/// transcript is kept for reference only, so usage counters must reset).
pub const CONTEXT_RESET_METHOD: &str = "nostd/context-reset";
pub use crate::agents::acp::CONTEXT_COMPACT_METHOD;
/// Marker event: the user stopped the turn (the reply above it is partial).
pub const TURN_STOPPED_METHOD: &str = "nostd/turn-stopped";

struct PendingApprovalEntry {
    item: PendingPermissionItem,
    tx: mpsc::Sender<PermissionDecision>,
}

#[derive(Clone)]
enum SessionBackend {
    Acp(Arc<AcpClient>),
    ClaudeCli(Arc<ClaudeCliClient>),
    Codex(Arc<CodexAppServerClient>),
    Http(Arc<HttpProviderClient>),
}

impl SessionBackend {
    fn events_and_stderr(&self) -> (Vec<AgentEvent>, String) {
        match self {
            Self::Acp(c) => (c.events(), c.stderr_snapshot().0),
            Self::ClaudeCli(c) => (c.events(), c.stderr_snapshot().0),
            Self::Codex(c) => (c.events(), c.stderr_snapshot()),
            Self::Http(c) => (c.events(), c.stderr_snapshot()),
        }
    }

    /// Sequence of the newest event, or 0 when there is none.
    fn last_sequence(&self) -> u64 {
        self.events_and_stderr()
            .0
            .last()
            .map(|e| e.sequence)
            .unwrap_or(0)
    }

    fn push_local_event(&self, method: &str, payload: Value) {
        match self {
            Self::Acp(c) => c.push_local_event(method, payload),
            Self::ClaudeCli(c) => c.push_local_event(method, payload),
            Self::Codex(c) => c.push_local_event(method, payload),
            Self::Http(c) => c.push_local_event(method, payload),
        }
    }

    fn shutdown(&self) {
        match self {
            Self::Acp(c) => c.shutdown(),
            Self::ClaudeCli(c) => c.shutdown(),
            Self::Codex(c) => c.shutdown(),
            Self::Http(c) => c.shutdown(),
        }
    }
}

struct ManagedSessionInner {
    backend: Option<SessionBackend>,
    approval_mode: ApprovalMode,
    always_allowed_tools: HashSet<String>,
    state: SessionState,
    remote_session_id: Option<String>,
    auth_methods: Vec<String>,
    agent_name: Option<String>,
    agent_version: Option<String>,
    last_error: Option<String>,
    pending_permissions: Vec<PendingApprovalEntry>,
    /// A `send_prompt` call is running (as opposed to a turn the agent
    /// started by itself, e.g. a Claude background agent reporting back).
    prompt_in_flight: bool,
    /// The user's prompts (not part of the agent event log), so clients other
    /// than the desktop UI, e.g. a paired phone (ADR 0004), can show them.
    prompt_log: PromptLog,
    /// Visible to paired phones (ADR 0004); per chat, opt-in.
    remote_shared: bool,
    /// Model and effort of the last prompt, reused for prompts sent from a
    /// phone so they run like the desktop's.
    last_model: Option<String>,
    last_effort: Option<String>,
}

/// Prompts kept per session for remote clients; older ones are dropped.
const MAX_PROMPT_LOG: usize = 200;
/// Per-prompt cap (attached file contents can make prompts very long).
const MAX_PROMPT_LOG_CHARS: usize = 4_000;

/// A user prompt and the last event sequence before it was sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptLogEntry {
    /// Increases by one per prompt in this session; clients page by it.
    pub id: u64,
    pub after_sequence: u64,
    pub text: String,
}

#[derive(Debug, Default)]
struct PromptLog {
    entries: VecDeque<PromptLogEntry>,
    next_id: u64,
}

impl PromptLog {
    fn push(&mut self, after_sequence: u64, text: &str) {
        let text: String = if text.chars().count() > MAX_PROMPT_LOG_CHARS {
            let mut t: String = text.chars().take(MAX_PROMPT_LOG_CHARS).collect();
            t.push('…');
            t
        } else {
            text.to_string()
        };
        self.next_id += 1;
        self.entries.push_back(PromptLogEntry {
            id: self.next_id,
            after_sequence,
            text,
        });
        while self.entries.len() > MAX_PROMPT_LOG {
            self.entries.pop_front();
        }
    }
}

pub struct ManagedAcpSession {
    pub id: String,
    pub provider: Provider,
    pub billing_mode: BillingMode,
    pub workdir: String,
    inner: Mutex<ManagedSessionInner>,
}

impl ManagedAcpSession {
    fn summary_locked(&self, inner: &ManagedSessionInner) -> AgentSessionSummary {
        AgentSessionSummary {
            id: self.id.clone(),
            provider: self.provider,
            billing_mode: self.billing_mode,
            approval_mode: inner.approval_mode,
            state: inner.state,
            remote_session_id: inner.remote_session_id.clone(),
            auth_methods: inner.auth_methods.clone(),
            agent_name: inner.agent_name.clone(),
            agent_version: inner.agent_version.clone(),
            last_error: inner.last_error.clone(),
            remote_shared: inner.remote_shared,
            workdir: self.workdir.clone(),
        }
    }

    fn summary(&self) -> AgentSessionSummary {
        let inner = self.inner.lock().expect("session lock");
        AgentSessionSummary {
            id: self.id.clone(),
            provider: self.provider,
            billing_mode: self.billing_mode,
            approval_mode: inner.approval_mode,
            state: inner.state,
            remote_session_id: inner.remote_session_id.clone(),
            auth_methods: inner.auth_methods.clone(),
            agent_name: inner.agent_name.clone(),
            agent_version: inner.agent_version.clone(),
            last_error: inner.last_error.clone(),
            remote_shared: inner.remote_shared,
            workdir: self.workdir.clone(),
        }
    }

    fn detail(&self) -> AgentSessionDetail {
        let inner = self.inner.lock().expect("session lock");
        let (events, stderr_preview) = match inner.backend.as_ref() {
            Some(b) => b.events_and_stderr(),
            None => (Vec::new(), String::new()),
        };
        AgentSessionDetail {
            summary: AgentSessionSummary {
                id: self.id.clone(),
                provider: self.provider,
                billing_mode: self.billing_mode,
                approval_mode: inner.approval_mode,
                state: inner.state,
                remote_session_id: inner.remote_session_id.clone(),
                auth_methods: inner.auth_methods.clone(),
                agent_name: inner.agent_name.clone(),
                agent_version: inner.agent_version.clone(),
                last_error: inner.last_error.clone(),
                remote_shared: inner.remote_shared,
                workdir: self.workdir.clone(),
            },
            events,
            pending_permissions: inner
                .pending_permissions
                .iter()
                .map(|p| p.item.clone())
                .collect(),
            stderr_preview,
        }
    }
}

/// Routes an agent's permission request through the session: auto-allows in
/// Auto mode or for always-allowed tools, otherwise parks it for the UI and
/// waits (denying on timeout).
/// How long an approval request waits before it is denied: longer for a
/// chat shared with a phone that may approve (ADR 0004).
fn permission_wait(shared: bool, phone_can_approve: bool) -> Duration {
    if shared && phone_can_approve {
        REMOTE_PERMISSION_WAIT_TIMEOUT
    } else {
        PERMISSION_WAIT_TIMEOUT
    }
}

fn permission_handler<FPerm, FState>(
    session: &Arc<ManagedAcpSession>,
    on_permission: FPerm,
    on_state: Arc<FState>,
    remote_approvals: Arc<AtomicBool>,
) -> crate::agents::acp::PermissionCallback
where
    FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
    FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
{
    let session_for_perm = Arc::clone(session);
    Box::new(move |req: &PermissionRequest| {
        if let Ok(inner) = session_for_perm.inner.lock() {
            if inner.approval_mode == ApprovalMode::Auto
                || inner.always_allowed_tools.contains(&req.tool_name)
            {
                return PermissionDecision::AllowAlways;
            }
        }

        let (tx, rx) = mpsc::channel();
        let mut wait = PERMISSION_WAIT_TIMEOUT;
        let item = PendingPermissionItem {
            session_id: session_for_perm.id.clone(),
            request_id: req.id.clone(),
            tool_name: req.tool_name.clone(),
            title: req.title.clone(),
        };
        if let Ok(mut inner) = session_for_perm.inner.lock() {
            wait = permission_wait(
                inner.remote_shared,
                remote_approvals.load(Ordering::Relaxed),
            );
            inner.state = SessionState::AwaitingApproval;
            inner.pending_permissions.push(PendingApprovalEntry {
                item: item.clone(),
                tx,
            });
        }
        on_permission(item);
        on_state(session_for_perm.summary());

        // Default to Deny on timeout or channel close when in Ask mode.
        let decision = rx.recv_timeout(wait).unwrap_or(PermissionDecision::Deny);
        if let Ok(mut inner) = session_for_perm.inner.lock() {
            inner
                .pending_permissions
                .retain(|e| e.item.request_id != req.id);
            if inner.state == SessionState::AwaitingApproval {
                inner.state = SessionState::Running;
            }
        }
        on_state(session_for_perm.summary());
        decision
    })
}

#[derive(Default)]
pub struct AgentManager {
    sessions: Mutex<HashMap<String, Arc<ManagedAcpSession>>>,
    workflow_config: Mutex<AgentWorkflowConfig>,
    /// A phone that may approve is paired and the remote server runs
    /// (ADR 0004): shared chats wait longer for an approval.
    remote_approvals: Arc<AtomicBool>,
}

impl AgentManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_workflow_config(cfg: AgentWorkflowConfig) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            workflow_config: Mutex::new(cfg.sanitized()),
            remote_approvals: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn workflow_config(&self) -> AgentWorkflowConfig {
        self.workflow_config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn set_workflow_config(&self, cfg: AgentWorkflowConfig) {
        if let Ok(mut g) = self.workflow_config.lock() {
            *g = cfg.sanitized();
        }
    }

    pub fn start_acp_session<FPerm, FState>(
        &self,
        provider: Provider,
        cwd: &Path,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        self.start_acp_session_with_profile(provider, cwd, None, on_permission, on_state)
    }

    pub fn start_acp_session_with_profile<FPerm, FState>(
        &self,
        provider: Provider,
        cwd: &Path,
        profile_id: Option<&str>,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        self.open_session(provider, cwd, profile_id, None, on_permission, on_state)
    }

    /// Reopens a saved conversation. Claude Code resumes its real context via
    /// `--resume`; ACP agents use `session/load` when supported, otherwise a
    /// fresh agent session is started and a context-reset marker is added.
    /// Returns the existing session if it is already open.
    pub fn restore_session_with_profile<FPerm, FState>(
        &self,
        provider: Provider,
        cwd: &Path,
        profile_id: Option<&str>,
        spec: RestoreSpec,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        if Uuid::parse_str(&spec.session_id).is_err() {
            return Err(AppError::AgentError("Invalid saved session id".into()));
        }
        if let Ok(existing) = self.get_arc(&spec.session_id) {
            return Ok(existing.summary());
        }
        self.open_session(
            provider,
            cwd,
            profile_id,
            Some(spec),
            on_permission,
            on_state,
        )
    }

    /// Continues an open Claude Code chat on another account: copies Claude's
    /// saved conversation into that account's config directory, then reopens
    /// the session there with `--resume`, keeping its id and transcript.
    pub fn continue_on_profile<FPerm, FState>(
        &self,
        session_id: &str,
        from_profile: Option<&str>,
        to_profile: Option<&str>,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        let session = self.get_arc(session_id)?;
        if session.provider != Provider::ClaudeTerminal {
            return Err(AppError::AgentError(
                "Only Claude Code chats can move to another account.".into(),
            ));
        }
        let (remote_id, events, started) = {
            let inner = session
                .inner
                .lock()
                .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
            if matches!(
                inner.state,
                SessionState::Running | SessionState::AwaitingApproval | SessionState::Canceling
            ) {
                return Err(AppError::AgentError(
                    "Wait for the agent to finish, or stop it, before switching accounts.".into(),
                ));
            }
            let Some(SessionBackend::ClaudeCli(client)) = inner.backend.as_ref() else {
                return Err(AppError::AgentError("This chat is not running.".into()));
            };
            (
                client.claude_session_id().to_string(),
                client.events(),
                client.has_started_turn(),
            )
        };
        if started
            && !super::profiles::copy_claude_conversation(from_profile, to_profile, &remote_id)?
        {
            return Err(AppError::AgentError(
                "Couldn't find this chat's saved history in the current account, so it can't \
                 move. Start a new chat on the other account instead."
                    .into(),
            ));
        }
        // Make sure the target account exists before ending the current process.
        super::profiles::profile_env(Provider::ClaudeTerminal, to_profile)?;
        let workdir = PathBuf::from(&session.workdir);
        self.end_backend(session_id)?;
        // A chat with no saved turn yet resumes nothing; the CLI client falls
        // back to `--session-id` when Claude reports the conversation missing.
        self.open_session(
            Provider::ClaudeTerminal,
            &workdir,
            to_profile,
            Some(RestoreSpec {
                session_id: session_id.to_string(),
                remote_session_id: remote_id,
                events,
            }),
            on_permission,
            on_state,
        )
    }

    fn open_session<FPerm, FState>(
        &self,
        provider: Provider,
        cwd: &Path,
        profile_id: Option<&str>,
        restore: Option<RestoreSpec>,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        let extra_env = super::profiles::profile_env(provider, profile_id)?;
        match provider {
            Provider::Antigravity => {
                let binary = resolve_provider_binary(provider).ok_or_else(|| {
                    AppError::NotFound(
                        "Antigravity (`agy`) CLI not found in allowlisted paths".into(),
                    )
                })?;
                let args = vec!["acp".to_string(), "--stdio".to_string()];
                self.start_acp_inner(
                    provider,
                    &binary,
                    &args,
                    cwd,
                    &extra_env,
                    restore,
                    on_permission,
                    on_state,
                )
            }
            Provider::ClaudeTerminal => {
                self.start_claude_cli_session_with_env(cwd, extra_env, restore, on_state)
            }
            Provider::Codex => {
                let binary = resolve_provider_binary(provider).ok_or_else(|| {
                    AppError::NotFound("Codex (`codex`) CLI not found in allowlisted paths".into())
                })?;
                let args = vec![
                    "app-server".to_string(),
                    "--listen".to_string(),
                    "stdio://".to_string(),
                ];
                self.start_codex_inner(
                    &binary,
                    &args,
                    cwd,
                    &extra_env,
                    restore,
                    on_permission,
                    on_state,
                )
            }
            Provider::Local
            | Provider::OpenRouter
            | Provider::OpenAiApi
            | Provider::AnthropicApi => {
                self.start_http_session_inner(provider, cwd, restore, on_state)
            }
        }
    }

    fn start_http_session_inner<FState>(
        &self,
        provider: Provider,
        cwd: &Path,
        restore: Option<RestoreSpec>,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        let (session_id, restore) = match restore {
            Some(spec) => (spec.session_id.clone(), Some(spec)),
            None => (Uuid::new_v4().to_string(), None),
        };
        let billing_mode = if provider == Provider::Local {
            BillingMode::Local
        } else {
            BillingMode::ApiMetered
        };
        let client = HttpProviderClient::new(provider)?;
        let remote_id = match restore {
            Some(spec) => {
                client.seed_events(spec.events);
                spec.remote_session_id
            }
            None => Uuid::new_v4().to_string(),
        };
        client.refresh_models()?;

        let agent_name = match provider {
            Provider::Local => "Ollama",
            Provider::OpenRouter => "OpenRouter",
            Provider::OpenAiApi => "OpenAI API",
            Provider::AnthropicApi => "Anthropic API",
            _ => "HTTP Provider",
        }
        .to_string();
        let auth_method = if provider == Provider::Local {
            "local-http"
        } else {
            "api-key"
        }
        .to_string();

        let session = Arc::new(ManagedAcpSession {
            id: session_id.clone(),
            provider,
            billing_mode,
            workdir: cwd.to_string_lossy().to_string(),
            inner: Mutex::new(ManagedSessionInner {
                backend: Some(SessionBackend::Http(Arc::new(client))),
                approval_mode: ApprovalMode::Ask,
                always_allowed_tools: HashSet::new(),
                state: SessionState::Ready,
                remote_session_id: Some(remote_id),
                auth_methods: vec![auth_method],
                agent_name: Some(agent_name),
                agent_version: None,
                last_error: None,
                pending_permissions: Vec::new(),
                prompt_in_flight: false,
                prompt_log: PromptLog::default(),
                remote_shared: false,
                last_model: None,
                last_effort: None,
            }),
        });
        let summary = session.summary();
        if let Ok(mut map) = self.sessions.lock() {
            map.insert(session_id, session);
        }
        on_state(summary.clone());
        Ok(summary)
    }

    fn start_claude_cli_session_with_env<FState>(
        &self,
        cwd: &Path,
        extra_env: Vec<(String, String)>,
        restore: Option<RestoreSpec>,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        let binary = resolve_provider_binary(Provider::ClaudeTerminal).ok_or_else(|| {
            AppError::NotFound("Claude Code (`claude`) CLI not found in allowlisted paths".into())
        })?;
        let (client, session_id) = match restore {
            Some(spec) => (
                ClaudeCliClient::new_resumed(
                    &binary,
                    cwd,
                    tagged_env(&extra_env, &spec.session_id),
                    &spec.remote_session_id,
                    spec.events,
                )?,
                spec.session_id,
            ),
            None => {
                let session_id = Uuid::new_v4().to_string();
                (
                    ClaudeCliClient::new_with_env(
                        &binary,
                        cwd,
                        tagged_env(&extra_env, &session_id),
                    )?,
                    session_id,
                )
            }
        };
        let client = Arc::new(client);
        let remote_id = client.claude_session_id().to_string();
        let session = Arc::new(ManagedAcpSession {
            id: session_id.clone(),
            provider: Provider::ClaudeTerminal,
            billing_mode: BillingMode::Subscription,
            workdir: cwd.to_string_lossy().to_string(),
            inner: Mutex::new(ManagedSessionInner {
                backend: Some(SessionBackend::ClaudeCli(Arc::clone(&client))),
                approval_mode: ApprovalMode::Ask,
                always_allowed_tools: HashSet::new(),
                state: SessionState::Ready,
                remote_session_id: Some(remote_id),
                auth_methods: vec!["claude-cli".to_string()],
                agent_name: Some("Claude Code".to_string()),
                agent_version: None,
                last_error: None,
                pending_permissions: Vec::new(),
                prompt_in_flight: false,
                prompt_log: PromptLog::default(),
                remote_shared: false,
                last_model: None,
                last_effort: None,
            }),
        });
        // Turns Claude starts by itself (a background agent reporting back)
        // show the chat as working, then ready again.
        let on_state = Arc::new(on_state);
        let weak = Arc::downgrade(&session);
        let notify = Arc::clone(&on_state);
        client.set_turn_listener(Arc::new(move |started| {
            let Some(session) = weak.upgrade() else {
                return;
            };
            let summary = {
                let Ok(mut inner) = session.inner.lock() else {
                    return;
                };
                if inner.prompt_in_flight {
                    return;
                }
                let next = if started {
                    matches!(inner.state, SessionState::Ready | SessionState::Failed)
                        .then_some(SessionState::Running)
                } else {
                    matches!(inner.state, SessionState::Running | SessionState::Canceling)
                        .then_some(SessionState::Ready)
                };
                let Some(next) = next else {
                    return;
                };
                inner.state = next;
                session.summary_locked(&inner)
            };
            notify(summary);
        }));
        let summary = session.summary();
        if let Ok(mut map) = self.sessions.lock() {
            map.insert(session_id, session);
        }
        on_state(summary.clone());
        Ok(summary)
    }

    pub fn start_acp_with_program<FPerm, FState>(
        &self,
        provider: Provider,
        program: &Path,
        args: &[String],
        cwd: &Path,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        self.start_acp_with_program_and_env(
            provider,
            program,
            args,
            cwd,
            &[],
            on_permission,
            on_state,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_acp_with_program_and_env<FPerm, FState>(
        &self,
        provider: Provider,
        program: &Path,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        self.start_acp_inner(
            provider,
            program,
            args,
            cwd,
            extra_env,
            None,
            on_permission,
            on_state,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_acp_inner<FPerm, FState>(
        &self,
        provider: Provider,
        program: &Path,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
        restore: Option<RestoreSpec>,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        let (session_id, restore) = match restore {
            Some(spec) => (spec.session_id.clone(), Some(spec)),
            None => (Uuid::new_v4().to_string(), None),
        };
        let session = Arc::new(ManagedAcpSession {
            id: session_id.clone(),
            provider,
            billing_mode: BillingMode::Subscription,
            workdir: cwd.to_string_lossy().to_string(),
            inner: Mutex::new(ManagedSessionInner {
                backend: None,
                approval_mode: ApprovalMode::Ask,
                always_allowed_tools: HashSet::new(),
                state: SessionState::Starting,
                remote_session_id: None,
                auth_methods: Vec::new(),
                agent_name: None,
                agent_version: None,
                last_error: None,
                pending_permissions: Vec::new(),
                prompt_in_flight: false,
                prompt_log: PromptLog::default(),
                remote_shared: false,
                last_model: None,
                last_effort: None,
            }),
        });

        let on_state = Arc::new(on_state);
        let client = AcpClient::spawn_with_env(
            program,
            args,
            cwd,
            &tagged_env(extra_env, &session_id),
            permission_handler(
                &session,
                on_permission,
                Arc::clone(&on_state),
                Arc::clone(&self.remote_approvals),
            ),
        )?;

        let (prior_remote_id, prior_events) = match restore {
            Some(spec) => (Some(spec.remote_session_id), spec.events),
            None => (None, Vec::new()),
        };
        client.seed_events(prior_events);

        let init_val = client.initialize(ACP_INIT_TIMEOUT).inspect_err(|_| {
            client.shutdown();
        })?;
        let can_load_session = init_val
            .get("agentCapabilities")
            .and_then(|c| c.get("loadSession"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let agent_name = init_val
            .get("agentInfo")
            .and_then(|v| v.get("name"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let agent_version = init_val
            .get("agentInfo")
            .and_then(|v| v.get("version"))
            .and_then(|v| v.as_str())
            .map(ToString::to_string);
        let auth_methods = init_val
            .get("authMethods")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| {
                        m.get("id")
                            .and_then(|s| s.as_str())
                            .or_else(|| m.as_str())
                            .map(ToString::to_string)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        // Restoring: reopen the agent's own session when it supports that, so the
        // context genuinely carries over. Otherwise start fresh and mark the reset.
        let loaded = match prior_remote_id.as_deref() {
            Some(rid) if can_load_session => client
                .load_session(rid, cwd, ACP_INIT_TIMEOUT)
                .map(|_| rid.to_string())
                .ok(),
            _ => None,
        };
        let opened = match loaded {
            Some(rid) => Ok(rid),
            None => {
                let res = client.new_session(cwd, ACP_INIT_TIMEOUT);
                if prior_remote_id.is_some() && res.is_ok() {
                    client.push_local_event(
                        CONTEXT_RESET_METHOD,
                        serde_json::json!({
                            "reason": "The agent could not reopen its previous session; it starts with a fresh context. Earlier messages are shown for reference only."
                        }),
                    );
                }
                res
            }
        };

        let (state, remote_session_id, last_error) = match opened {
            Ok(sid) => {
                if provider == Provider::Antigravity && prior_remote_id.is_none() {
                    let wf = self.workflow_config();
                    if let Some(model_id) =
                        pick_antigravity_orchestrator_model(&client.events(), &wf)
                    {
                        if client.set_model(&sid, &model_id, ACP_INIT_TIMEOUT).is_ok() {
                            if let Some(mut models_payload) = client
                                .events()
                                .iter()
                                .rev()
                                .find(|e| e.method == "acp/models")
                                .and_then(|e| e.payload.as_object().cloned())
                            {
                                models_payload
                                    .insert("currentModelId".into(), serde_json::json!(model_id));
                                client.push_local_event(
                                    "acp/models",
                                    serde_json::Value::Object(models_payload),
                                );
                            }
                        }
                    }
                }
                (SessionState::Ready, Some(sid), None)
            }
            Err(err) => {
                let msg = err.to_string();
                let lower = msg.to_ascii_lowercase();
                let st =
                    if lower.contains("auth") || lower.contains("login") || lower.contains("401") {
                        SessionState::AuthRequired
                    } else {
                        SessionState::Failed
                    };
                (st, None, Some(msg))
            }
        };

        {
            let mut inner = session.inner.lock().expect("session lock");
            inner.backend = Some(SessionBackend::Acp(Arc::new(client)));
            inner.state = state;
            inner.remote_session_id = remote_session_id;
            inner.auth_methods = auth_methods;
            inner.agent_name = agent_name;
            inner.agent_version = agent_version;
            inner.last_error = last_error;
        }

        let summary = session.summary();
        if let Ok(mut map) = self.sessions.lock() {
            map.insert(session_id, session);
        }
        on_state(summary.clone());
        Ok(summary)
    }

    #[allow(clippy::too_many_arguments)]
    fn start_codex_inner<FPerm, FState>(
        &self,
        program: &Path,
        args: &[String],
        cwd: &Path,
        extra_env: &[(String, String)],
        restore: Option<RestoreSpec>,
        on_permission: FPerm,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FPerm: Fn(PendingPermissionItem) + Send + Sync + 'static,
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        let (session_id, restore) = match restore {
            Some(spec) => (spec.session_id.clone(), Some(spec)),
            None => (Uuid::new_v4().to_string(), None),
        };
        let session = Arc::new(ManagedAcpSession {
            id: session_id.clone(),
            provider: Provider::Codex,
            billing_mode: BillingMode::Subscription,
            workdir: cwd.to_string_lossy().to_string(),
            inner: Mutex::new(ManagedSessionInner {
                backend: None,
                approval_mode: ApprovalMode::Ask,
                always_allowed_tools: HashSet::new(),
                state: SessionState::Starting,
                remote_session_id: None,
                auth_methods: vec!["chatgpt".to_string()],
                agent_name: Some("Codex".to_string()),
                agent_version: None,
                last_error: None,
                pending_permissions: Vec::new(),
                prompt_in_flight: false,
                prompt_log: PromptLog::default(),
                remote_shared: false,
                last_model: None,
                last_effort: None,
            }),
        });
        let on_state = Arc::new(on_state);
        let client = CodexAppServerClient::spawn(
            program,
            args,
            cwd,
            &tagged_env(extra_env, &session_id),
            permission_handler(
                &session,
                on_permission,
                Arc::clone(&on_state),
                Arc::clone(&self.remote_approvals),
            ),
        )?;
        let (prior_thread, prior_events) = match restore {
            Some(spec) => (Some(spec.remote_session_id), spec.events),
            None => (None, Vec::new()),
        };
        client.seed_events(prior_events);

        let init = client
            .initialize(env!("CARGO_PKG_VERSION"), ACP_INIT_TIMEOUT)
            .inspect_err(|_| client.shutdown())?;
        let agent_version = init
            .get("userAgent")
            .and_then(|v| v.as_str())
            .and_then(|ua| ua.split_whitespace().next())
            .and_then(|first| first.split('/').nth(1))
            .map(ToString::to_string);

        // Never run on API-key auth or signed out: no silent metered billing.
        let opened = client.read_auth(ACP_INIT_TIMEOUT).and_then(|auth| {
            if let Some(reason) = auth.blocking_reason() {
                return Err(AppError::AgentError(reason));
            }
            let resumed = prior_thread
                .as_deref()
                .and_then(|tid| client.resume_thread(tid, ACP_INIT_TIMEOUT).ok().map(|_| tid.to_string()));
            match resumed {
                Some(tid) => Ok(tid),
                None => {
                    let tid = client.start_thread(cwd, ApprovalMode::Ask, ACP_INIT_TIMEOUT)?;
                    if prior_thread.is_some() {
                        client.push_local_event(
                            CONTEXT_RESET_METHOD,
                            serde_json::json!({
                                "reason": "Codex could not reopen its previous thread; it starts with a fresh context. Earlier messages are shown for reference only."
                            }),
                        );
                    }
                    Ok(tid)
                }
            }
        });

        if opened.is_ok() {
            client.refresh_rate_limits();
            client.refresh_models();
        }
        let (state, remote_session_id, last_error) = match opened {
            Ok(tid) => (SessionState::Ready, Some(tid), None),
            Err(err) => {
                let msg = err.to_string();
                let st = if msg.to_ascii_lowercase().contains("auth") {
                    SessionState::AuthRequired
                } else {
                    SessionState::Failed
                };
                (st, None, Some(msg))
            }
        };
        {
            let mut inner = session.inner.lock().expect("session lock");
            inner.backend = Some(SessionBackend::Codex(Arc::new(client)));
            inner.state = state;
            inner.remote_session_id = remote_session_id;
            inner.agent_version = agent_version;
            inner.last_error = last_error;
        }
        let summary = session.summary();
        if let Ok(mut map) = self.sessions.lock() {
            map.insert(session_id, session);
        }
        on_state(summary.clone());
        Ok(summary)
    }

    pub fn set_model(&self, session_id: &str, model_id: &str) -> Result<(), AppError> {
        let session = self.get_arc(session_id)?;
        let (backend, remote_id) = {
            let inner = session
                .inner
                .lock()
                .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
            let Some(remote_id) = inner.remote_session_id.clone() else {
                return Err(AppError::AgentError(
                    "No active remote agent session".into(),
                ));
            };
            let Some(backend) = inner.backend.clone() else {
                return Err(AppError::AgentError("Agent client is closed".into()));
            };
            (backend, remote_id)
        };
        match backend {
            SessionBackend::Acp(client) => {
                client.set_model(&remote_id, model_id, ACP_INIT_TIMEOUT)?;
            }
            SessionBackend::Http(client) => client.set_model(model_id)?,
            _ => {}
        }
        Ok(())
    }

    pub fn set_approval_mode(
        &self,
        session_id: &str,
        mode: ApprovalMode,
    ) -> Result<AgentSessionSummary, AppError> {
        let session = self.get_arc(session_id)?;
        {
            let mut inner = session
                .inner
                .lock()
                .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
            inner.approval_mode = mode;
            if mode == ApprovalMode::Auto {
                for entry in inner.pending_permissions.drain(..) {
                    let _ = entry.tx.send(PermissionDecision::AllowAlways);
                }
                if inner.state == SessionState::AwaitingApproval {
                    inner.state = SessionState::Running;
                }
            }
        }
        Ok(session.summary())
    }

    pub fn send_prompt(&self, session_id: &str, text: &str) -> Result<AgentPromptResult, AppError> {
        self.send_prompt_with_options(session_id, text, &[], None, None)
    }

    pub fn send_prompt_with_options(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[PromptAttachment],
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<AgentPromptResult, AppError> {
        self.send_prompt_inner(session_id, text, attachments, model, effort, None)
    }

    /// Sends a prompt from a paired phone (ADR 0004): only to an idle chat,
    /// with the chat's last model and effort. `on_started` runs once the
    /// turn has started, before the call blocks for the reply.
    pub fn send_remote_prompt(
        &self,
        session_id: &str,
        text: &str,
        on_started: Box<dyn FnOnce(PromptLogEntry, AgentSessionSummary) + Send>,
    ) -> Result<AgentPromptResult, AppError> {
        let (model, effort) = {
            let session = self.get_arc(session_id)?;
            let inner = session
                .inner
                .lock()
                .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
            (inner.last_model.clone(), inner.last_effort.clone())
        };
        self.send_prompt_inner(
            session_id,
            text,
            &[],
            model.as_deref(),
            effort.as_deref(),
            Some(on_started),
        )
    }

    #[allow(clippy::type_complexity)]
    fn send_prompt_inner(
        &self,
        session_id: &str,
        text: &str,
        attachments: &[PromptAttachment],
        model: Option<&str>,
        effort: Option<&str>,
        on_started: Option<Box<dyn FnOnce(PromptLogEntry, AgentSessionSummary) + Send>>,
    ) -> Result<AgentPromptResult, AppError> {
        validate_prompt_text(text)?;
        validate_prompt_attachments(attachments)?;
        let session = self.get_arc(session_id)?;
        let (backend, remote_id, approval_mode, started) = {
            let mut inner = session
                .inner
                .lock()
                .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
            // A phone must not start a second turn on top of a running one
            // (checked under the same lock that marks the turn running).
            if on_started.is_some()
                && (inner.prompt_in_flight
                    || matches!(
                        inner.state,
                        SessionState::Running
                            | SessionState::AwaitingApproval
                            | SessionState::Canceling
                            | SessionState::Starting
                    ))
            {
                return Err(AppError::InvalidInput(
                    "The agent is busy; wait for this turn to finish".into(),
                ));
            }
            if inner.state == SessionState::AuthRequired {
                return Err(AppError::AgentError(
                    "Provider authentication required; sign in with the official CLI first. No automatic API billing fallback."
                        .into(),
                ));
            }
            let Some(remote_id) = inner.remote_session_id.clone() else {
                return Err(AppError::AgentError(
                    "No active remote agent session; restart session after authenticating".into(),
                ));
            };
            let Some(backend) = inner.backend.clone() else {
                return Err(AppError::AgentError("Agent client is closed".into()));
            };
            inner.state = SessionState::Running;
            inner.last_error = None;
            inner.prompt_in_flight = true;
            let after = backend.last_sequence();
            inner.prompt_log.push(after, text);
            if let Some(m) = model {
                inner.last_model = Some(m.to_string());
            }
            if let Some(e) = effort {
                inner.last_effort = Some(e.to_string());
            }
            let started = inner
                .prompt_log
                .entries
                .back()
                .cloned()
                .map(|entry| (entry, session.summary_locked(&inner)));
            (backend, remote_id, inner.approval_mode, started)
        };
        if let (Some(hook), Some((entry, summary))) = (on_started, started) {
            hook(entry, summary);
        }

        let wf = self.workflow_config();
        let prompt_res = match &backend {
            SessionBackend::Acp(client) => {
                client.prompt_with_attachments(&remote_id, text, attachments, ACP_PROMPT_TIMEOUT)
            }
            SessionBackend::ClaudeCli(client) => {
                let opts = resolve_claude_turn_options(text, attachments.len(), model, effort, &wf);
                client.prompt_with_workflow(
                    text,
                    attachments,
                    model,
                    &opts,
                    approval_mode,
                    CLAUDE_IDLE_TIMEOUT,
                )
            }
            SessionBackend::Codex(client) => {
                let eff = resolve_codex_turn_effort(
                    text,
                    attachments.len(),
                    effort,
                    model,
                    &client.events(),
                    &wf,
                );
                client.prompt(
                    &remote_id,
                    text,
                    attachments,
                    model,
                    eff.as_deref(),
                    approval_mode,
                    ACP_PROMPT_TIMEOUT,
                )
            }
            SessionBackend::Http(client) => {
                client.prompt_with_workflow(text, attachments, model, &wf, ACP_PROMPT_TIMEOUT)
            }
        };
        let mut inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;

        inner.prompt_in_flight = false;
        let prompt_res = if inner.state == SessionState::Canceling {
            // Stopped by the user: whatever the backend reported, the turn ended.
            backend.push_local_event(
                TURN_STOPPED_METHOD,
                serde_json::json!({ "message": "Stopped by you" }),
            );
            Ok(serde_json::json!({ "stopReason": "cancelled" }))
        } else {
            prompt_res
        };

        match prompt_res {
            Ok(result) => {
                inner.state = SessionState::Ready;
                Ok(AgentPromptResult {
                    session_id: session_id.to_string(),
                    state: inner.state,
                    result,
                })
            }
            Err(err) => {
                let msg = err.to_string();
                let lower = msg.to_ascii_lowercase();
                if lower.contains("auth") || lower.contains("login") || lower.contains("401") {
                    inner.state = SessionState::AuthRequired;
                } else {
                    inner.state = SessionState::Failed;
                }
                inner.last_error = Some(msg);
                Err(err)
            }
        }
    }

    /// Stops the running prompt: ACP `session/cancel`, Codex `turn/interrupt`,
    /// or terminating the Claude process. Pending approvals are denied. The
    /// blocked `send_prompt` call returns `stopReason: "cancelled"`.
    pub fn cancel_prompt(&self, session_id: &str) -> Result<AgentSessionSummary, AppError> {
        let session = self.get_arc(session_id)?;
        let (backend, remote_id) = {
            let mut inner = session
                .inner
                .lock()
                .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
            if !matches!(
                inner.state,
                SessionState::Running | SessionState::AwaitingApproval
            ) {
                return Ok(session.summary_locked(&inner));
            }
            inner.state = SessionState::Canceling;
            for entry in inner.pending_permissions.drain(..) {
                let _ = entry.tx.send(PermissionDecision::Deny);
            }
            let Some(backend) = inner.backend.clone() else {
                return Err(AppError::AgentError("Agent client is closed".into()));
            };
            (backend, inner.remote_session_id.clone())
        };
        match &backend {
            SessionBackend::Acp(client) => {
                if let Some(rid) = remote_id.as_deref() {
                    client.cancel(rid)?;
                }
            }
            SessionBackend::ClaudeCli(client) => client.cancel(),
            SessionBackend::Codex(client) => client.cancel(),
            SessionBackend::Http(client) => client.cancel(),
        }
        Ok(session.summary())
    }

    fn get_arc(&self, session_id: &str) -> Result<Arc<ManagedAcpSession>, AppError> {
        let map = self
            .sessions
            .lock()
            .map_err(|_| AppError::AgentError("Agent manager lock poisoned".into()))?;
        map.get(session_id)
            .cloned()
            .ok_or_else(|| AppError::NotFound(format!("Agent session not found: {session_id}")))
    }

    pub fn respond_permission(
        &self,
        session_id: &str,
        request_id: &Value,
        decision: PermissionDecision,
    ) -> Result<(), AppError> {
        let session = self.get_arc(session_id)?;
        let mut inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
        if let Some(pos) = inner
            .pending_permissions
            .iter()
            .position(|p| &p.item.request_id == request_id)
        {
            let entry = inner.pending_permissions.remove(pos);
            if decision == PermissionDecision::AllowAlways {
                inner
                    .always_allowed_tools
                    .insert(entry.item.tool_name.clone());
            }
            let _ = entry.tx.send(decision);
            Ok(())
        } else {
            Err(AppError::NotFound(format!(
                "Pending permission request not found: {request_id}"
            )))
        }
    }

    /// Data needed to save a session for later resume, or `None` when there is
    /// nothing resumable yet (no remote session, or Claude never ran a turn).
    /// Working directory of a live session.
    pub fn session_workdir(&self, session_id: &str) -> Result<String, AppError> {
        Ok(self.get_arc(session_id)?.workdir.clone())
    }

    pub fn snapshot_for_save(&self, session_id: &str) -> Result<Option<SessionSnapshot>, AppError> {
        let session = self.get_arc(session_id)?;
        let inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
        let Some(remote_session_id) = inner.remote_session_id.clone() else {
            return Ok(None);
        };
        let Some(backend) = inner.backend.as_ref() else {
            return Ok(None);
        };
        let events = match backend {
            SessionBackend::ClaudeCli(c) if !c.has_started_turn() => return Ok(None),
            SessionBackend::ClaudeCli(c) => c.events(),
            SessionBackend::Acp(c) => c.events(),
            SessionBackend::Codex(c) if !c.has_started_turn() => return Ok(None),
            SessionBackend::Codex(c) => c.events(),
            SessionBackend::Http(c) if !c.has_started_turn() => return Ok(None),
            SessionBackend::Http(c) => c.events(),
        };
        Ok(Some(SessionSnapshot {
            provider: session.provider,
            remote_session_id,
            events,
            workdir: session.workdir.clone(),
        }))
    }

    pub fn get_session_detail(&self, session_id: &str) -> Result<AgentSessionDetail, AppError> {
        self.get_session_detail_since(session_id, None)
    }

    pub fn get_session_detail_since(
        &self,
        session_id: &str,
        since_sequence: Option<u64>,
    ) -> Result<AgentSessionDetail, AppError> {
        let session = self.get_arc(session_id)?;
        let mut detail = session.detail();
        if let Some(since) = since_sequence {
            detail.events.retain(|e| e.sequence >= since);
        }
        Ok(detail)
    }

    /// Ends a chat: its agent, and the processes the agent left running
    /// (dev servers, watchers, test runs), found by [`SESSION_ENV_VAR`].
    pub fn close_session(&self, session_id: &str) -> Result<(), AppError> {
        self.end_backend(session_id)?;
        let id = session_id.to_string();
        let pids = crate::platform::terminate_processes_with_env(SESSION_ENV_VAR, &[&id]);
        if !pids.is_empty() {
            // SIGTERM is sent; escalating off the calling (UI) thread.
            std::thread::spawn(move || {
                crate::platform::kill_processes_with_env_after(
                    SESSION_ENV_VAR,
                    &[&id],
                    &pids,
                    SESSION_PROCESS_GRACE,
                );
            });
        }
        Ok(())
    }

    /// Removes the session and stops its agent, leaving what the agent
    /// started running (a chat moving to another account keeps them).
    fn end_backend(&self, session_id: &str) -> Result<(), AppError> {
        let session = {
            let mut map = self
                .sessions
                .lock()
                .map_err(|_| AppError::AgentError("Agent manager lock poisoned".into()))?;
            map.remove(session_id).ok_or_else(|| {
                AppError::NotFound(format!("Agent session not found: {session_id}"))
            })?
        };
        let mut inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
        for entry in inner.pending_permissions.drain(..) {
            let _ = entry.tx.send(PermissionDecision::Deny);
        }
        if let Some(backend) = inner.backend.take() {
            backend.shutdown();
        }
        inner.state = SessionState::Closed;
        Ok(())
    }

    /// Summaries of every live session, newest id order not guaranteed.
    pub fn list_summaries(&self) -> Vec<AgentSessionSummary> {
        let sessions: Vec<Arc<ManagedAcpSession>> = self
            .sessions
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        sessions.iter().map(|s| s.summary()).collect()
    }

    /// The session's recorded user prompts, oldest first.
    pub fn prompt_log(&self, session_id: &str) -> Result<Vec<PromptLogEntry>, AppError> {
        let session = self.get_arc(session_id)?;
        let inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
        Ok(inner.prompt_log.entries.iter().cloned().collect())
    }

    /// Shared chats wait 30 minutes instead of 5 for an approval while a
    /// phone that may approve is paired and the remote server runs.
    pub fn set_remote_approvals(&self, available: bool) {
        self.remote_approvals.store(available, Ordering::Relaxed);
    }

    /// Shares the chat with paired phones, or stops sharing it.
    pub fn set_remote_shared(
        &self,
        session_id: &str,
        shared: bool,
    ) -> Result<AgentSessionSummary, AppError> {
        let session = self.get_arc(session_id)?;
        let mut inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
        inner.remote_shared = shared;
        Ok(session.summary_locked(&inner))
    }

    /// Seeds the prompt log of a resumed session from its saved prompts.
    pub fn seed_prompt_log(
        &self,
        session_id: &str,
        prompts: &[(u64, String)],
    ) -> Result<(), AppError> {
        let session = self.get_arc(session_id)?;
        let mut inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
        inner.prompt_log = PromptLog::default();
        for (after, text) in prompts {
            inner.prompt_log.push(*after, text);
        }
        Ok(())
    }

    /// Working directories of every live session (worktree in-use checks).
    pub fn active_workdirs(&self) -> Vec<String> {
        self.sessions
            .lock()
            .map(|m| m.values().map(|s| s.workdir.clone()).collect())
            .unwrap_or_default()
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions.lock().map(|m| m.len()).unwrap_or(0)
    }

    /// App exit: ends every chat, and what their agents left running.
    pub fn shutdown_all(&self) {
        let sessions: Vec<Arc<ManagedAcpSession>> = if let Ok(mut map) = self.sessions.lock() {
            map.drain().map(|(_, s)| s).collect()
        } else {
            Vec::new()
        };
        let ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();
        for session in sessions {
            if let Ok(mut inner) = session.inner.lock() {
                for entry in inner.pending_permissions.drain(..) {
                    let _ = entry.tx.send(PermissionDecision::Deny);
                }
                if let Some(backend) = inner.backend.take() {
                    backend.shutdown();
                }
                inner.state = SessionState::Closed;
            }
        }
        let id_refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let pids = crate::platform::terminate_processes_with_env(SESSION_ENV_VAR, &id_refs);
        if !pids.is_empty() {
            crate::platform::kill_processes_with_env_after(
                SESSION_ENV_VAR,
                &id_refs,
                &pids,
                Duration::from_secs(1),
            );
        }
    }
}

/// `extra_env` plus [`SESSION_ENV_VAR`] set to the chat id.
fn tagged_env(extra_env: &[(String, String)], session_id: &str) -> Vec<(String, String)> {
    let mut env = extra_env.to_vec();
    env.push((SESSION_ENV_VAR.to_string(), session_id.to_string()));
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolve_node() -> PathBuf {
        crate::platform::resolve_node_binary()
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

    fn wait_for_state(manager: &AgentManager, sid: &str, want: SessionState) {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if manager.get_session_detail(sid).unwrap().summary.state == want {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("session never reached {want:?}");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn closing_a_chat_ends_processes_its_agent_left_running() {
        use crate::platform::pids_with_env;
        let manager = AgentManager::new();
        let args = vec![fake_agent_script().to_string_lossy().to_string()];
        let s = manager
            .start_acp_with_program(
                Provider::Antigravity,
                &resolve_node(),
                &args,
                &repo_root(),
                |_| {},
                |_| {},
            )
            .expect("acp session");
        // The agent carries the chat id.
        assert!(!pids_with_env(SESSION_ENV_VAR, &[&s.id]).is_empty());

        // A dev server the agent detached: its own session, reparented.
        let spawn_detached = |id: &str| -> u32 {
            let js = "const c=require('child_process').spawn(process.execPath,\
                      ['-e','setTimeout(()=>{},30000)'],{detached:true,stdio:'ignore'});\
                      console.log(c.pid);c.unref()";
            let out = std::process::Command::new(resolve_node())
                .args(["-e", js])
                .env(SESSION_ENV_VAR, id)
                .output()
                .expect("spawn detached");
            String::from_utf8_lossy(&out.stdout).trim().parse().unwrap()
        };
        let server = spawn_detached(&s.id);
        let other_chat = uuid::Uuid::new_v4().to_string();
        let other = spawn_detached(&other_chat);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !pids_with_env(SESSION_ENV_VAR, &[&s.id]).contains(&server) {
            assert!(std::time::Instant::now() < deadline, "server not started");
            std::thread::sleep(Duration::from_millis(20));
        }

        manager.close_session(&s.id).expect("close");
        let deadline = std::time::Instant::now() + Duration::from_secs(6);
        while !pids_with_env(SESSION_ENV_VAR, &[&s.id]).is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "server {server} survived the chat"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(
            pids_with_env(SESSION_ENV_VAR, &[&other_chat]).contains(&other),
            "another chat's process was ended"
        );
        unsafe {
            libc::kill(other as libc::pid_t, libc::SIGKILL);
        }
    }

    #[test]
    fn cancel_prompt_stops_acp_and_codex_turns() {
        let repo = repo_root();
        // Antigravity (ACP): session/cancel.
        let manager = Arc::new(AgentManager::new());
        let args = vec![
            fake_agent_script().to_string_lossy().to_string(),
            "--mode".to_string(),
            "cancellable".to_string(),
        ];
        let acp = manager
            .start_acp_with_program(
                Provider::Antigravity,
                &resolve_node(),
                &args,
                &repo,
                |_| {},
                |_| {},
            )
            .expect("acp session");
        // Codex: turn/interrupt.
        let codex_args = vec![
            repo.join("fixtures/fake-agents/fake_codex_app_server.mjs")
                .to_string_lossy()
                .to_string(),
            "--mode".to_string(),
            "slow".to_string(),
        ];
        let codex = manager
            .start_codex_inner(
                &resolve_node(),
                &codex_args,
                &repo,
                &[],
                None,
                |_| {},
                |_| {},
            )
            .expect("codex session");
        assert_eq!(codex.state, SessionState::Ready);

        for sid in [acp.id.clone(), codex.id.clone()] {
            let mgr = Arc::clone(&manager);
            let s2 = sid.clone();
            let handle = std::thread::spawn(move || mgr.send_prompt(&s2, "long task"));
            wait_for_state(&manager, &sid, SessionState::Running);
            std::thread::sleep(Duration::from_millis(200));
            manager.cancel_prompt(&sid).expect("cancel");
            let res = handle
                .join()
                .unwrap()
                .expect("cancelled prompt is not an error");
            assert_eq!(res.result["stopReason"], "cancelled", "{sid}");
            assert_eq!(res.state, SessionState::Ready);
            let detail = manager.get_session_detail(&sid).unwrap();
            assert!(detail.summary.last_error.is_none());
            assert!(detail
                .events
                .iter()
                .any(|e| e.method == TURN_STOPPED_METHOD));
        }
        // Cancelling an idle session is a no-op.
        assert_eq!(
            manager.cancel_prompt(&acp.id).unwrap().state,
            SessionState::Ready
        );
        manager.shutdown_all();
    }

    #[test]
    fn prompt_log_records_prompts_after_the_last_event_and_lists_sessions() {
        let manager = AgentManager::new();
        let args = vec![
            fake_agent_script().to_string_lossy().to_string(),
            "--mode".to_string(),
            "streaming-keepalive".to_string(),
        ];
        let summary = manager
            .start_acp_with_program(
                Provider::Antigravity,
                &resolve_node(),
                &args,
                &repo_root(),
                |_| {},
                |_| {},
            )
            .expect("start session");
        let sid = summary.id.clone();
        assert_eq!(manager.list_summaries().len(), 1);
        assert!(manager.prompt_log(&sid).unwrap().is_empty());

        let before = manager
            .get_session_detail(&sid)
            .unwrap()
            .events
            .last()
            .map(|e| e.sequence)
            .unwrap_or(0);
        manager.send_prompt(&sid, "first").expect("prompt");
        manager.send_prompt(&sid, "second").expect("prompt");
        let log = manager.prompt_log(&sid).unwrap();
        assert_eq!(log.len(), 2);
        assert_eq!((log[0].id, log[0].text.as_str()), (1, "first"));
        assert_eq!(log[0].after_sequence, before);
        assert!(log[1].after_sequence > log[0].after_sequence);
        assert_eq!(log[1].id, 2);

        // Phone prompts reuse the model and effort the desktop used last.
        manager
            .send_prompt_with_options(&sid, "third", &[], Some("model-a"), Some("high"))
            .expect("prompt");
        manager.send_prompt(&sid, "fourth").expect("prompt");
        {
            let session = manager.get_arc(&sid).unwrap();
            let inner = session.inner.lock().unwrap();
            assert_eq!(inner.last_model.as_deref(), Some("model-a"));
            assert_eq!(inner.last_effort.as_deref(), Some("high"));
        }
        assert!(!manager.list_summaries()[0].remote_shared, "opt-in");
        assert!(manager.set_remote_shared(&sid, true).unwrap().remote_shared);
        assert!(
            manager
                .get_session_detail(&sid)
                .unwrap()
                .summary
                .remote_shared
        );
        assert!(manager.set_remote_shared("missing", true).is_err());

        manager
            .seed_prompt_log(&sid, &[(3, "saved".to_string())])
            .unwrap();
        let log = manager.prompt_log(&sid).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!((log[0].id, log[0].after_sequence), (1, 3));
        manager.close_session(&sid).unwrap();
    }

    #[test]
    fn approvals_wait_longer_only_for_shared_chats_a_phone_can_answer() {
        assert_eq!(permission_wait(false, false), PERMISSION_WAIT_TIMEOUT);
        assert_eq!(permission_wait(true, false), PERMISSION_WAIT_TIMEOUT);
        assert_eq!(permission_wait(false, true), PERMISSION_WAIT_TIMEOUT);
        assert_eq!(permission_wait(true, true), REMOTE_PERMISSION_WAIT_TIMEOUT);
    }

    #[test]
    fn prompt_log_is_bounded() {
        let mut log = PromptLog::default();
        for i in 0..(MAX_PROMPT_LOG + 5) {
            log.push(i as u64, "p");
        }
        assert_eq!(log.entries.len(), MAX_PROMPT_LOG);
        assert_eq!(log.entries.front().unwrap().id, 6);
        log.push(0, &"x".repeat(MAX_PROMPT_LOG_CHARS + 10));
        let last = &log.entries.back().unwrap().text;
        assert_eq!(last.chars().count(), MAX_PROMPT_LOG_CHARS + 1);
    }

    #[test]
    fn manager_handles_interactive_permission_allow_and_deny() {
        let manager = Arc::new(AgentManager::new());
        let (perm_tx, perm_rx) = mpsc::channel();

        let args = vec![
            fake_agent_script().to_string_lossy().to_string(),
            "--mode".to_string(),
            "permission-flow".to_string(),
        ];

        let summary = manager
            .start_acp_with_program(
                Provider::Antigravity,
                &resolve_node(),
                &args,
                &repo_root(),
                move |item| {
                    let _ = perm_tx.send(item);
                },
                |_| {},
            )
            .expect("start session");

        assert_eq!(summary.state, SessionState::Ready);

        // Deny branch
        let mgr_deny = Arc::clone(&manager);
        let sid_deny = summary.id.clone();
        let deny_handle = std::thread::spawn(move || mgr_deny.send_prompt(&sid_deny, "run-tool"));
        let req = perm_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("permission request");
        manager
            .respond_permission(&summary.id, &req.request_id, PermissionDecision::Deny)
            .expect("respond deny");
        let deny_res = deny_handle.join().expect("join").expect("prompt result");
        assert_eq!(deny_res.result["permissionOutcome"], "denied");

        // AllowOnce branch
        let mgr_allow = Arc::clone(&manager);
        let sid_allow = summary.id.clone();
        let allow_handle =
            std::thread::spawn(move || mgr_allow.send_prompt(&sid_allow, "run-tool"));
        let req2 = perm_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("permission request 2");
        manager
            .respond_permission(&summary.id, &req2.request_id, PermissionDecision::AllowOnce)
            .expect("respond allow");
        let allow_res = allow_handle.join().expect("join").expect("prompt result");
        assert_eq!(allow_res.result["permissionOutcome"], "approved");

        // AllowAlways remembers tool for subsequent prompts without re-prompting
        let mgr_always = Arc::clone(&manager);
        let sid_always = summary.id.clone();
        let always_handle =
            std::thread::spawn(move || mgr_always.send_prompt(&sid_always, "run-tool"));
        let req3 = perm_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("permission request 3");
        manager
            .respond_permission(
                &summary.id,
                &req3.request_id,
                PermissionDecision::AllowAlways,
            )
            .expect("respond allow always");
        let always_res = always_handle.join().expect("join").expect("prompt result");
        assert_eq!(always_res.result["permissionOutcome"], "approved");

        // Next call to same tool auto-approves immediately without emitting perm_rx
        let repeat_res = manager
            .send_prompt(&summary.id, "run-tool-again")
            .expect("remembered tool prompt");
        assert_eq!(repeat_res.result["permissionOutcome"], "approved");
        assert!(perm_rx.try_recv().is_err());

        manager.shutdown_all();
    }

    fn saved_transcript() -> Vec<AgentEvent> {
        vec![
            AgentEvent {
                sequence: 1,
                method: "session/update".into(),
                payload: serde_json::json!({ "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "earlier reply" } } }),
            },
            AgentEvent {
                sequence: 2,
                method: "acp/usage".into(),
                payload: serde_json::json!({ "usage": { "totalTokens": 1234 } }),
            },
        ]
    }

    fn restore_with_mode(mode: &str) -> (Arc<AgentManager>, AgentSessionSummary) {
        let manager = Arc::new(AgentManager::new());
        let args = vec![
            fake_agent_script().to_string_lossy().to_string(),
            "--mode".to_string(),
            mode.to_string(),
        ];
        let session_id = Uuid::new_v4().to_string();
        let summary = manager
            .start_acp_inner(
                Provider::Antigravity,
                &resolve_node(),
                &args,
                &repo_root(),
                &[],
                Some(RestoreSpec {
                    session_id: session_id.clone(),
                    remote_session_id: "saved-remote-1".into(),
                    events: saved_transcript(),
                }),
                |_| {},
                |_| {},
            )
            .expect("restore session");
        assert_eq!(summary.id, session_id);
        (manager, summary)
    }

    #[test]
    fn acp_restore_reopens_agent_session_when_load_is_supported() {
        let (manager, summary) = restore_with_mode("load-session");
        assert_eq!(summary.state, SessionState::Ready);
        assert_eq!(summary.remote_session_id.as_deref(), Some("saved-remote-1"));

        let detail = manager.get_session_detail(&summary.id).expect("detail");
        // Saved transcript kept; the agent's replay is discarded; no reset marker.
        assert_eq!(detail.events[0].sequence, 1);
        assert_eq!(detail.events[1].method, "acp/usage");
        assert!(detail
            .events
            .iter()
            .all(|e| e.method != CONTEXT_RESET_METHOD));
        assert!(!serde_json::to_string(&detail.events)
            .unwrap()
            .contains("replayed-history"));
        manager.shutdown_all();
    }

    #[test]
    fn acp_restore_without_load_support_starts_fresh_with_reset_marker() {
        let (manager, summary) = restore_with_mode("normal");
        assert_eq!(summary.remote_session_id.as_deref(), Some("fake-session-1"));

        let detail = manager.get_session_detail(&summary.id).expect("detail");
        assert_eq!(detail.events[0].sequence, 1);
        let last = detail.events.last().expect("marker");
        assert_eq!(last.method, CONTEXT_RESET_METHOD);
        assert!(last.sequence > 2);

        // Restoring the same id again returns the already-open session.
        let again = manager
            .restore_session_with_profile(
                Provider::Antigravity,
                &repo_root(),
                None,
                RestoreSpec {
                    session_id: summary.id.clone(),
                    remote_session_id: "x".into(),
                    events: Vec::new(),
                },
                |_| {},
                |_| {},
            )
            .expect("existing");
        assert_eq!(again.id, summary.id);
        assert_eq!(manager.active_session_count(), 1);
        manager.shutdown_all();
    }

    #[test]
    fn auto_approval_mode_unblocks_pending_and_approves_future_requests() {
        let manager = Arc::new(AgentManager::new());
        let (perm_tx, perm_rx) = mpsc::channel();
        let args = vec![
            fake_agent_script().to_string_lossy().to_string(),
            "--mode".to_string(),
            "permission-flow".to_string(),
        ];

        let summary = manager
            .start_acp_with_program(
                Provider::Antigravity,
                &resolve_node(),
                &args,
                &repo_root(),
                move |item| {
                    let _ = perm_tx.send(item);
                },
                |_| {},
            )
            .expect("start session");
        assert_eq!(summary.approval_mode, ApprovalMode::Ask);

        // Start a prompt in Ask mode so it blocks on permission, then switch live to Auto
        let mgr_live = Arc::clone(&manager);
        let sid_live = summary.id.clone();
        let handle = std::thread::spawn(move || mgr_live.send_prompt(&sid_live, "run-tool"));
        let _pending = perm_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("initial ask request");

        let updated = manager
            .set_approval_mode(&summary.id, ApprovalMode::Auto)
            .expect("switch to auto");
        assert_eq!(updated.approval_mode, ApprovalMode::Auto);

        let res = handle.join().expect("join").expect("auto unblocked prompt");
        assert_eq!(res.result["permissionOutcome"], "approved");

        manager.shutdown_all();
    }

    #[test]
    fn workflow_config_applies_adaptive_effort_to_codex_turns() {
        let repo = repo_root();
        let manager = Arc::new(AgentManager::new());
        assert!(manager.workflow_config().enabled);

        let codex_args = vec![
            repo.join("fixtures/fake-agents/fake_codex_app_server.mjs")
                .to_string_lossy()
                .to_string(),
            "--mode".to_string(),
            "normal".to_string(),
        ];
        let codex = manager
            .start_codex_inner(
                &resolve_node(),
                &codex_args,
                &repo,
                &[],
                None,
                |_| {},
                |_| {},
            )
            .expect("codex session");
        manager
            .set_approval_mode(&codex.id, ApprovalMode::Auto)
            .expect("auto approve");

        let res = manager
            .send_prompt(&codex.id, "What does main.rs do?")
            .expect("simple prompt ok");
        assert_eq!(res.state, SessionState::Ready);

        let detail = manager.get_session_detail(&codex.id).expect("detail");
        let text: String = detail
            .events
            .iter()
            .filter_map(|e| e.payload.get("update"))
            .filter(|u| {
                u.get("sessionUpdate").and_then(|v| v.as_str()) == Some("agent_message_chunk")
            })
            .filter_map(|u| u.get("content")?.get("text")?.as_str())
            .collect();
        assert!(
            text.contains("effort=low"),
            "expected adaptive effort=low in codex reply, got: {text}"
        );

        manager.set_workflow_config(AgentWorkflowConfig {
            enabled: false,
            ..AgentWorkflowConfig::default()
        });
        assert!(!manager.workflow_config().enabled);
        manager.shutdown_all();
    }
}
