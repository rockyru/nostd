//! RC-2 (ADR 0004): routes that change a session from a phone. Each one
//! needs a device with the `control` scope and a chat the user shared, and
//! is written to the audit log. There is no route for auto-approval,
//! "always allow", files, terminals or git.

use std::sync::{Arc, Mutex};

use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};

use super::server::{api_error, authenticate, preview, AuthError, RemoteNotice, ServerCtx};
use crate::agents::protocol::{PermissionDecision, SessionState};
use crate::agents::redaction::redact_secrets;
use crate::storage::{RemoteAction, RemoteDevice, RemoteScope};

/// Phones type short prompts; this also bounds what one request can send.
pub(crate) const MAX_REMOTE_PROMPT_CHARS: usize = 20_000;

#[derive(Debug, Clone, Copy)]
pub(super) enum ControlError {
    Auth(AuthError),
    ViewOnly,
    NotShared,
}

impl IntoResponse for ControlError {
    fn into_response(self) -> Response {
        match self {
            Self::Auth(e) => e.into_response(),
            Self::ViewOnly => api_error(
                StatusCode::FORBIDDEN,
                "This phone can only view. On the Mac, open Settings → Remote control and allow control for it.",
            ),
            Self::NotShared => api_error(StatusCode::NOT_FOUND, "Session not found"),
        }
    }
}

/// A `control` device acting on a shared, live chat.
fn authorize(ctx: &ServerCtx, headers: &HeaderMap, id: &str) -> Result<RemoteDevice, ControlError> {
    let device = authenticate(ctx, headers).map_err(ControlError::Auth)?;
    let shared = id.len() <= 100
        && ctx
            .agents
            .get_session_detail_since(id, Some(u64::MAX))
            .is_ok_and(|d| d.summary.remote_shared && d.summary.state != SessionState::Closed);
    if !shared {
        return Err(ControlError::NotShared);
    }
    if device.scope != RemoteScope::Control {
        return Err(ControlError::ViewOnly);
    }
    Ok(device)
}

fn audit(ctx: &ServerCtx, device: &RemoteDevice, id: &str, action: RemoteAction, detail: &str) {
    if let Err(e) = ctx
        .storage
        .record_remote_action(device, id, action, &redact_secrets(detail))
    {
        eprintln!("nostd: remote audit failed: {e}");
    }
    (ctx.on_event)(RemoteNotice::Audited);
}

fn current_summary_notice(ctx: &ServerCtx, id: &str) {
    if let Ok(d) = ctx.agents.get_session_detail_since(id, Some(u64::MAX)) {
        (ctx.on_event)(RemoteNotice::State(d.summary));
    }
}

#[derive(Debug, Deserialize)]
pub(super) struct PromptBody {
    text: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PromptAccepted {
    prompt_id: u64,
}

type StartSender = tokio::sync::oneshot::Sender<Result<u64, String>>;

/// Starts a turn and answers as soon as it is running (`202`); the reply
/// streams through the normal detail polling.
pub(super) async fn prompt(
    State(ctx): State<ServerCtx>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<PromptBody>,
) -> Response {
    let device = match authorize(&ctx, &headers, &id) {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    let text = body.text.trim().to_string();
    if text.is_empty() {
        return api_error(StatusCode::BAD_REQUEST, "Type a message first");
    }
    if text.chars().count() > MAX_REMOTE_PROMPT_CHARS {
        return api_error(
            StatusCode::BAD_REQUEST,
            &format!("Messages from the phone are limited to {MAX_REMOTE_PROMPT_CHARS} characters"),
        );
    }

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<u64, String>>();
    let tx: Arc<Mutex<Option<StartSender>>> = Arc::new(Mutex::new(Some(tx)));
    let take_tx = |tx: &Arc<Mutex<Option<StartSender>>>| tx.lock().ok().and_then(|mut g| g.take());

    let worker_ctx = ctx.clone();
    let hook_tx = Arc::clone(&tx);
    tokio::task::spawn_blocking(move || {
        let ctx = worker_ctx;
        let hook_ctx = ctx.clone();
        let hook_device = device.clone();
        let hook_id = id.clone();
        let hook_text = text.clone();
        let hook = Box::new(
            move |entry: crate::agents::manager::PromptLogEntry, summary| {
                audit(
                    &hook_ctx,
                    &hook_device,
                    &hook_id,
                    RemoteAction::Prompt,
                    &hook_text,
                );
                let prompt_id = entry.id;
                let mut entry = entry;
                entry.text = redact_secrets(&entry.text);
                (hook_ctx.on_event)(RemoteNotice::PromptStarted {
                    device: hook_device,
                    entry,
                    summary,
                });
                if let Some(tx) = take_tx(&hook_tx) {
                    let _ = tx.send(Ok(prompt_id));
                }
            },
        );
        let result = ctx.agents.send_remote_prompt(&id, &text, hook);
        match take_tx(&tx) {
            // Failed before the turn started: tell the phone.
            Some(tx) => {
                let msg = match result {
                    Err(e) => redact_secrets(&e.to_string()),
                    Ok(_) => "The turn did not start".to_string(),
                };
                let _ = tx.send(Err(msg));
            }
            // The turn ran; the desktop needs the final state to save it.
            None => current_summary_notice(&ctx, &id),
        }
    });

    match rx.await {
        Ok(Ok(prompt_id)) => {
            (StatusCode::ACCEPTED, Json(PromptAccepted { prompt_id })).into_response()
        }
        Ok(Err(msg)) => api_error(StatusCode::CONFLICT, &msg),
        Err(_) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "Sending failed"),
    }
}

pub(super) async fn stop(
    State(ctx): State<ServerCtx>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
) -> Response {
    let device = match authorize(&ctx, &headers, &id) {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    let worker = ctx.clone();
    let res = tokio::task::spawn_blocking(move || {
        let summary = worker.agents.cancel_prompt(&id)?;
        audit(&worker, &device, &id, RemoteAction::Stop, "");
        (worker.on_event)(RemoteNotice::State(summary));
        Ok::<_, crate::error::AppError>(())
    })
    .await;
    match res {
        Ok(Ok(())) => StatusCode::NO_CONTENT.into_response(),
        Ok(Err(e)) => api_error(StatusCode::CONFLICT, &redact_secrets(&e.to_string())),
        Err(_) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "Stopping failed"),
    }
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum PhoneDecision {
    Allow,
    Deny,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AnswerBody {
    request_id: serde_json::Value,
    decision: PhoneDecision,
}

/// Allow once or deny. "Always allow" is only offered on the Mac.
pub(super) async fn answer_permission(
    State(ctx): State<ServerCtx>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Json(body): Json<AnswerBody>,
) -> Response {
    let device = match authorize(&ctx, &headers, &id) {
        Ok(d) => d,
        Err(e) => return e.into_response(),
    };
    let pending = ctx
        .agents
        .get_session_detail_since(&id, Some(u64::MAX))
        .ok()
        .and_then(|d| {
            d.pending_permissions
                .into_iter()
                .find(|p| p.request_id == body.request_id)
        });
    let Some(pending) = pending else {
        return api_error(StatusCode::CONFLICT, "Already answered");
    };
    let (decision, action) = match body.decision {
        PhoneDecision::Allow => (PermissionDecision::AllowOnce, RemoteAction::Allow),
        PhoneDecision::Deny => (PermissionDecision::Deny, RemoteAction::Deny),
    };
    // First answer wins: if the Mac answered in between, this fails.
    if ctx
        .agents
        .respond_permission(&id, &body.request_id, decision)
        .is_err()
    {
        return api_error(StatusCode::CONFLICT, "Already answered");
    }
    audit(
        &ctx,
        &device,
        &id,
        action,
        &preview(&format!("{}: {}", pending.tool_name, pending.title)),
    );
    (ctx.on_event)(RemoteNotice::PermissionAnswered {
        device,
        session_id: id,
        request_id: body.request_id,
        allowed: action == RemoteAction::Allow,
    });
    StatusCode::NO_CONTENT.into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::manager::AgentManager;
    use crate::agents::protocol::Provider;
    use crate::remote::{router, AssetSource, PairingState};
    use crate::storage::StorageService;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::time::Duration;
    use tower::ServiceExt;

    struct NoAssets;
    impl AssetSource for NoAssets {
        fn get(&self, _: &str) -> Option<(Vec<u8>, String)> {
            None
        }
    }

    struct Rig {
        _dir: tempfile::TempDir,
        ctx: ServerCtx,
        notices: Arc<Mutex<Vec<&'static str>>>,
    }

    fn rig() -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let notices: Arc<Mutex<Vec<&'static str>>> = Arc::default();
        let n2 = Arc::clone(&notices);
        let ctx = ServerCtx {
            agents: Arc::new(AgentManager::new()),
            storage: Arc::new(StorageService::open_path(&dir.path().join("n.db")).unwrap()),
            pairing: Arc::new(PairingState::default()),
            assets: Arc::new(NoAssets),
            on_event: Arc::new(move |n| {
                let tag = match n {
                    RemoteNotice::Paired(_) => "paired",
                    RemoteNotice::PromptStarted { .. } => "prompt",
                    RemoteNotice::State(_) => "state",
                    RemoteNotice::PermissionAnswered { .. } => "answered",
                    RemoteNotice::Audited => "audited",
                };
                n2.lock().unwrap().push(tag);
            }),
        };
        Rig {
            _dir: dir,
            ctx,
            notices,
        }
    }

    fn saw(r: &Rig, tag: &str) -> bool {
        r.notices.lock().unwrap().contains(&tag)
    }

    async fn start_session(ctx: &ServerCtx, mode: &str) -> String {
        let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf();
        let args = vec![
            repo.join("fixtures/fake-agents/fake_acp_agent.mjs")
                .to_string_lossy()
                .to_string(),
            "--mode".to_string(),
            mode.to_string(),
        ];
        let agents = Arc::clone(&ctx.agents);
        tokio::task::spawn_blocking(move || {
            agents
                .start_acp_with_program(
                    Provider::Antigravity,
                    &crate::platform::resolve_node_binary(),
                    &args,
                    &repo,
                    |_| {},
                    |_| {},
                )
                .unwrap()
                .id
        })
        .await
        .unwrap()
    }

    fn device(ctx: &ServerCtx, scope: RemoteScope) -> String {
        let token = crate::remote::new_device_token().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        ctx.storage
            .insert_remote_device(&id, "iPhone", &crate::remote::hash_token(&token), scope)
            .unwrap();
        token
    }

    async fn post(ctx: &ServerCtx, uri: &str, token: &str, body: &str) -> (StatusCode, String) {
        let req = Request::builder()
            .method("POST")
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = router(ctx.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn wait_until(mut f: impl FnMut() -> bool) {
        for _ in 0..250 {
            if f() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("condition never became true");
    }

    fn state(ctx: &ServerCtx, sid: &str) -> SessionState {
        ctx.agents.get_session_detail(sid).unwrap().summary.state
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn control_needs_a_shared_chat_and_the_control_scope() {
        let r = rig();
        let sid = start_session(&r.ctx, "streaming-keepalive").await;
        let viewer = device(&r.ctx, RemoteScope::View);
        let controller = device(&r.ctx, RemoteScope::Control);
        let uri = format!("/api/sessions/{sid}/prompt");

        let (status, _) = post(&r.ctx, &uri, &controller, r#"{"text":"hi"}"#).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "not shared");

        r.ctx.agents.set_remote_shared(&sid, true).unwrap();
        let (status, body) = post(&r.ctx, &uri, &viewer, r#"{"text":"hi"}"#).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert!(body.contains("only view"));
        let (status, _) = post(&r.ctx, &uri, "made-up", r#"{"text":"hi"}"#).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = post(&r.ctx, &uri, &controller, r#"{"text":"   "}"#).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let long = format!(
            r#"{{"text":"{}"}}"#,
            "x".repeat(MAX_REMOTE_PROMPT_CHARS + 1)
        );
        let (status, _) = post(&r.ctx, &uri, &controller, &long).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(r.ctx.storage.list_remote_actions(10).unwrap().is_empty());
        r.ctx.agents.close_session(&sid).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn phone_prompt_runs_a_turn_and_rejects_a_second_one() {
        let r = rig();
        let sid = start_session(&r.ctx, "streaming-keepalive").await;
        r.ctx.agents.set_remote_shared(&sid, true).unwrap();
        let token = device(&r.ctx, RemoteScope::Control);
        let uri = format!("/api/sessions/{sid}/prompt");

        let (status, body) = post(&r.ctx, &uri, &token, r#"{"text":"run the tests"}"#).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{body}");
        assert!(body.contains("\"promptId\":1"));
        let (status, body) = post(&r.ctx, &uri, &token, r#"{"text":"again"}"#).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert!(body.contains("busy"));

        wait_until(|| state(&r.ctx, &sid) == SessionState::Ready).await;
        let log = r.ctx.agents.prompt_log(&sid).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].text, "run the tests");
        let actions = r.ctx.storage.list_remote_actions(10).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].action, RemoteAction::Prompt);
        assert_eq!(actions[0].detail, "run the tests");
        // The desktop hears that the turn started and that it ended.
        wait_until(|| saw(&r, "state")).await;
        assert!(saw(&r, "prompt"));
        r.ctx.agents.close_session(&sid).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn phone_answers_an_approval_once() {
        let r = rig();
        let sid = start_session(&r.ctx, "permission-flow").await;
        r.ctx.agents.set_remote_shared(&sid, true).unwrap();
        let token = device(&r.ctx, RemoteScope::Control);

        let (status, _) = post(
            &r.ctx,
            &format!("/api/sessions/{sid}/prompt"),
            &token,
            r#"{"text":"run-tool"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        wait_until(|| {
            !r.ctx
                .agents
                .get_session_detail(&sid)
                .unwrap()
                .pending_permissions
                .is_empty()
        })
        .await;
        let request_id = r
            .ctx
            .agents
            .get_session_detail(&sid)
            .unwrap()
            .pending_permissions[0]
            .request_id
            .clone();
        let uri = format!("/api/sessions/{sid}/permissions");
        let (status, _) = post(
            &r.ctx,
            &uri,
            &token,
            &format!(r#"{{"requestId":{request_id},"decision":"allow-always"}}"#),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "no always-allow from a phone"
        );
        let answer = format!(r#"{{"requestId":{request_id},"decision":"allow"}}"#);
        let (status, body) = post(&r.ctx, &uri, &token, &answer).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        let (status, body) = post(&r.ctx, &uri, &token, &answer).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert!(body.contains("Already answered"));

        let actions = r.ctx.storage.list_remote_actions(10).unwrap();
        assert_eq!(actions[0].action, RemoteAction::Allow);
        assert!(actions[0].detail.contains("Run shell command"));
        assert!(saw(&r, "answered"));
        r.ctx.agents.close_session(&sid).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn phone_stops_a_running_turn() {
        let r = rig();
        let sid = start_session(&r.ctx, "cancellable").await;
        r.ctx.agents.set_remote_shared(&sid, true).unwrap();
        let token = device(&r.ctx, RemoteScope::Control);
        let (status, _) = post(
            &r.ctx,
            &format!("/api/sessions/{sid}/prompt"),
            &token,
            r#"{"text":"long task"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED);
        wait_until(|| state(&r.ctx, &sid) == SessionState::Running).await;
        let (status, body) = post(&r.ctx, &format!("/api/sessions/{sid}/stop"), &token, "").await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        wait_until(|| state(&r.ctx, &sid) == SessionState::Ready).await;
        let actions = r.ctx.storage.list_remote_actions(10).unwrap();
        assert_eq!(actions[0].action, RemoteAction::Stop);
        r.ctx.agents.close_session(&sid).unwrap();
    }
}
