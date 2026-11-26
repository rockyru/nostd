use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::agents::acp::AcpClient;
use crate::agents::claude_cli::ClaudeCliClient;
use crate::agents::protocol::{
    AgentEvent, BillingMode, PermissionDecision, PermissionRequest, Provider, SessionState,
};
use crate::agents::providers::resolve_provider_binary;
use crate::error::AppError;

const ACP_INIT_TIMEOUT: Duration = Duration::from_secs(15);
const ACP_PROMPT_TIMEOUT: Duration = Duration::from_secs(180);
const PERMISSION_WAIT_TIMEOUT: Duration = Duration::from_secs(300);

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
    pub state: SessionState,
    pub remote_session_id: Option<String>,
    pub auth_methods: Vec<String>,
    pub agent_name: Option<String>,
    pub agent_version: Option<String>,
    pub last_error: Option<String>,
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

struct PendingApprovalEntry {
    item: PendingPermissionItem,
    tx: mpsc::Sender<PermissionDecision>,
}

#[derive(Clone)]
enum SessionBackend {
    Acp(Arc<AcpClient>),
    ClaudeCli(Arc<ClaudeCliClient>),
}

impl SessionBackend {
    fn events_and_stderr(&self) -> (Vec<AgentEvent>, String) {
        match self {
            Self::Acp(c) => (c.events(), c.stderr_snapshot().0),
            Self::ClaudeCli(c) => (c.events(), c.stderr_snapshot().0),
        }
    }

    fn shutdown(&self) {
        match self {
            Self::Acp(c) => c.shutdown(),
            Self::ClaudeCli(c) => c.shutdown(),
        }
    }
}

struct ManagedSessionInner {
    backend: Option<SessionBackend>,
    state: SessionState,
    remote_session_id: Option<String>,
    auth_methods: Vec<String>,
    agent_name: Option<String>,
    agent_version: Option<String>,
    last_error: Option<String>,
    pending_permissions: Vec<PendingApprovalEntry>,
}

pub struct ManagedAcpSession {
    pub id: String,
    pub provider: Provider,
    pub billing_mode: BillingMode,
    inner: Mutex<ManagedSessionInner>,
}

impl ManagedAcpSession {
    fn summary(&self) -> AgentSessionSummary {
        let inner = self.inner.lock().expect("session lock");
        AgentSessionSummary {
            id: self.id.clone(),
            provider: self.provider,
            billing_mode: self.billing_mode,
            state: inner.state,
            remote_session_id: inner.remote_session_id.clone(),
            auth_methods: inner.auth_methods.clone(),
            agent_name: inner.agent_name.clone(),
            agent_version: inner.agent_version.clone(),
            last_error: inner.last_error.clone(),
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
                state: inner.state,
                remote_session_id: inner.remote_session_id.clone(),
                auth_methods: inner.auth_methods.clone(),
                agent_name: inner.agent_name.clone(),
                agent_version: inner.agent_version.clone(),
                last_error: inner.last_error.clone(),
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

#[derive(Default)]
pub struct AgentManager {
    sessions: Mutex<HashMap<String, Arc<ManagedAcpSession>>>,
}

impl AgentManager {
    pub fn new() -> Self {
        Self::default()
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
        let extra_env = super::profiles::profile_env(provider, profile_id)?;
        match provider {
            Provider::Antigravity => {
                let binary = resolve_provider_binary(provider).ok_or_else(|| {
                    AppError::NotFound(
                        "Antigravity (`agy`) CLI not found in allowlisted paths".into(),
                    )
                })?;
                let args = vec!["acp".to_string(), "--stdio".to_string()];
                self.start_acp_with_program_and_env(
                    provider,
                    &binary,
                    &args,
                    cwd,
                    &extra_env,
                    on_permission,
                    on_state,
                )
            }
            Provider::ClaudeTerminal => {
                self.start_claude_cli_session_with_env(cwd, extra_env, on_state)
            }
            _ => Err(AppError::AgentError(format!(
                "Prompt session is only supported for Antigravity and Claude Code; use interactive PTY for {:?}",
                provider
            ))),
        }
    }

    fn start_claude_cli_session_with_env<FState>(
        &self,
        cwd: &Path,
        extra_env: Vec<(String, String)>,
        on_state: FState,
    ) -> Result<AgentSessionSummary, AppError>
    where
        FState: Fn(AgentSessionSummary) + Send + Sync + 'static,
    {
        let binary = resolve_provider_binary(Provider::ClaudeTerminal).ok_or_else(|| {
            AppError::NotFound("Claude Code (`claude`) CLI not found in allowlisted paths".into())
        })?;
        let client = Arc::new(ClaudeCliClient::new_with_env(&binary, cwd, extra_env)?);
        let session_id = Uuid::new_v4().to_string();
        let remote_id = client.claude_session_id().to_string();
        let session = Arc::new(ManagedAcpSession {
            id: session_id.clone(),
            provider: Provider::ClaudeTerminal,
            billing_mode: BillingMode::Subscription,
            inner: Mutex::new(ManagedSessionInner {
                backend: Some(SessionBackend::ClaudeCli(client)),
                state: SessionState::Ready,
                remote_session_id: Some(remote_id),
                auth_methods: vec!["claude-cli".to_string()],
                agent_name: Some("Claude Code".to_string()),
                agent_version: None,
                last_error: None,
                pending_permissions: Vec::new(),
            }),
        });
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
        let session_id = Uuid::new_v4().to_string();
        let session = Arc::new(ManagedAcpSession {
            id: session_id.clone(),
            provider,
            billing_mode: BillingMode::Subscription,
            inner: Mutex::new(ManagedSessionInner {
                backend: None,
                state: SessionState::Starting,
                remote_session_id: None,
                auth_methods: Vec::new(),
                agent_name: None,
                agent_version: None,
                last_error: None,
                pending_permissions: Vec::new(),
            }),
        });

        let session_for_perm = Arc::clone(&session);
        let on_permission = Arc::new(on_permission);
        let on_state = Arc::new(on_state);
        let on_state_perm = Arc::clone(&on_state);

        let client = AcpClient::spawn_with_env(
            program,
            args,
            cwd,
            extra_env,
            Box::new(move |req: &PermissionRequest| {
                let (tx, rx) = mpsc::channel();
                let item = PendingPermissionItem {
                    session_id: session_for_perm.id.clone(),
                    request_id: req.id.clone(),
                    tool_name: req.tool_name.clone(),
                    title: req.title.clone(),
                };
                if let Ok(mut inner) = session_for_perm.inner.lock() {
                    inner.state = SessionState::AwaitingApproval;
                    inner.pending_permissions.push(PendingApprovalEntry {
                        item: item.clone(),
                        tx,
                    });
                }
                on_permission(item);
                on_state_perm(session_for_perm.summary());

                // Never auto-approve: default to Deny on timeout or channel close.
                let decision = rx
                    .recv_timeout(PERMISSION_WAIT_TIMEOUT)
                    .unwrap_or(PermissionDecision::Deny);
                if let Ok(mut inner) = session_for_perm.inner.lock() {
                    inner
                        .pending_permissions
                        .retain(|e| e.item.request_id != req.id);
                    if inner.state == SessionState::AwaitingApproval {
                        inner.state = SessionState::Running;
                    }
                }
                on_state_perm(session_for_perm.summary());
                decision
            }),
        )?;

        let init_val = client.initialize(ACP_INIT_TIMEOUT).inspect_err(|_| {
            client.shutdown();
        })?;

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

        let (state, remote_session_id, last_error) = match client.new_session(cwd, ACP_INIT_TIMEOUT)
        {
            Ok(sid) => (SessionState::Ready, Some(sid), None),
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
        if let SessionBackend::Acp(client) = backend {
            client.set_model(&remote_id, model_id, ACP_INIT_TIMEOUT)?;
        }
        Ok(())
    }

    pub fn send_prompt(&self, session_id: &str, text: &str) -> Result<AgentPromptResult, AppError> {
        self.send_prompt_with_options(session_id, text, None, None)
    }

    pub fn send_prompt_with_options(
        &self,
        session_id: &str,
        text: &str,
        model: Option<&str>,
        effort: Option<&str>,
    ) -> Result<AgentPromptResult, AppError> {
        let session = self.get_arc(session_id)?;
        let (backend, remote_id) = {
            let mut inner = session
                .inner
                .lock()
                .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;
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
            (backend, remote_id)
        };

        let prompt_res = match &backend {
            SessionBackend::Acp(client) => client.prompt(&remote_id, text, ACP_PROMPT_TIMEOUT),
            SessionBackend::ClaudeCli(client) => {
                client.prompt(text, model, effort, ACP_PROMPT_TIMEOUT)
            }
        };
        let mut inner = session
            .inner
            .lock()
            .map_err(|_| AppError::AgentError("Session lock poisoned".into()))?;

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
            let _ = entry.tx.send(decision);
            Ok(())
        } else {
            Err(AppError::NotFound(format!(
                "Pending permission request not found: {request_id}"
            )))
        }
    }

    pub fn get_session_detail(&self, session_id: &str) -> Result<AgentSessionDetail, AppError> {
        let session = self.get_arc(session_id)?;
        Ok(session.detail())
    }

    pub fn close_session(&self, session_id: &str) -> Result<(), AppError> {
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

    pub fn active_session_count(&self) -> usize {
        self.sessions.lock().map(|m| m.len()).unwrap_or(0)
    }

    pub fn shutdown_all(&self) {
        let sessions: Vec<Arc<ManagedAcpSession>> = if let Ok(mut map) = self.sessions.lock() {
            map.drain().map(|(_, s)| s).collect()
        } else {
            Vec::new()
        };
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

        manager.shutdown_all();
    }
}
