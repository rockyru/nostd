use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::error::AppError;
use crate::git::{self, GitBranchInfo, GitFileDiff, GitStatusSummary, GitWorktreeInfo};
use crate::handoff::{self, ExternalEditorId, ExternalEditorInfo};
use crate::storage::{
    AppSettings, PersistedTab, StorageService, WorkspaceRecord, WorkspaceSessionState,
};
use crate::terminal::PtyManager;
use crate::workspace::search::{self, SearchResponse};
use crate::workspace::watcher::WorkspaceWatcher;
use crate::workspace::{DirEntry, FileContent, SaveResult, WorkspaceInfo, WorkspaceService};

pub struct AppState {
    pub workspace: WorkspaceService,
    pub watcher: WorkspaceWatcher,
    pub storage: StorageService,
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
pub fn open_workspace(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
) -> Result<WorkspaceInfo, AppError> {
    let info = state.workspace.open_workspace(&PathBuf::from(path))?;
    state
        .storage
        .upsert_workspace(&info.canonical_path, &info.name)?;

    let mut settings = state.storage.get_settings()?;
    settings.last_workspace_path = Some(info.canonical_path.clone());
    let _ = state.storage.update_settings(&settings);

    let root = state.workspace.current_root()?;
    let app_fs = app;
    state.watcher.watch(root, move |payload| {
        let _ = app_fs.emit("workspace:fs-changed", payload);
    })?;

    Ok(info)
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
    expected_modified_ms: Option<u64>,
    force: Option<bool>,
) -> Result<SaveResult, AppError> {
    let force_write = force.unwrap_or(expected_modified_ms.is_none());
    state
        .workspace
        .write_file_checked(&relative_path, &content, expected_modified_ms, force_write)
}

#[tauri::command]
pub fn list_recent_workspaces(
    state: State<'_, AppState>,
) -> Result<Vec<WorkspaceRecord>, AppError> {
    state.storage.list_workspaces()
}

#[tauri::command]
pub fn set_workspace_pinned(
    state: State<'_, AppState>,
    workspace_id: String,
    pinned: bool,
) -> Result<WorkspaceRecord, AppError> {
    state.storage.set_workspace_pinned(&workspace_id, pinned)
}

#[tauri::command]
pub fn remove_recent_workspace(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<(), AppError> {
    state.storage.remove_workspace(&workspace_id)
}

#[tauri::command]
pub fn load_workspace_session(
    state: State<'_, AppState>,
    canonical_path: String,
) -> Result<Option<WorkspaceSessionState>, AppError> {
    state.storage.load_workspace_session(&canonical_path)
}

#[tauri::command]
pub fn save_open_tabs(
    state: State<'_, AppState>,
    workspace_id: String,
    tabs: Vec<PersistedTab>,
) -> Result<(), AppError> {
    state.storage.save_open_tabs(&workspace_id, &tabs)
}

#[tauri::command]
pub fn save_dirty_buffer(
    state: State<'_, AppState>,
    workspace_id: String,
    relative_path: String,
    content: String,
    base_modified_ms: Option<u64>,
) -> Result<(), AppError> {
    state
        .storage
        .upsert_dirty_buffer(&workspace_id, &relative_path, &content, base_modified_ms)
}

#[tauri::command]
pub fn clear_dirty_buffer(
    state: State<'_, AppState>,
    workspace_id: String,
    relative_path: String,
) -> Result<(), AppError> {
    state
        .storage
        .delete_dirty_buffer(&workspace_id, &relative_path)
}

#[tauri::command]
pub fn get_app_settings(state: State<'_, AppState>) -> Result<AppSettings, AppError> {
    state.storage.get_settings()
}

#[tauri::command]
pub fn update_app_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
    state.storage.update_settings(&settings)
}

#[tauri::command]
pub fn search_workspace(
    state: State<'_, AppState>,
    query: String,
    case_sensitive: bool,
    max_results: Option<usize>,
) -> Result<SearchResponse, AppError> {
    let root = state.workspace.current_root()?;
    search::search_workspace(&root, &query, case_sensitive, max_results.unwrap_or(150))
}

#[tauri::command]
pub fn git_status(state: State<'_, AppState>) -> Result<GitStatusSummary, AppError> {
    let root = state.workspace.current_root()?;
    git::git_status(&root)
}

#[tauri::command]
pub fn git_branches(state: State<'_, AppState>) -> Result<Vec<GitBranchInfo>, AppError> {
    let root = state.workspace.current_root()?;
    git::git_branches(&root)
}

#[tauri::command]
pub fn git_file_diff(
    state: State<'_, AppState>,
    relative_path: String,
    staged: bool,
) -> Result<GitFileDiff, AppError> {
    let root = state.workspace.current_root()?;
    git::git_file_diff(&root, &relative_path, staged)
}

#[tauri::command]
pub fn git_worktrees(state: State<'_, AppState>) -> Result<Vec<GitWorktreeInfo>, AppError> {
    let root = state.workspace.current_root()?;
    git::git_worktrees(&root)
}

#[tauri::command]
pub fn git_worktree_create(
    state: State<'_, AppState>,
    branch_name: String,
    create_branch: bool,
    base_ref: Option<String>,
) -> Result<GitWorktreeInfo, AppError> {
    let root = state.workspace.current_root()?;
    git::git_worktree_create(&root, &branch_name, create_branch, base_ref.as_deref())
}

#[tauri::command]
pub fn git_worktree_remove(
    state: State<'_, AppState>,
    worktree_path: String,
) -> Result<(), AppError> {
    let root = state.workspace.current_root()?;
    git::git_worktree_remove(&root, &worktree_path)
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
