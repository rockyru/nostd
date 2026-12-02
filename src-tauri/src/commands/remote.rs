//! Settings-side commands for remote session control (ADR 0004).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use super::AppState;
use crate::error::AppError;
use crate::remote::{
    pairing_url, qr_svg, tailscale, tailscale_serve_command, AssetSource, RemoteControlService,
    RemoteNotice, ServerCtx, PAIRING_TTL,
};
use crate::storage::{
    remote_validate_public_url, RemoteAuditEntry, RemoteDevice, RemoteScope, RemoteSettings,
};

pub const REMOTE_PAIRED_EVENT: &str = "remote:paired";
const RECENT_ACTIONS: usize = 15;

/// Serves the built phone app from the frontend bundle.
struct TauriAssets(AppHandle);

impl AssetSource for TauriAssets {
    fn get(&self, path: &str) -> Option<(Vec<u8>, String)> {
        let asset = self.0.asset_resolver().get(path.to_string())?;
        Some((asset.bytes, asset.mime_type))
    }
}

pub const REMOTE_PROMPT_EVENT: &str = "remote:prompt";
pub const REMOTE_PERMISSION_ANSWERED_EVENT: &str = "remote:permission-answered";
pub const REMOTE_AUDIT_EVENT: &str = "remote:audit";

/// A prompt a phone sent, for the desktop chat (it keeps its own list).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RemotePromptPayload {
    session_id: String,
    prompt_id: u64,
    after_sequence: u64,
    text: String,
    device_name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionAnsweredPayload {
    session_id: String,
    request_id: serde_json::Value,
    allowed: bool,
    device_name: String,
}

fn emit_notice(app: &AppHandle, notice: RemoteNotice) {
    match notice {
        RemoteNotice::Paired(device) => {
            let _ = app.emit(REMOTE_PAIRED_EVENT, &device);
        }
        RemoteNotice::PromptStarted {
            device,
            entry,
            summary,
        } => {
            let _ = app.emit(
                REMOTE_PROMPT_EVENT,
                RemotePromptPayload {
                    session_id: summary.id.clone(),
                    prompt_id: entry.id,
                    after_sequence: entry.after_sequence,
                    text: entry.text,
                    device_name: device.name,
                },
            );
            let _ = app.emit("agent:state-changed", &summary);
        }
        RemoteNotice::State(summary) => {
            let _ = app.emit("agent:state-changed", &summary);
        }
        RemoteNotice::PermissionAnswered {
            device,
            session_id,
            request_id,
            allowed,
        } => {
            let _ = app.emit(
                REMOTE_PERMISSION_ANSWERED_EVENT,
                PermissionAnsweredPayload {
                    session_id,
                    request_id,
                    allowed,
                    device_name: device.name,
                },
            );
        }
        RemoteNotice::Audited => {
            let _ = app.emit(REMOTE_AUDIT_EVENT, ());
        }
    }
}

fn server_ctx(app: &AppHandle, state: &AppState, service: &RemoteControlService) -> ServerCtx {
    let emitter = app.clone();
    ServerCtx {
        agents: Arc::clone(&state.agents),
        storage: Arc::clone(&state.storage),
        pairing: Arc::clone(service.pairing()),
        assets: Arc::new(TauriAssets(app.clone())),
        on_event: Arc::new(move |notice| emit_notice(&emitter, notice)),
    }
}

/// Shared chats wait longer for approvals only while a phone that may
/// approve is paired and the server runs.
fn sync_remote_approvals(state: &AppState, service: &RemoteControlService) {
    let available =
        service.listening_port().is_some() && state.storage.has_control_device().unwrap_or(false);
    state.agents.set_remote_approvals(available);
}

/// Starts the server at app launch when the user left it enabled.
pub fn start_if_enabled(app: &AppHandle) {
    let state = app.state::<AppState>();
    let service = app.state::<RemoteControlService>();
    let Ok(settings) = state.storage.get_remote_settings() else {
        return;
    };
    if settings.enabled {
        if let Err(e) = service.start(settings.port, server_ctx(app, &state, &service)) {
            eprintln!("nostd: remote control did not start: {e}");
        }
    }
    sync_remote_approvals(&state, &service);
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteStatus {
    pub settings: RemoteSettings,
    pub listening_port: Option<u16>,
    pub serve_command: String,
    pub devices: Vec<RemoteDevice>,
    pub pairing_active: bool,
    /// Latest phone actions, newest first.
    pub recent_actions: Vec<RemoteAuditEntry>,
}

fn status(state: &AppState, service: &RemoteControlService) -> Result<RemoteStatus, AppError> {
    let settings = state.storage.get_remote_settings()?;
    Ok(RemoteStatus {
        serve_command: tailscale_serve_command(settings.port),
        settings,
        listening_port: service.listening_port(),
        devices: state.storage.list_remote_devices()?,
        pairing_active: service.pairing().is_active(),
        recent_actions: state.storage.list_remote_actions(RECENT_ACTIONS)?,
    })
}

#[tauri::command]
pub fn remote_get_status(
    state: State<'_, AppState>,
    service: State<'_, RemoteControlService>,
) -> Result<RemoteStatus, AppError> {
    status(&state, &service)
}

#[tauri::command]
pub fn remote_set_enabled(
    app: AppHandle,
    state: State<'_, AppState>,
    service: State<'_, RemoteControlService>,
    enabled: bool,
) -> Result<RemoteStatus, AppError> {
    let mut settings = state.storage.get_remote_settings()?;
    if enabled {
        service.start(settings.port, server_ctx(&app, &state, &service))?;
    } else {
        service.stop();
    }
    settings.enabled = enabled;
    state.storage.set_remote_settings(&settings)?;
    sync_remote_approvals(&state, &service);
    status(&state, &service)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteSettingsInput {
    pub port: u16,
    pub public_url: Option<String>,
}

#[tauri::command]
pub fn remote_update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    service: State<'_, RemoteControlService>,
    input: RemoteSettingsInput,
) -> Result<RemoteStatus, AppError> {
    if input.port < 1024 {
        return Err(AppError::InvalidInput(
            "Port must be between 1024 and 65535".into(),
        ));
    }
    let mut settings = state.storage.get_remote_settings()?;
    let public_url = remote_validate_public_url(input.public_url.as_deref())?;
    let port_changed = settings.port != input.port;
    if port_changed && settings.enabled {
        service.start(input.port, server_ctx(&app, &state, &service))?;
    }
    settings.port = input.port;
    settings.public_url = public_url;
    state.storage.set_remote_settings(&settings)?;
    status(&state, &service)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingTicket {
    pub code: String,
    pub url: String,
    pub qr_svg: String,
    pub expires_in_ms: u64,
}

#[tauri::command]
pub fn remote_start_pairing(
    state: State<'_, AppState>,
    service: State<'_, RemoteControlService>,
) -> Result<PairingTicket, AppError> {
    let Some(port) = service.listening_port() else {
        return Err(AppError::InvalidInput(
            "Turn remote control on before pairing".into(),
        ));
    };
    let settings = state.storage.get_remote_settings()?;
    let base = settings
        .public_url
        .unwrap_or_else(|| format!("http://127.0.0.1:{port}"));
    let code = service.pairing().start()?;
    let url = pairing_url(&base, &code);
    Ok(PairingTicket {
        qr_svg: qr_svg(&url)?,
        code,
        url,
        expires_in_ms: PAIRING_TTL.as_millis() as u64,
    })
}

#[tauri::command]
pub fn remote_cancel_pairing(service: State<'_, RemoteControlService>) {
    service.pairing().cancel();
}

#[tauri::command]
pub fn remote_revoke_device(
    state: State<'_, AppState>,
    service: State<'_, RemoteControlService>,
    device_id: String,
) -> Result<RemoteStatus, AppError> {
    state.storage.delete_remote_device(&device_id)?;
    sync_remote_approvals(&state, &service);
    status(&state, &service)
}

/// Lets a paired phone send prompts, stop turns and answer approvals in
/// shared chats (`control`), or only view them (`view`).
#[tauri::command]
pub fn remote_set_device_scope(
    state: State<'_, AppState>,
    service: State<'_, RemoteControlService>,
    device_id: String,
    scope: RemoteScope,
) -> Result<RemoteStatus, AppError> {
    state.storage.set_remote_device_scope(&device_id, scope)?;
    sync_remote_approvals(&state, &service);
    status(&state, &service)
}

/// This Mac's `https://<name>.ts.net` URL, if Tailscale is running.
#[tauri::command]
pub async fn remote_detect_tailscale() -> Result<Option<String>, AppError> {
    tauri::async_runtime::spawn_blocking(tailscale::detect_public_url)
        .await
        .map_err(|e| AppError::AgentError(format!("Tailscale check failed: {e}")))
}
