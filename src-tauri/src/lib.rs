pub mod agents;
pub mod commands;
pub mod error;
pub mod git;
pub mod github;
pub mod handoff;
pub mod ssh;
pub mod storage;
pub mod terminal;
pub mod workspace;

use std::sync::Arc;

use tauri::{Manager, RunEvent};

use crate::commands::AppState;
use crate::storage::StorageService;
use crate::terminal::PtyManager;
use crate::workspace::watcher::WorkspaceWatcher;
use crate::workspace::WorkspaceService;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let app_data_dir = app.path().app_data_dir()?;
            let db_path = app_data_dir.join("nostd.db");
            let storage = StorageService::open_path(&db_path)
                .map_err(|err| std::io::Error::other(err.to_string()))?;

            let pty = Arc::new(PtyManager::new());
            let state = AppState {
                workspace: WorkspaceService::new(),
                watcher: WorkspaceWatcher::new(),
                storage,
                pty,
            };

            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_workspace,
            commands::get_workspace,
            commands::list_directory,
            commands::read_file,
            commands::write_file,
            commands::list_recent_workspaces,
            commands::set_workspace_pinned,
            commands::remove_recent_workspace,
            commands::load_workspace_session,
            commands::save_open_tabs,
            commands::save_dirty_buffer,
            commands::clear_dirty_buffer,
            commands::get_app_settings,
            commands::update_app_settings,
            commands::search_workspace,
            commands::git_status,
            commands::git_branches,
            commands::git_file_diff,
            commands::git_worktrees,
            commands::git_worktree_create,
            commands::git_worktree_remove,
            commands::pty_spawn,
            commands::pty_write,
            commands::pty_resize,
            commands::pty_interrupt,
            commands::pty_close,
            commands::detect_external_editors,
            commands::open_in_external_editor,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(move |app_handle, event| {
        if matches!(event, RunEvent::Exit) {
            if let Some(app_state) = app_handle.try_state::<AppState>() {
                app_state.watcher.stop();
                app_state.pty.shutdown_all();
            }
        }
    });
}
