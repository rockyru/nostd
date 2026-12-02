//! HTTP routes for the phone (ADR 0004). Every `/api` route except pairing
//! needs a device token; each maps onto one `AgentManager` call. Reading
//! needs a shared chat; changing one (see `control.rs`) also needs a device
//! with the `control` scope.

use std::path::Path;
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use super::pairing::{PairError, PairingState};
use super::{hash_token, new_device_token};
use crate::agents::manager::{
    AgentManager, AgentSessionSummary, PendingPermissionItem, PromptLogEntry,
};
use crate::agents::protocol::{AgentEvent, ApprovalMode, Provider, SessionState};
use crate::agents::redaction::{redact_json_strings, redact_secrets};
use crate::storage::{RemoteDevice, RemoteScope, StorageService};

/// First load of a long session sends at most this many events.
const MAX_EVENTS_PER_RESPONSE: usize = 3_000;
const MAX_TOKEN_LEN: usize = 128;
const LAST_PROMPT_PREVIEW_CHARS: usize = 140;

const HTML_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
img-src 'self' data:; connect-src 'self'; manifest-src 'self'; font-src 'self'; \
frame-ancestors 'none'; base-uri 'none'; form-action 'none'; object-src 'none'";

/// Built frontend files (`dist/`), resolved by Tauri in the app.
pub trait AssetSource: Send + Sync {
    /// `(bytes, mime type)` for a path relative to the dist root.
    fn get(&self, path: &str) -> Option<(Vec<u8>, String)>;
}

#[derive(Clone)]
pub struct ServerCtx {
    pub agents: Arc<AgentManager>,
    pub storage: Arc<StorageService>,
    pub pairing: Arc<PairingState>,
    pub assets: Arc<dyn AssetSource>,
    /// Tells the desktop what a phone did, so its UI follows along.
    pub on_event: Arc<dyn Fn(RemoteNotice) + Send + Sync>,
}

/// Something a phone did that the desktop should reflect.
#[derive(Debug, Clone)]
pub enum RemoteNotice {
    Paired(RemoteDevice),
    /// A prompt from a phone started a turn.
    PromptStarted {
        device: RemoteDevice,
        entry: PromptLogEntry,
        summary: AgentSessionSummary,
    },
    /// The session's state changed because of a phone (turn ended, stopped).
    State(AgentSessionSummary),
    PermissionAnswered {
        device: RemoteDevice,
        session_id: String,
        request_id: serde_json::Value,
        allowed: bool,
    },
    /// A phone action changed the audit log.
    Audited,
}

pub fn router(ctx: ServerCtx) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/remote-manifest.webmanifest", get(manifest))
        .route("/remote-icon.svg", get(icon))
        .route("/remote-icon.png", get(icon_png))
        .route("/assets/{file}", get(asset))
        .route("/api/pair", post(pair))
        .route("/api/me", get(me))
        .route("/api/sessions", get(list_sessions))
        .route("/api/sessions/{id}", get(session_detail))
        .route("/api/sessions/{id}/prompt", post(super::control::prompt))
        .route("/api/sessions/{id}/stop", post(super::control::stop))
        .route(
            "/api/sessions/{id}/permissions",
            post(super::control::answer_permission),
        )
        .fallback(not_found)
        .layer(axum::middleware::map_response(security_headers))
        .with_state(ctx)
}

async fn security_headers(mut res: Response) -> Response {
    let h = res.headers_mut();
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert("x-frame-options", HeaderValue::from_static("DENY"));
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    res
}

#[derive(Debug, Serialize)]
struct ApiError {
    error: String,
}

pub(super) fn api_error(status: StatusCode, msg: &str) -> Response {
    (
        status,
        Json(ApiError {
            error: msg.to_string(),
        }),
    )
        .into_response()
}

async fn not_found() -> Response {
    api_error(StatusCode::NOT_FOUND, "Not found")
}

// ---------------------------------------------------------------- assets

fn serve_asset(ctx: &ServerCtx, path: &str, cache: &'static str) -> Response {
    let Some((bytes, mime)) = ctx.assets.get(path) else {
        return api_error(
            StatusCode::NOT_FOUND,
            "Phone app not built; run `pnpm build` and restart remote control",
        );
    };
    let mut res = (StatusCode::OK, bytes).into_response();
    let h = res.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&mime) {
        h.insert(header::CONTENT_TYPE, v);
    }
    if mime.starts_with("text/html") {
        h.insert(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(HTML_CSP),
        );
    }
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    res
}

async fn index(State(ctx): State<ServerCtx>) -> Response {
    serve_asset(&ctx, "remote.html", "no-cache")
}

async fn manifest(State(ctx): State<ServerCtx>) -> Response {
    serve_asset(&ctx, "remote-manifest.webmanifest", "no-cache")
}

async fn icon(State(ctx): State<ServerCtx>) -> Response {
    serve_asset(&ctx, "remote-icon.svg", "no-cache")
}

async fn icon_png(State(ctx): State<ServerCtx>) -> Response {
    serve_asset(&ctx, "remote-icon.png", "no-cache")
}

/// Hashed build files: plain names only, no directories or dot-files.
pub(crate) fn is_safe_asset_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

async fn asset(State(ctx): State<ServerCtx>, UrlPath(file): UrlPath<String>) -> Response {
    if !is_safe_asset_name(&file) {
        return not_found().await;
    }
    // Vite file names carry a content hash, so they can be cached for good.
    serve_asset(
        &ctx,
        &format!("assets/{file}"),
        "public, max-age=31536000, immutable",
    )
}

// ---------------------------------------------------------------- auth

#[derive(Debug, Clone, Copy)]
pub(super) enum AuthError {
    Unauthorized,
    Lookup,
}

impl IntoResponse for AuthError {
    fn into_response(self) -> Response {
        match self {
            Self::Unauthorized => api_error(StatusCode::UNAUTHORIZED, "Pair this device again"),
            Self::Lookup => api_error(StatusCode::INTERNAL_SERVER_ERROR, "Device lookup failed"),
        }
    }
}

pub(super) fn authenticate(
    ctx: &ServerCtx,
    headers: &HeaderMap,
) -> Result<RemoteDevice, AuthError> {
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty() && t.len() <= MAX_TOKEN_LEN)
        .ok_or(AuthError::Unauthorized)?;
    match ctx.storage.touch_remote_device(&hash_token(token)) {
        Ok(Some(device)) => Ok(device),
        Ok(None) => Err(AuthError::Unauthorized),
        Err(_) => Err(AuthError::Lookup),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PairBody {
    code: String,
    device_name: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct PairResponse {
    token: String,
    device: RemoteDevice,
}

async fn pair(State(ctx): State<ServerCtx>, Json(body): Json<PairBody>) -> Response {
    if body.code.len() > 16 {
        return api_error(StatusCode::BAD_REQUEST, "Invalid code");
    }
    match ctx.pairing.try_consume(&body.code) {
        Ok(()) => {}
        Err(PairError::Wrong) => {
            return api_error(StatusCode::UNAUTHORIZED, "Wrong code");
        }
        Err(PairError::NoActiveCode | PairError::Expired) => {
            return api_error(
                StatusCode::GONE,
                "No active pairing code. On the Mac, open Settings → Remote control → Pair a phone.",
            );
        }
    }
    let token = match new_device_token() {
        Ok(t) => t,
        Err(_) => return api_error(StatusCode::INTERNAL_SERVER_ERROR, "Pairing failed"),
    };
    let id = uuid::Uuid::new_v4().to_string();
    let name = body.device_name.as_deref().unwrap_or("Phone");
    match ctx
        .storage
        .insert_remote_device(&id, name, &hash_token(&token), RemoteScope::View)
    {
        Ok(device) => {
            (ctx.on_event)(RemoteNotice::Paired(device.clone()));
            Json(PairResponse { token, device }).into_response()
        }
        Err(e) => api_error(StatusCode::CONFLICT, &e.to_string()),
    }
}

async fn me(State(ctx): State<ServerCtx>, headers: HeaderMap) -> Response {
    match authenticate(&ctx, &headers) {
        Ok(device) => Json(device).into_response(),
        Err(e) => e.into_response(),
    }
}

// ---------------------------------------------------------------- sessions

/// What the phone needs to list a session. Shows the folder name, not the
/// full path.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSessionSummary {
    id: String,
    provider: Provider,
    state: SessionState,
    approval_mode: ApprovalMode,
    agent_name: Option<String>,
    folder: String,
    last_error: Option<String>,
    pending_approvals: usize,
    last_prompt: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RemoteSessionDetail {
    summary: RemoteSessionSummary,
    events: Vec<AgentEvent>,
    /// Older events were left out of this response.
    truncated: bool,
    pending_permissions: Vec<PendingPermissionItem>,
    prompts: Vec<PromptLogEntry>,
}

fn folder_name(workdir: &str) -> String {
    Path::new(workdir)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(super) fn preview(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = flat.chars().take(LAST_PROMPT_PREVIEW_CHARS).collect();
    if flat.chars().count() > LAST_PROMPT_PREVIEW_CHARS {
        out.push('…');
    }
    redact_secrets(&out)
}

fn summarize(agents: &AgentManager, session_id: &str) -> Option<RemoteSessionSummary> {
    let detail = agents
        .get_session_detail_since(session_id, Some(u64::MAX))
        .ok()?;
    let prompts = agents.prompt_log(session_id).unwrap_or_default();
    let s = detail.summary;
    Some(RemoteSessionSummary {
        folder: folder_name(&s.workdir),
        id: s.id,
        provider: s.provider,
        state: s.state,
        approval_mode: s.approval_mode,
        agent_name: s.agent_name,
        last_error: s.last_error.as_deref().map(redact_secrets),
        pending_approvals: detail.pending_permissions.len(),
        last_prompt: prompts.last().map(|p| preview(&p.text)),
    })
}

async fn list_sessions(State(ctx): State<ServerCtx>, headers: HeaderMap) -> Response {
    if let Err(e) = authenticate(&ctx, &headers) {
        return e.into_response();
    }
    let agents = Arc::clone(&ctx.agents);
    let list = tokio::task::spawn_blocking(move || {
        agents
            .list_summaries()
            .iter()
            .filter(|s| s.state != SessionState::Closed && s.remote_shared)
            .filter_map(|s| summarize(&agents, &s.id))
            .collect::<Vec<_>>()
    })
    .await;
    match list {
        Ok(list) => Json(list).into_response(),
        Err(_) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "Session list failed"),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailQuery {
    /// Return events with `sequence >= since`.
    since: Option<u64>,
    /// Return prompts with `id > promptsAfter`.
    prompts_after: Option<u64>,
}

pub(crate) fn build_detail(
    agents: &AgentManager,
    session_id: &str,
    since: Option<u64>,
    prompts_after: Option<u64>,
) -> Option<RemoteSessionDetail> {
    let detail = agents.get_session_detail_since(session_id, since).ok()?;
    // Chats the user has not shared look the same as missing ones.
    if !detail.summary.remote_shared {
        return None;
    }
    let summary = summarize(agents, session_id)?;
    let mut events = detail.events;
    let truncated = events.len() > MAX_EVENTS_PER_RESPONSE;
    if truncated {
        events.drain(..events.len() - MAX_EVENTS_PER_RESPONSE);
    }
    let mut events_json = serde_json::to_value(&events).ok()?;
    redact_json_strings(&mut events_json);
    let events: Vec<AgentEvent> = serde_json::from_value(events_json).ok()?;
    let after = prompts_after.unwrap_or(0);
    let prompts = agents
        .prompt_log(session_id)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| p.id > after)
        .map(|mut p| {
            p.text = redact_secrets(&p.text);
            p
        })
        .collect();
    let pending_permissions = detail
        .pending_permissions
        .into_iter()
        .map(|mut p| {
            p.title = redact_secrets(&p.title);
            p
        })
        .collect();
    Some(RemoteSessionDetail {
        summary,
        events,
        truncated,
        pending_permissions,
        prompts,
    })
}

async fn session_detail(
    State(ctx): State<ServerCtx>,
    headers: HeaderMap,
    UrlPath(id): UrlPath<String>,
    Query(q): Query<DetailQuery>,
) -> Response {
    if let Err(e) = authenticate(&ctx, &headers) {
        return e.into_response();
    }
    if id.len() > 100 {
        return not_found().await;
    }
    let agents = Arc::clone(&ctx.agents);
    let detail =
        tokio::task::spawn_blocking(move || build_detail(&agents, &id, q.since, q.prompts_after))
            .await;
    match detail {
        Ok(Some(d)) => Json(d).into_response(),
        Ok(None) => api_error(StatusCode::NOT_FOUND, "Session not found"),
        Err(_) => api_error(StatusCode::INTERNAL_SERVER_ERROR, "Session read failed"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tower::ServiceExt;

    struct FakeAssets;
    impl AssetSource for FakeAssets {
        fn get(&self, path: &str) -> Option<(Vec<u8>, String)> {
            match path {
                "remote.html" => Some((b"<html></html>".to_vec(), "text/html".into())),
                "assets/app-1.js" => Some((b"1".to_vec(), "text/javascript".into())),
                _ => None,
            }
        }
    }

    fn ctx() -> (tempfile::TempDir, ServerCtx, Arc<AtomicUsize>) {
        let dir = tempfile::tempdir().unwrap();
        let storage = Arc::new(StorageService::open_path(&dir.path().join("n.db")).unwrap());
        let paired = Arc::new(AtomicUsize::new(0));
        let p2 = Arc::clone(&paired);
        let ctx = ServerCtx {
            agents: Arc::new(AgentManager::new()),
            storage,
            pairing: Arc::new(PairingState::default()),
            assets: Arc::new(FakeAssets),
            on_event: Arc::new(move |n| {
                if matches!(n, RemoteNotice::Paired(_)) {
                    p2.fetch_add(1, Ordering::SeqCst);
                }
            }),
        };
        (dir, ctx, paired)
    }

    async fn send(ctx: &ServerCtx, req: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
        let res = router(ctx.clone()).oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        let body = res.into_body().collect().await.unwrap().to_bytes().to_vec();
        (status, headers, body)
    }

    fn get_req(uri: &str, token: Option<&str>) -> Request<Body> {
        let mut b = Request::builder().uri(uri);
        if let Some(t) = token {
            b = b.header("authorization", format!("Bearer {t}"));
        }
        b.body(Body::empty()).unwrap()
    }

    fn pair_req(code: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri("/api/pair")
            .header("content-type", "application/json")
            .body(Body::from(format!(
                r#"{{"code":"{code}","deviceName":"iPhone"}}"#
            )))
            .unwrap()
    }

    #[tokio::test]
    async fn api_requires_a_paired_token() {
        let (_d, ctx, _) = ctx();
        for uri in ["/api/me", "/api/sessions", "/api/sessions/x"] {
            let (status, _, _) = send(&ctx, get_req(uri, None)).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
            let (status, _, _) = send(&ctx, get_req(uri, Some("made-up"))).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{uri}");
        }
    }

    #[tokio::test]
    async fn pairing_issues_a_token_that_works_until_revoked() {
        let (_d, ctx, paired) = ctx();
        let (status, _, _) = send(&ctx, pair_req("123456")).await;
        assert_eq!(status, StatusCode::GONE, "no code started yet");

        let code = ctx.pairing.start().unwrap();
        let (status, _, body) = send(&ctx, pair_req(&code)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(paired.load(Ordering::SeqCst), 1);
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let token = v["token"].as_str().unwrap().to_string();
        assert_eq!(v["device"]["name"], "iPhone");
        assert_eq!(v["device"]["scope"], "view");

        // The code is single use.
        let (status, _, _) = send(&ctx, pair_req(&code)).await;
        assert_eq!(status, StatusCode::GONE);

        let (status, _, body) = send(&ctx, get_req("/api/sessions", Some(&token))).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"[]");
        let (status, _, _) = send(&ctx, get_req("/api/sessions/missing", Some(&token))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let id = v["device"]["id"].as_str().unwrap();
        ctx.storage.delete_remote_device(id).unwrap();
        let (status, _, _) = send(&ctx, get_req("/api/me", Some(&token))).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn wrong_code_is_unauthorized() {
        let (_d, ctx, _) = ctx();
        let code = ctx.pairing.start().unwrap();
        let wrong = if code == "999999" { "999998" } else { "999999" };
        let (status, _, _) = send(&ctx, pair_req(wrong)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(ctx.pairing.is_active());
    }

    #[tokio::test]
    async fn serves_only_the_phone_app_files_with_headers() {
        let (_d, ctx, _) = ctx();
        let (status, headers, body) = send(&ctx, get_req("/", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"<html></html>");
        assert!(headers[header::CONTENT_SECURITY_POLICY]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'"));
        assert_eq!(headers["x-content-type-options"], "nosniff");

        let (status, headers, _) = send(&ctx, get_req("/assets/app-1.js", None)).await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("immutable"));

        for uri in [
            "/assets/..%2Fremote.html",
            "/assets/.env",
            "/index.html",
            "/assets/missing.js",
        ] {
            let (status, _, _) = send(&ctx, get_req(uri, None)).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{uri}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_shared_chats_reach_the_phone() {
        let (_d, ctx, _) = ctx();
        let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .to_path_buf();
        let args = vec![
            repo.join("fixtures/fake-agents/fake_acp_agent.mjs")
                .to_string_lossy()
                .to_string(),
            "--mode".to_string(),
            "streaming-keepalive".to_string(),
        ];
        let agents = Arc::clone(&ctx.agents);
        let sid = tokio::task::spawn_blocking(move || {
            let s = agents
                .start_acp_with_program(
                    Provider::Antigravity,
                    &crate::platform::resolve_node_binary(),
                    &args,
                    &repo,
                    |_| {},
                    |_| {},
                )
                .unwrap();
            agents.send_prompt(&s.id, "hello").unwrap();
            s.id
        })
        .await
        .unwrap();

        let code = ctx.pairing.start().unwrap();
        let (_, _, body) = send(&ctx, pair_req(&code)).await;
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let token = v["token"].as_str().unwrap().to_string();
        let detail_uri = format!("/api/sessions/{sid}");

        let (_, _, body) = send(&ctx, get_req("/api/sessions", Some(&token))).await;
        assert_eq!(body, b"[]", "not shared yet");
        let (status, _, _) = send(&ctx, get_req(&detail_uri, Some(&token))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        ctx.agents.set_remote_shared(&sid, true).unwrap();
        let (_, _, body) = send(&ctx, get_req("/api/sessions", Some(&token))).await;
        let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(list[0]["id"], sid.as_str());
        assert_eq!(list[0]["lastPrompt"], "hello");
        let (status, _, body) = send(&ctx, get_req(&detail_uri, Some(&token))).await;
        assert_eq!(status, StatusCode::OK);
        let d: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(d["prompts"][0]["text"], "hello");
        assert!(!d["events"].as_array().unwrap().is_empty());

        ctx.agents.set_remote_shared(&sid, false).unwrap();
        let (status, _, _) = send(&ctx, get_req(&detail_uri, Some(&token))).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "unsharing hides it at once");
        ctx.agents.close_session(&sid).unwrap();
    }

    #[test]
    fn asset_names() {
        assert!(is_safe_asset_name("remote-Bx9_a.js"));
        for bad in ["", ".env", "a/b.js", "..", "a..b", "a b.js", "a%2f.js"] {
            assert!(!is_safe_asset_name(bad), "{bad}");
        }
    }

    #[test]
    fn previews_are_flat_bounded_and_redacted() {
        let p = preview("fix\n\nthe   bug");
        assert_eq!(p, "fix the bug");
        assert!(preview(&"x".repeat(500)).ends_with('…'));
        let secret = preview("use ghp_abcdefghijklmnopqrstuvwxyz0123456789 now");
        assert!(!secret.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
    }

    #[test]
    fn folder_is_basename_only() {
        assert_eq!(folder_name("/Users/me/dev/app"), "app");
    }
}
