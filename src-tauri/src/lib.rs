pub mod agents;
pub mod commands;
pub mod context;
pub mod error;
pub mod extensions;
pub mod git;
pub mod github;
pub mod handoff;
pub mod platform;
pub mod remote;
pub mod runtime;
pub mod specs;
pub mod ssh;
pub mod storage;
pub mod terminal;
pub mod workspace;

#[cfg(test)]
mod sc_hardening_tests;

use std::sync::Arc;

use tauri::{Manager, RunEvent};

use crate::agents::manager::AgentManager;
use crate::commands::AppState;
use crate::github::GitHubRequestTracker;
use crate::runtime::lsp::LspManager;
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
            let known_hosts_path = app_data_dir.join("known_hosts");
            let storage = Arc::new(
                StorageService::open_path(&db_path)
                    .map_err(|err| std::io::Error::other(err.to_string()))?,
            );

            let pty = Arc::new(PtyManager::new());
            let github_tracker = Arc::new(GitHubRequestTracker::new());
            let initial_settings = storage.get_settings().unwrap_or_default();
            let agents = Arc::new(AgentManager::with_workflow_config(
                initial_settings.agent_workflow,
            ));
            let lsp = Arc::new(LspManager::new());
            let state = AppState {
                workspace: WorkspaceService::new(),
                watcher: WorkspaceWatcher::new(),
                storage,
                known_hosts_path,
                pty,
                github_tracker,
                agents,
                lsp,
                enabled_extensions: std::sync::Mutex::new(Vec::new()),
            };

            app.manage(state);

            // SC-07: opt-in context index in its own `context.db`.
            let progress_handle = app.handle().clone();
            let context = crate::context::ContextService::open(
                &app_data_dir.join("context.db"),
                Arc::new(move |p| {
                    use tauri::Emitter;
                    let _ = progress_handle.emit(commands::context::CONTEXT_PROGRESS_EVENT, p);
                }),
            );
            if let Ok(groups) = app.state::<AppState>().storage.list_workspace_groups() {
                let valid = groups
                    .iter()
                    .flat_map(|g| {
                        g.repos
                            .iter()
                            .map(|r| (g.id.clone(), r.workspace_id.clone()))
                    })
                    .collect();
                let _ = context.prune(&valid);
            }
            app.manage(context);

            // ADR 0004: loopback server for a paired phone, if left enabled.
            app.manage(crate::remote::RemoteControlService::new());
            commands::remote::start_if_enabled(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::open_workspace,
            commands::get_workspace,
            commands::list_directory,
            commands::read_file,
            commands::read_media_file,
            commands::open_html_in_browser,
            commands::agent_read_file,
            commands::agent_read_media_file,
            commands::agent_git_status,
            commands::agent_git_file_diff,
            commands::agent_open_html_in_browser,
            commands::write_file,
            commands::create_directory,
            commands::delete_entry,
            commands::list_recent_workspaces,
            commands::set_workspace_pinned,
            commands::remove_recent_workspace,
            commands::workspace_group_list,
            commands::workspace_group_create,
            commands::workspace_group_rename,
            commands::workspace_group_delete,
            commands::workspace_group_add_repo,
            commands::workspace_group_remove_repo,
            commands::workspace_group_activate,
            commands::workspace_group_update_repo,
            commands::workspace_group_dependency_order,
            commands::workspace_scope_resolve,
            commands::task_list,
            commands::task_get,
            commands::task_create,
            commands::task_update,
            commands::task_transition,
            commands::task_set_dependencies,
            commands::task_archive,
            commands::task_run_start,
            commands::task_run_finish,
            commands::workspace_export,
            commands::workspace_import_preview,
            commands::workspace_import_apply,
            commands::workspace_template_save,
            commands::workspace_template_list,
            commands::workspace_template_delete,
            commands::workspace_template_instantiate,
            commands::workspace_orchestration_create,
            commands::workspace_orchestration_list,
            commands::workspace_orchestration_update_repo,
            commands::workspace_orchestration_release_layer,
            commands::workspace_orchestration_delete,
            commands::workspace_orchestration_retry_repo,
            commands::task_repo_set_scope,
            commands::workspace_release_create,
            commands::workspace_release_list,
            commands::workspace_release_run_step,
            commands::workspace_release_update_step,
            commands::workspace_release_delete,
            commands::repo_list_directory,
            commands::repo_search,
            commands::repo_git_status,
            commands::repo_github_slug,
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
            commands::repo_worktrees,
            commands::repo_worktree_remove,
            commands::list_server_profiles,
            commands::upsert_server_profile,
            commands::delete_server_profile,
            commands::ssh_probe_host_key,
            commands::ssh_trust_host_key,
            commands::ssh_forget_host_key,
            commands::ssh_collect_metrics,
            commands::ssh_get_health_history,
            commands::sftp_list_dir,
            commands::sftp_mkdir,
            commands::sftp_rename,
            commands::sftp_download_to_workspace,
            commands::sftp_upload_from_workspace,
            commands::pty_spawn,
            commands::pty_spawn_ssh,
            commands::pty_spawn_provider,
            commands::pty_write,
            commands::pty_resize,
            commands::pty_interrupt,
            commands::pty_close,
            commands::detect_external_editors,
            commands::open_in_external_editor,
            commands::github_auth_status,
            commands::github_detect_workspace_repo,
            commands::github_get_repo_binding,
            commands::github_set_repo_binding,
            commands::github_clear_repo_binding,
            commands::github_get_repo,
            commands::github_list_pulls,
            commands::github_list_pull_files,
            commands::open_github_url,
            commands::open_external_url,
            commands::git_worktree_for_pull,
            commands::github_list_workflow_runs,
            commands::github_list_run_jobs,
            commands::github_get_job_logs,
            commands::github_cancel_request,
            commands::agent_list_providers,
            commands::agent_get_provider_key_status,
            commands::agent_set_provider_api_key,
            commands::agent_delete_provider_api_key,
            commands::agent_get_ollama_config,
            commands::agent_set_ollama_endpoint,
            commands::agent_list_profiles,
            commands::agent_create_profile,
            commands::agent_delete_profile,
            commands::agent_start_acp_session,
            commands::agent_session_environment,
            commands::agent_send_prompt,
            commands::agent_cancel_prompt,
            commands::agent_respond_permission,
            commands::agent_set_remote_shared,
            commands::agent_set_approval_mode,
            commands::agent_get_session,
            commands::agent_close_session,
            commands::agent_continue_on_profile,
            commands::agent_reveal_session_folder,
            commands::agent_set_model,
            commands::agent_save_conversation,
            commands::agent_list_conversations,
            commands::agent_delete_conversation,
            commands::agent_resume_conversation,
            commands::github_list_workflows,
            commands::github_list_environments,
            commands::github_list_deployments,
            commands::github_dispatch_workflow,
            commands::github_rerun_workflow,
            commands::github_cancel_workflow_run,
            commands::github_analyze_workflows,
            commands::project_config_load,
            commands::project_config_export,
            commands::cicd_list_deployment_history,
            commands::cicd_record_rollback,
            commands::infra_get_snapshot,
            commands::infra_get_logs,
            commands::infra_execute_action,
            commands::infra_list_audit_logs,
            commands::agent_sanitize_attachment,
            commands::agent_build_diagnostic_prompt,
            commands::agent_extract_proposed_fixes,
            commands::agent_build_review,
            commands::agent_review_diffstat,
            commands::agent_review_tree_id,
            commands::agent_parse_review,
            commands::agent_review_commit,
            commands::agent_review_publish,
            commands::task_links_for_pulls,
            commands::task_links_list,
            commands::task_link_record_ci,
            commands::runtime_get_budget_snapshot,
            commands::runtime_list_lsp_servers,
            commands::runtime_validate_preview_url,
            commands::remote_check_reconnect_conflict,
            commands::lsp_start_server,
            commands::lsp_stop_server,
            commands::lsp_notify_document,
            commands::lsp_get_diagnostics,
            commands::lsp_request_completions,
            commands::lsp_request_hover,
            commands::lsp_list_active,
            commands::extensions_list,
            // ADR 0004 remote session control
            commands::remote::remote_get_status,
            commands::remote::remote_set_enabled,
            commands::remote::remote_update_settings,
            commands::remote::remote_start_pairing,
            commands::remote::remote_cancel_pairing,
            commands::remote::remote_revoke_device,
            commands::remote::remote_set_device_scope,
            commands::remote::remote_detect_tailscale,
            commands::extensions_set_enabled,
            // SC-07 context index
            commands::context::context_index_status,
            commands::context::context_index_enable,
            commands::context::context_index_start,
            commands::context::context_index_cancel,
            commands::context::context_index_clear,
            commands::context::context_search,
            // SC-03 review persistence
            commands::review_run_save,
            commands::review_run_list,
            commands::review_run_delete,
            commands::specs::spec_list,
            commands::specs::spec_create,
            commands::specs::spec_get,
            commands::specs::spec_save_file,
            commands::specs::spec_transition,
            commands::specs::spec_archive,
            commands::specs::spec_restore,
            commands::specs::spec_set_clarification,
            commands::specs::spec_export,
            commands::specs::task_set_spec,
            commands::specs::task_set_requirements,
            commands::specs::speckit_discover,
            commands::specs::speckit_import_preview,
            commands::specs::speckit_import,
            commands::specs::speckit_action_preview,
            commands::specs::speckit_action_run,
            commands::specs::speckit_action_cancel,
            commands::specs::spec_approve,
            commands::specs::plan_approve,
            commands::specs::plan_get,
            commands::specs::approval_list,
            commands::specs::task_set_workflow_mode,
            commands::specs::task_link_plan,
            commands::specs::task_gates,
            commands::specs::task_stages,
            commands::specs::task_for_session,
            commands::specs::validation_commands,
            commands::specs::validation_run,
            commands::specs::validation_cancel,
            commands::specs::traceability_get,
            commands::specs::drift_get,
            commands::specs::evidence_add_manual,
            commands::specs::evidence_link,
            commands::specs::evidence_waive,
            commands::review_finding_set_status,
            commands::review_approval_record,
            commands::review_import_legacy,
            // SC-08: retrieval and packages.
            commands::context::context_retrieve,
            commands::context::context_package_preview,
            commands::context::context_package_render,
            commands::context::context_package_list,
            commands::context::task_context_build,
            commands::context::context_memory_list,
            commands::context::context_memory_create,
            commands::context::context_memory_approve,
            commands::context::context_memory_reject,
            commands::context::context_memory_edit,
            commands::context::context_memory_supersede,
            commands::context::context_memory_delete,
            commands::context::context_memory_delete_all,
            commands::context::context_memory_export,
            commands::context::context_snapshot_create,
            commands::context::context_snapshot_restore,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(move |app_handle, event| {
        if matches!(event, RunEvent::Exit) {
            if let Some(app_state) = app_handle.try_state::<AppState>() {
                app_state.watcher.stop();
                app_state.pty.shutdown_all();
                app_state.github_tracker.cancel_all();
                app_state.agents.shutdown_all();
                app_state.lsp.shutdown_all();
            }
            if let Some(remote) = app_handle.try_state::<crate::remote::RemoteControlService>() {
                remote.stop();
            }
            if let Some(context) = app_handle.try_state::<crate::context::ContextService>() {
                context.shutdown();
            }
        }
    });
}
