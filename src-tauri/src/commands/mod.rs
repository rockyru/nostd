use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::error::AppError;
use crate::handoff::{self, ExternalEditorId, ExternalEditorInfo};
use crate::terminal::PtyManager;
use crate::workspace::{DirEntry, FileContent, SaveResult, WorkspaceInfo, WorkspaceService};

pub struct AppState {
    pub workspace: WorkspaceService,
    pub pty: Arc<PtyManager>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PtyDataPayload {
    session_id: String,
    data: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PtyExitPayload {
    session_id: String,
    exit_code: Option<u32>,
}

#[tauri::command]
pub fn open_workspace(state: State<'_, AppState>, path: String) -> Result<WorkspaceInfo, AppError> {
    state.workspace.open_workspace(&PathBuf::from(path))
}

#[tauri::command]
pub fn get_workspace(state: State<'_, AppState>) -> Result<Option<WorkspaceInfo>, AppError> {
    state.workspace.get_workspace()
}

#[tauri::command]
pub fn list_directory(
    state: State<'_, AppState>,
    relative_path: Option<String>,
) -> Result<Vec<DirEntry>, AppError> {
    state.workspace.list_directory(relative_path.as_deref())
}

#[tauri::command]
pub fn read_file(
    state: State<'_, AppState>,
    relative_path: String,
) -> Result<FileContent, AppError> {
    state.workspace.read_file(&relative_path)
}

#[tauri::command]
pub fn write_file(
    state: State<'_, AppState>,
    relative_path: String,
    content: String,
) -> Result<SaveResult, AppError> {
    state.workspace.write_file(&relative_path, &content)
}

#[tauri::command]
pub fn pty_spawn(
    app: AppHandle,
    state: State<'_, AppState>,
    cols: u16,
    rows: u16,
) -> Result<String, AppError> {
    let cwd = state.workspace.current_root()?;
    let app_data = app.clone();
    let app_exit = app;

    state.pty.spawn_session(
        cwd,
        cols,
        rows,
        move |session_id, data| {
            let _ = app_data.emit("pty:data", PtyDataPayload { session_id, data });
        },
        move |session_id, exit_code| {
            let _ = app_exit.emit(
                "pty:exit",
                PtyExitPayload {
                    session_id,
                    exit_code,
                },
            );
        },
    )
}

#[tauri::command]
pub fn pty_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> Result<(), AppError> {
    state.pty.write(&session_id, &data)
}

#[tauri::command]
pub fn pty_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    state.pty.resize(&session_id, cols, rows)
}

#[tauri::command]
pub fn pty_interrupt(state: State<'_, AppState>, session_id: String) -> Result<(), AppError> {
    state.pty.interrupt(&session_id)
}

#[tauri::command]
pub fn pty_close(state: State<'_, AppState>, session_id: String) -> Result<(), AppError> {
    state.pty.close(&session_id)
}

#[tauri::command]
pub fn detect_external_editors() -> Vec<ExternalEditorInfo> {
    handoff::detect_external_editors()
}

#[tauri::command]
pub fn open_in_external_editor(
    state: State<'_, AppState>,
    editor_id: ExternalEditorId,
    relative_path: Option<String>,
) -> Result<(), AppError> {
    let target = state
        .workspace
        .resolve_existing_target(relative_path.as_deref())?;
    handoff::open_in_external_editor(editor_id, &target)
}
