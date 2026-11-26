pub mod agents;
pub mod commands;
pub mod error;
pub mod github;
pub mod handoff;
pub mod ssh;
pub mod terminal;
pub mod workspace;

use std::sync::Arc;

use tauri::{Manager, RunEvent};

use crate::commands::AppState;
use crate::terminal::PtyManager;
use crate::workspace::WorkspaceService;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let pty = Arc::new(PtyManager::new());
    let state = AppState {
        workspace: WorkspaceService::new(),
        pty: Arc::clone(&pty),
    };

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            commands::open_workspace,
            commands::get_workspace,
            commands::list_directory,
            commands::read_file,
            commands::write_file,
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
            let app_state = app_handle.state::<AppState>();
            app_state.pty.shutdown_all();
        }
    });
}
