pub mod context;
pub mod remote;
pub mod specs;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::agents::diagnostics::{
    build_diagnostic_prompt, parse_proposed_fixes, sanitize_diagnostic_attachment,
    DiagnosticAttachment, ProposedFixPlan,
};
use crate::agents::http_provider::{get_ollama_config_status, OllamaConfigStatus};
use crate::agents::manager::{
    AgentManager, AgentPromptResult, AgentSessionDetail, AgentSessionSummary, RestoreSpec,
};
use crate::agents::prompt_input::PromptAttachment;
use crate::agents::protocol::{AgentEvent, ApprovalMode, PermissionDecision, Provider};
use crate::agents::providers::{
    list_provider_descriptors, resolve_provider_binary, ProviderDescriptor,
};
use crate::agents::redaction::{redact_json_strings, redact_secrets};
use crate::agents::review::{
    build_review_request_with, merged_excludes, parse_review_report_with, ManifestEntry,
    ReviewReport, ReviewRequest, ReviewRequestInput, SpecReviewContext, SpecReviewItem,
};
use crate::agents::secrets::{
    delete_provider_api_key, list_provider_key_statuses, save_ollama_endpoint,
    set_provider_api_key, ProviderKeyStatus,
};
use crate::error::AppError;
use crate::extensions::{discover_extensions, ExtensionRecord};
use crate::git::{
    self, GitBranchInfo, GitFileDiff, GitHubRepoSlug, GitStatusSummary, GitWorktreeInfo,
};
use crate::github::{
    GhCliReadOnlyTransport, GitHubApiResult, GitHubAuthStatus, GitHubClient, GitHubDeployment,
    GitHubEnvironment, GitHubJobLogs, GitHubPullFile, GitHubPullRequest, GitHubRepoSummary,
    GitHubRequestTracker, GitHubWorkflowDef, GitHubWorkflowJob, GitHubWorkflowRun,
    DEFAULT_MAX_JOB_LOG_BYTES,
};
use crate::handoff::{self, ExternalEditorId, ExternalEditorInfo};
use crate::runtime::lsp::{
    discover_lsp_servers, validate_local_preview_url, LspDiagnostic, LspManager, LspServerStatus,
    LspSessionInfo,
};
use crate::runtime::{collect_runtime_budget, RuntimeBudgetSnapshot};
use crate::ssh::client::{collect_remote_metrics, run_ssh_command, ssh_target_from_profile};
use crate::ssh::infra::{
    build_guarded_infra_command, build_readonly_logs_command, parse_infra_snapshot,
    InfraActionOutcome, InfraActionRequest, InfraSnapshot, INFRA_READONLY_SNAPSHOT_CMD,
};
use crate::ssh::known_hosts::{
    forget_host_key, probe_host_key, trust_host_key, HostVerificationResult,
};
use crate::ssh::metrics::LinuxMetricsSnapshot;
use crate::ssh::remote_edit::{check_remote_reconnect_conflict, RemoteReconnectCheck};
use crate::ssh::sftp::{self, SftpEntry, SftpTransferResult};
use crate::storage::{
    AgentConversationInput, AgentConversationSummary, AppSettings, DeploymentActionInput,
    DeploymentRecord, InfraAuditInput, InfraAuditRecord, Orchestration, OrchestrationRepoStatus,
    PersistedTab, ReleasePlan, ReleaseStepInput, ReleaseStepStatus, RepositoryBinding,
    ServerProfile, ServerProfileInput, StorageService, StructureEntry, TaskCreateInput, TaskDetail,
    TaskPage, TaskRunFinishInput, TaskRunStartInput, TaskState, WorkspaceGroup,
    WorkspaceGroupRepoUpdate, WorkspaceRecord, WorkspaceSessionState, WorkspaceTemplate,
};
use crate::storage::{
    ApprovalClaim, ApprovalDecision, FindingStatus, LegacyImportCounts, ReviewApprovalRow,
    ReviewFindingRow, ReviewRunRecord, ReviewTaskLink, TaskFingerprint,
};
use crate::terminal::PtyManager;
use crate::workspace::dependency_graph::DependencyOrder;
use crate::workspace::scope;
use crate::workspace::search::{self, SearchResponse};
use crate::workspace::watcher::WorkspaceWatcher;
use crate::workspace::{
    path_to_slash, DirEntry, FileContent, SaveResult, WorkspaceInfo, WorkspaceService,
};

pub struct AppState {
    pub workspace: WorkspaceService,
    pub watcher: WorkspaceWatcher,
    pub storage: Arc<StorageService>,
    pub known_hosts_path: PathBuf,
    pub pty: Arc<PtyManager>,
    pub github_tracker: Arc<GitHubRequestTracker>,
    pub agents: Arc<AgentManager>,
    pub lsp: Arc<LspManager>,
    pub enabled_extensions: Mutex<Vec<String>>,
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
    state.watcher.watch(root.clone(), move |payload| {
        let _ = app_fs.emit("workspace:fs-changed", payload);
    })?;

    // Best effort, off the UI path: remove agent worktrees left by earlier
    // sessions when they are clean, unused and already merged.
    let active = state.agents.active_workdirs();
    std::thread::spawn(move || {
        let _ = git::prune_merged_agent_worktrees(&root, &active);
    });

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

/// Image or PDF bytes (base64) for the editor's media viewer.
#[tauri::command]
pub fn read_media_file(
    state: State<'_, AppState>,
    relative_path: String,
) -> Result<crate::workspace::MediaFile, AppError> {
    state.workspace.read_media_file(&relative_path)
}

/// Opens a workspace `.html`/`.htm` file in the default browser.
#[tauri::command]
pub fn open_html_in_browser(
    state: State<'_, AppState>,
    relative_path: String,
) -> Result<(), AppError> {
    let path = state.workspace.resolve_html_file(&relative_path)?;
    let path = path
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Path is not valid UTF-8".into()))?;
    crate::platform::open_url_in_browser(path)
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
pub fn create_directory(
    state: State<'_, AppState>,
    relative_path: String,
) -> Result<String, AppError> {
    state.workspace.create_directory(&relative_path)
}

#[tauri::command]
pub fn delete_entry(state: State<'_, AppState>, relative_path: String) -> Result<(), AppError> {
    state.workspace.delete_entry(&relative_path)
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
pub fn workspace_group_list(state: State<'_, AppState>) -> Result<Vec<WorkspaceGroup>, AppError> {
    state.storage.list_workspace_groups()
}

#[tauri::command]
pub fn workspace_group_create(
    state: State<'_, AppState>,
    name: String,
) -> Result<WorkspaceGroup, AppError> {
    state.storage.create_workspace_group(&name)
}

#[tauri::command]
pub fn workspace_group_rename(
    state: State<'_, AppState>,
    group_id: String,
    name: String,
) -> Result<WorkspaceGroup, AppError> {
    state.storage.rename_workspace_group(&group_id, &name)
}

#[tauri::command]
pub fn workspace_group_delete(
    state: State<'_, AppState>,
    context: State<'_, crate::context::ContextService>,
    group_id: String,
) -> Result<(), AppError> {
    state.storage.delete_workspace_group(&group_id)?;
    // Its context index rows go too (SC-07), off the UI thread.
    context::cleanup_in_background(&context, group_id, None);
    Ok(())
}

/// Registers a local folder as a repository of the workspace. The path is
/// canonicalized and must be an existing directory.
#[tauri::command]
pub fn workspace_group_add_repo(
    state: State<'_, AppState>,
    group_id: String,
    path: String,
) -> Result<WorkspaceGroup, AppError> {
    let canonical = std::fs::canonicalize(PathBuf::from(&path))
        .map_err(|_| AppError::InvalidPath(format!("{path} does not exist")))?;
    if !canonical.is_dir() {
        return Err(AppError::InvalidPath(format!("{path} is not a folder")));
    }
    let canonical_str = canonical
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Path is not valid UTF-8".into()))?;
    let name = canonical
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(canonical_str);
    state
        .storage
        .add_repo_to_workspace_group(&group_id, canonical_str, name)
}

#[tauri::command]
pub fn workspace_group_remove_repo(
    state: State<'_, AppState>,
    context: State<'_, crate::context::ContextService>,
    group_id: String,
    workspace_id: String,
) -> Result<WorkspaceGroup, AppError> {
    let group = state
        .storage
        .remove_repo_from_workspace_group(&group_id, &workspace_id)?;
    // Its context index rows go too (SC-07), off the UI thread.
    context::cleanup_in_background(&context, group_id, Some(workspace_id));
    Ok(group)
}

/// Sets a repository's role, default branch and `dependsOn` (repositories of
/// the same workspace). Cycles and self-dependencies are rejected.
#[tauri::command]
pub fn workspace_group_update_repo(
    state: State<'_, AppState>,
    group_id: String,
    workspace_id: String,
    update: WorkspaceGroupRepoUpdate,
) -> Result<WorkspaceGroup, AppError> {
    state
        .storage
        .update_workspace_group_repo(&group_id, &workspace_id, &update)
}

/// Dependencies-first order and parallel layers of a workspace's repositories.
#[tauri::command]
pub fn workspace_group_dependency_order(
    state: State<'_, AppState>,
    group_id: String,
) -> Result<DependencyOrder, AppError> {
    state.storage.workspace_group_dependency_order(&group_id)
}

/// Result of writing `.nostd/workspace.json`.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceExportResult {
    pub path: String,
    pub repositories: usize,
}

/// What an import would create, shown to the user before anything is written.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceImportPreview {
    pub name: String,
    pub base_path: String,
    pub orchestration: crate::workspace::portable::PortableOrchestration,
    pub repositories: Vec<crate::workspace::portable::ResolvedRepo>,
}

/// A folder the user located for one repository of a template.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateLocation {
    pub id: String,
    pub path: String,
}

fn canonical_dir(path: &str) -> Result<PathBuf, AppError> {
    let canonical = std::fs::canonicalize(PathBuf::from(path))
        .map_err(|_| AppError::InvalidPath(format!("{path} does not exist")))?;
    if !canonical.is_dir() {
        return Err(AppError::InvalidPath(format!("{path} is not a folder")));
    }
    Ok(canonical)
}

fn path_str(p: &std::path::Path) -> Result<String, AppError> {
    p.to_str()
        .map(String::from)
        .ok_or_else(|| AppError::InvalidPath("Path is not valid UTF-8".into()))
}

/// Writes `<parent_dir>/.nostd/workspace.json` for a workspace. Paths are
/// relative to `parent_dir`; repositories outside it are refused by name.
#[tauri::command]
pub fn workspace_export(
    state: State<'_, AppState>,
    group_id: String,
    parent_dir: String,
) -> Result<WorkspaceExportResult, AppError> {
    let parent = canonical_dir(&parent_dir)?;
    let group = state.storage.get_workspace_group(&group_id)?;
    let file = crate::workspace::portable::build_workspace_file(&group, &parent)?;
    let written = crate::workspace::portable::write_workspace_file(&parent, &file)?;
    Ok(WorkspaceExportResult {
        path: path_str(&written)?,
        repositories: file.repositories.len(),
    })
}

/// Parses a workspace file and resolves each repository folder, writing nothing.
#[tauri::command]
pub fn workspace_import_preview(file_path: String) -> Result<WorkspaceImportPreview, AppError> {
    let (file, base) = crate::workspace::portable::read_workspace_file(&file_path)?;
    let repositories = crate::workspace::portable::resolve_repos(&file, &base)?;
    Ok(WorkspaceImportPreview {
        name: file.name,
        base_path: path_str(&base)?,
        orchestration: file.orchestration,
        repositories,
    })
}

/// Creates the workspace after the user confirmed the preview. The file is
/// read and resolved again here; paths from the caller are never trusted.
/// Missing folders are skipped together with dependencies on them.
#[tauri::command]
pub fn workspace_import_apply(
    state: State<'_, AppState>,
    file_path: String,
    name: Option<String>,
) -> Result<WorkspaceGroup, AppError> {
    let (file, base) = crate::workspace::portable::read_workspace_file(&file_path)?;
    let resolved = crate::workspace::portable::resolve_repos(&file, &base)?;
    let entries: Vec<StructureEntry> = resolved
        .into_iter()
        .map(|r| StructureEntry {
            key: r.id,
            name: r.name,
            canonical_path: r.resolved_path,
            role: r.role,
            default_branch: r.default_branch,
            depends_on: r.depends_on,
        })
        .collect();
    let name = name.filter(|n| !n.trim().is_empty()).unwrap_or(file.name);
    state
        .storage
        .create_workspace_from_structure(&name, &entries)
}

/// Saves a workspace's structure (no paths) as a local template.
#[tauri::command]
pub fn workspace_template_save(
    state: State<'_, AppState>,
    group_id: String,
    name: String,
) -> Result<WorkspaceTemplate, AppError> {
    let group = state.storage.get_workspace_group(&group_id)?;
    let repos = crate::workspace::portable::build_template_repos(&group)?;
    state.storage.save_workspace_template(&name, &repos)
}

#[tauri::command]
pub fn workspace_template_list(
    state: State<'_, AppState>,
) -> Result<Vec<WorkspaceTemplate>, AppError> {
    state.storage.list_workspace_templates()
}

#[tauri::command]
pub fn workspace_template_delete(
    state: State<'_, AppState>,
    template_id: String,
) -> Result<(), AppError> {
    state.storage.delete_workspace_template(&template_id)
}

/// Creates a workspace from a template with the folders the user located.
/// Each folder is canonicalized and must be a directory; unlocated
/// repositories are skipped.
#[tauri::command]
pub fn workspace_template_instantiate(
    state: State<'_, AppState>,
    template_id: String,
    name: String,
    locations: Vec<TemplateLocation>,
) -> Result<WorkspaceGroup, AppError> {
    let template = state.storage.get_workspace_template(&template_id)?;
    let mut entries = Vec::new();
    for r in template.repositories {
        let canonical_path = match locations.iter().find(|l| l.id == r.id) {
            Some(l) => Some(path_str(&canonical_dir(&l.path)?)?),
            None => None,
        };
        entries.push(StructureEntry {
            key: r.id,
            name: r.name,
            canonical_path,
            role: r.role,
            default_branch: r.default_branch,
            depends_on: r.depends_on,
        });
    }
    state
        .storage
        .create_workspace_from_structure(&name, &entries)
}

/// Records a cross-repository task (W8): one entry per selected repository of
/// the workspace, layered in dependency order. The task text is redacted.
/// With `task_id` (SC-12) it runs that SC-02 task: its gates (SC-06) must be
/// met before the first layer is released, and each repository session
/// records a task run.
#[tauri::command]
pub async fn workspace_orchestration_create(
    app: AppHandle,
    group_id: String,
    task: String,
    provider: Provider,
    profile_id: Option<String>,
    repo_ids: Vec<String>,
    task_id: Option<String>,
) -> Result<Orchestration, AppError> {
    on_blocking_thread(app, move |state| {
        if let Some(tid) = task_id.as_deref() {
            let t = state.storage.get_task(&group_id, tid)?;
            crate::specs::workflow::require_gates(&state.storage, &t)?;
        }
        state.storage.create_orchestration_for(
            &group_id,
            &task,
            provider,
            profile_id.as_deref(),
            &repo_ids,
            task_id.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub fn workspace_orchestration_list(
    state: State<'_, AppState>,
    group_id: String,
) -> Result<Vec<Orchestration>, AppError> {
    state.storage.list_orchestrations(&group_id)
}

#[tauri::command]
pub async fn workspace_orchestration_update_repo(
    app: AppHandle,
    orchestration_id: String,
    repo_id: String,
    status: OrchestrationRepoStatus,
    session_id: Option<String>,
) -> Result<Orchestration, AppError> {
    on_blocking_thread(app, move |state| {
        let o = state.storage.get_orchestration(&orchestration_id)?;
        let synced = crate::workspace::task_orchestration::sync_orchestration_run(
            &state.storage,
            &o,
            &repo_id,
            status,
            session_id.as_deref(),
            &|input| start_task_run_checked(state, input, false),
        );
        // The W8 status is always recorded; a task-run sync failure (gates,
        // scope) is reported next to it for the caller to act on.
        let mut out = state.storage.update_orchestration_repo(
            &orchestration_id,
            &repo_id,
            status,
            session_id.as_deref(),
        )?;
        out.sync_error = synced.err().map(|e| e.to_string());
        Ok(out)
    })
    .await
}

/// "Continue anyway": lets `layer` start before earlier layers finished.
/// Task-linked orchestrations re-check the task's gates first (SC-12).
#[tauri::command]
pub async fn workspace_orchestration_release_layer(
    app: AppHandle,
    orchestration_id: String,
    layer: u32,
) -> Result<Orchestration, AppError> {
    on_blocking_thread(app, move |state| {
        let o = state.storage.get_orchestration(&orchestration_id)?;
        crate::workspace::task_orchestration::require_orchestration_gates(&state.storage, &o)?;
        state
            .storage
            .release_orchestration_layer(&orchestration_id, layer)
    })
    .await
}

/// Retry: a failed repository goes back to pending; the next scheduling pass
/// starts a new session (and, for a task, a new task run) there (SC-12).
#[tauri::command]
pub fn workspace_orchestration_retry_repo(
    state: State<'_, AppState>,
    orchestration_id: String,
    repo_id: String,
) -> Result<Orchestration, AppError> {
    let o = state.storage.get_orchestration(&orchestration_id)?;
    if let Some(tid) = o.task_id.as_deref() {
        let t = state.storage.get_task(&o.group_id, tid)?;
        if t.repos
            .iter()
            .any(|r| r.repo_id == repo_id && r.out_of_scope_reason.is_some())
        {
            return Err(AppError::InvalidInput(
                "The repository was marked out of scope for this task".into(),
            ));
        }
    }
    state
        .storage
        .retry_orchestration_repo(&orchestration_id, &repo_id)
}

#[tauri::command]
pub fn workspace_orchestration_delete(
    state: State<'_, AppState>,
    orchestration_id: String,
) -> Result<(), AppError> {
    state.storage.delete_orchestration(&orchestration_id)
}

/// Marks the workspace as current and, optionally, which repository is active.
/// Never stops agents, terminals or dev servers.
#[tauri::command]
pub fn workspace_group_activate(
    state: State<'_, AppState>,
    group_id: String,
    workspace_id: Option<String>,
) -> Result<WorkspaceGroup, AppError> {
    state
        .storage
        .activate_workspace_group(&group_id, workspace_id.as_deref())
}

/// Root of a repository registered in a workspace, re-canonicalized so a
/// folder that moved or became a symlink since it was added is refused.
fn grouped_repo_root(state: &AppState, workspace_id: &str) -> Result<PathBuf, AppError> {
    let stored = state
        .storage
        .grouped_repo_path(workspace_id)?
        .ok_or_else(|| AppError::NotFound(format!("Repository {workspace_id}")))?;
    scope::verify_registered_root(&stored)
}

/// Read-only preview of a repository scope (SC-01): every repository must be
/// a member of the given workspace and still at its registered location.
#[tauri::command]
pub fn workspace_scope_resolve(
    state: State<'_, AppState>,
    scope: scope::RepoScope,
) -> Result<scope::ResolvedScopeDto, AppError> {
    let resolved = scope::resolve_scope(&state.storage, &scope)?;
    Ok(scope::ResolvedScopeDto::from(&resolved))
}

// Task commands (SC-02) and repository scope.
//
// Only the commands that lead to work inside repository folders re-resolve
// the task's persisted scope through `scope::resolve_scope` (membership of
// the workspace + folder still at its registered location):
// `task_create`, `task_transition` to `running` and `task_run_start`. They run
// on a blocking thread because resolution touches the filesystem (and run
// start reads the base commit with git).
//
// `task_list`, `task_get`, `task_update`, `task_set_dependencies`,
// `task_archive`, `task_run_finish` and other transitions only read or write
// rows in nostd.db and touch no folders, so they check that the workspace
// exists and the task belongs to it (`require_workspace` + workspace-scoped
// queries). A task whose folder moved can therefore still be viewed, edited
// and archived, but not run.

/// Runs `f` against the app state on a blocking thread.
async fn on_blocking_thread<T, F>(app: AppHandle, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>()))
        .await
        .map_err(|e| AppError::StorageError(format!("Task worker failed: {e}")))?
}

/// Checks a workspace id and that the workspace exists (task commands that
/// touch no repository folder).
fn require_workspace(state: &AppState, workspace_id: &str) -> Result<(), AppError> {
    if workspace_id.is_empty() || workspace_id.len() > 128 || workspace_id.contains('\0') {
        return Err(AppError::InvalidInput("Invalid workspace id".into()));
    }
    if !state.storage.workspace_group_exists(workspace_id)? {
        return Err(AppError::NotFound(format!("Workspace {workspace_id}")));
    }
    Ok(())
}

/// Re-resolves a task's persisted scope (SC-01) right before work starts:
/// every repository must still be a member of the workspace and at its
/// registered location.
fn resolve_task_scope(
    state: &AppState,
    task: &TaskDetail,
) -> Result<scope::ResolvedScope, AppError> {
    let s = scope::RepoScope {
        workspace_id: task.summary.workspace_id.clone(),
        repo_ids: task.summary.repo_ids.clone(),
        primary_repo_id: task.summary.primary_repo_id.clone(),
        base_refs: task
            .repos
            .iter()
            .filter_map(|r| r.base_ref.clone().map(|b| (r.repo_id.clone(), b)))
            .collect(),
    };
    scope::resolve_scope(&state.storage, &s)
}

/// Persistent tasks of a workspace (SC-02): summaries only, one page.
#[tauri::command]
pub fn task_list(
    state: State<'_, AppState>,
    workspace_id: String,
    task_state: Option<TaskState>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<TaskPage, AppError> {
    require_workspace(&state, &workspace_id)?;
    state
        .storage
        .list_tasks(&workspace_id, task_state, limit, offset)
}

#[tauri::command]
pub fn task_get(
    state: State<'_, AppState>,
    workspace_id: String,
    task_id: String,
) -> Result<TaskDetail, AppError> {
    require_workspace(&state, &workspace_id)?;
    state.storage.get_task(&workspace_id, &task_id)
}

/// Creates a task in `backlog` for a scope resolved in Rust.
#[tauri::command]
pub async fn task_create(app: AppHandle, input: TaskCreateInput) -> Result<TaskDetail, AppError> {
    on_blocking_thread(app, move |state| {
        let resolved = scope::resolve_scope(&state.storage, &input.scope)?;
        state
            .storage
            .create_task(&resolved, &input.title, &input.description)
    })
    .await
}

#[tauri::command]
pub fn task_update(
    state: State<'_, AppState>,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
    title: Option<String>,
    description: Option<String>,
) -> Result<TaskDetail, AppError> {
    require_workspace(&state, &workspace_id)?;
    state.storage.update_task(
        &workspace_id,
        &task_id,
        expected_revision,
        title.as_deref(),
        description.as_deref(),
    )
}

/// Moves a task along the Rust transition table; moving to `running`
/// re-resolves its repository scope first.
#[tauri::command]
pub async fn task_transition(
    app: AppHandle,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
    to: TaskState,
    reason: Option<String>,
) -> Result<TaskDetail, AppError> {
    on_blocking_thread(app, move |state| {
        require_workspace(state, &workspace_id)?;
        if to == TaskState::Running {
            let task = state.storage.get_task(&workspace_id, &task_id)?;
            resolve_task_scope(state, &task)?;
            crate::specs::workflow::require_gates(&state.storage, &task)?;
        }
        state.storage.transition_task(
            &workspace_id,
            &task_id,
            expected_revision,
            to,
            reason.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub fn task_set_dependencies(
    state: State<'_, AppState>,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
    prerequisite_ids: Vec<String>,
) -> Result<TaskDetail, AppError> {
    require_workspace(&state, &workspace_id)?;
    state.storage.set_task_dependencies(
        &workspace_id,
        &task_id,
        expected_revision,
        &prerequisite_ids,
    )
}

/// Archives a task (moves it to `canceled`; restorable to `backlog`).
#[tauri::command]
pub fn task_archive(
    state: State<'_, AppState>,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
) -> Result<TaskDetail, AppError> {
    require_workspace(&state, &workspace_id)?;
    state
        .storage
        .archive_task(&workspace_id, &task_id, expected_revision)
}

/// Records a run of a task in one of its repositories, optionally linking an
/// agent session. The scope is re-resolved and the base checkpoint is the
/// repository's current HEAD (when it is a Git repository).
#[tauri::command]
pub async fn task_run_start(
    app: AppHandle,
    input: TaskRunStartInput,
) -> Result<TaskDetail, AppError> {
    on_blocking_thread(app, move |state| {
        start_task_run_checked(state, &input, true)
    })
    .await
}

/// [`task_run_start`]'s checks and start (also used by task-linked W8
/// orchestrations, SC-12): scope re-resolved, SC-06 gates read from disk,
/// base checkpoint = the repository's HEAD.
fn start_task_run_checked(
    state: &AppState,
    input: &TaskRunStartInput,
    check_revision: bool,
) -> Result<TaskDetail, AppError> {
    require_workspace(state, &input.workspace_id)?;
    let task = state
        .storage
        .get_task(&input.workspace_id, &input.task_id)?;
    let resolved = resolve_task_scope(state, &task)?;
    // Workflow gates (SC-06), checked against the files on disk. Direct
    // mode has none and reads nothing.
    crate::specs::workflow::require_gates(&state.storage, &task)?;
    let repo = resolved
        .repos
        .iter()
        .find(|r| r.id == input.repo_id)
        .ok_or_else(|| {
            AppError::InvalidInput("The repository is not in the task's scope".into())
        })?;
    let base = crate::git::git_status(&repo.canonical_root)
        .ok()
        .and_then(|s| s.head_sha);
    if check_revision {
        state.storage.start_task_run(input, base.as_deref())
    } else {
        state.storage.start_task_run_latest(input, base.as_deref())
    }
}

/// Marks one of a task's repositories out of scope (with a reason) or back
/// in scope, after a partial failure (SC-12).
#[tauri::command]
pub fn task_repo_set_scope(
    state: State<'_, AppState>,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
    repo_id: String,
    out_of_scope_reason: Option<String>,
) -> Result<TaskDetail, AppError> {
    require_workspace(&state, &workspace_id)?;
    state.storage.set_task_repo_scope(
        &workspace_id,
        &task_id,
        expected_revision,
        &repo_id,
        out_of_scope_reason.as_deref(),
    )
}

#[tauri::command]
pub fn task_run_finish(
    state: State<'_, AppState>,
    input: TaskRunFinishInput,
) -> Result<TaskDetail, AppError> {
    require_workspace(&state, &input.workspace_id)?;
    state.storage.finish_task_run(&input)
}

/// Repository roots an agent may work in: the open folder plus every
/// repository registered in a workspace (W5). Stale entries are skipped.
fn agent_repo_roots(state: &AppState) -> Result<Vec<PathBuf>, AppError> {
    let mut roots = Vec::new();
    if let Ok(root) = state.workspace.current_root() {
        roots.push(root);
    }
    for group in state.storage.list_workspace_groups()? {
        for repo in group.repos {
            if let Ok(root) = grouped_repo_root(state, &repo.workspace_id) {
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
    }
    Ok(roots)
}

/// The repository root that `dir` belongs to: `dir` must be one of the
/// allowed roots or a registered linked worktree of one. Never an arbitrary folder.
fn agent_root_for(roots: &[PathBuf], dir: &std::path::Path) -> Result<Option<PathBuf>, AppError> {
    for root in roots {
        if git::allowed_agent_dir(root, dir)?.is_some() {
            return Ok(Some(root.clone()));
        }
    }
    Ok(None)
}

/// An agent session's working folder, canonicalized: it must be an allowed
/// repository root or a registered linked worktree of one (W5 rules). Roots
/// that aren't Git repositories only match themselves.
fn agent_working_dir(state: &AppState, workdir: &str) -> Result<PathBuf, AppError> {
    agent_working_dir_in(&agent_repo_roots(state)?, workdir)
}

fn agent_working_dir_in(roots: &[PathBuf], workdir: &str) -> Result<PathBuf, AppError> {
    let dir = std::fs::canonicalize(workdir)
        .map_err(|_| AppError::NotFound(format!("Folder {workdir}")))?;
    for root in roots {
        if let Ok(Some(allowed)) = git::allowed_agent_dir(root, &dir) {
            if std::fs::canonicalize(&allowed).ok().as_deref() == Some(dir.as_path()) {
                return Ok(dir);
            }
        }
    }
    Err(AppError::InvalidPath(format!(
        "{workdir} is not an agent working folder of this workspace"
    )))
}

/// Read-only text file from an agent session's folder (repository or its
/// worktree), with the same traversal/symlink/size/binary checks as `read_file`.
#[tauri::command]
pub fn agent_read_file(
    state: State<'_, AppState>,
    workdir: String,
    relative_path: String,
) -> Result<FileContent, AppError> {
    let dir = agent_working_dir(&state, &workdir)?;
    crate::workspace::read_text_file_in(&dir, &relative_path)
}

/// Git status of an agent session's folder (repository or its worktree).
/// Read-only; the folder must pass `agent_working_dir`.
#[tauri::command]
pub fn agent_git_status(
    state: State<'_, AppState>,
    workdir: String,
) -> Result<GitStatusSummary, AppError> {
    let dir = agent_working_dir(&state, &workdir)?;
    git::git_status(&dir)
}

/// Diff of one file in an agent session's folder (see `git_file_diff`).
#[tauri::command]
pub fn agent_git_file_diff(
    state: State<'_, AppState>,
    workdir: String,
    relative_path: String,
    staged: bool,
) -> Result<GitFileDiff, AppError> {
    let dir = agent_working_dir(&state, &workdir)?;
    git::git_file_diff(&dir, &relative_path, staged)
}

/// Image or PDF from an agent session's folder (see `read_media_file`).
#[tauri::command]
pub fn agent_read_media_file(
    state: State<'_, AppState>,
    workdir: String,
    relative_path: String,
) -> Result<crate::workspace::MediaFile, AppError> {
    let dir = agent_working_dir(&state, &workdir)?;
    crate::workspace::read_media_file_in(&dir, &relative_path)
}

/// Opens an `.html`/`.htm` file from an agent session's folder in the browser.
#[tauri::command]
pub fn agent_open_html_in_browser(
    state: State<'_, AppState>,
    workdir: String,
    relative_path: String,
) -> Result<(), AppError> {
    let dir = agent_working_dir(&state, &workdir)?;
    let path = crate::workspace::resolve_html_file_in(&dir, &relative_path)?;
    let path = path
        .to_str()
        .ok_or_else(|| AppError::InvalidPath("Path is not valid UTF-8".into()))?;
    crate::platform::open_url_in_browser(path)
}

/// Read-only listing of any repository in a workspace (multi-root explorer).
#[tauri::command]
pub fn repo_list_directory(
    state: State<'_, AppState>,
    workspace_id: String,
    relative_path: Option<String>,
) -> Result<Vec<DirEntry>, AppError> {
    let root = grouped_repo_root(&state, &workspace_id)?;
    crate::workspace::list_directory_in(&root, relative_path.as_deref())
}

/// Text search in any repository of a workspace.
#[tauri::command]
pub fn repo_search(
    state: State<'_, AppState>,
    workspace_id: String,
    query: String,
    case_sensitive: bool,
    max_results: Option<usize>,
) -> Result<SearchResponse, AppError> {
    let root = grouped_repo_root(&state, &workspace_id)?;
    search::search_workspace(&root, &query, case_sensitive, max_results.unwrap_or(150))
}

/// Git status of any repository of a workspace.
#[tauri::command]
pub fn repo_git_status(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<GitStatusSummary, AppError> {
    let root = grouped_repo_root(&state, &workspace_id)?;
    git::git_status(&root)
}

/// GitHub repository of one workspace repository (W10): where its slug came from.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepoGitHubSlug {
    pub workspace_id: String,
    pub slug: Option<GitHubRepoSlug>,
    /// `"binding"` (saved in Ops for that folder), `"remote"` (parsed from
    /// `origin`) or `None` when the repository has no GitHub remote.
    pub source: Option<String>,
}

/// A saved binding wins over the detected `origin` remote; neither yields `None`.
fn pick_repo_slug(
    binding: Option<RepositoryBinding>,
    detected: Option<GitHubRepoSlug>,
) -> (Option<GitHubRepoSlug>, Option<String>) {
    if let Some(b) = binding {
        return (
            Some(GitHubRepoSlug {
                owner: b.owner,
                repo: b.repo,
            }),
            Some("binding".to_string()),
        );
    }
    match detected {
        Some(slug) => (Some(slug), Some("remote".to_string())),
        None => (None, None),
    }
}

/// Resolves the GitHub `owner/repo` of a registered workspace repository.
/// The root is validated with `grouped_repo_root`; the remote URL itself is
/// never returned (it may embed credentials).
#[tauri::command]
pub async fn repo_github_slug(
    state: State<'_, AppState>,
    workspace_id: String,
) -> Result<RepoGitHubSlug, AppError> {
    let root = grouped_repo_root(&state, &workspace_id)?;
    let binding = state.storage.get_repository_binding(&workspace_id)?;
    let detected = if binding.is_some() {
        None
    } else {
        run_github_blocking(move || git::detect_github_repo_slug(&root)).await?
    };
    let (slug, source) = pick_repo_slug(binding, detected);
    Ok(RepoGitHubSlug {
        workspace_id,
        slug,
        source,
    })
}

/// Resolves a workspace repository's GitHub `owner/repo` (saved binding wins,
/// else `origin`), validating the root first.
async fn resolve_repo_slug(
    state: &AppState,
    workspace_id: &str,
) -> Result<Option<String>, AppError> {
    let root = grouped_repo_root(state, workspace_id)?;
    let binding = state.storage.get_repository_binding(workspace_id)?;
    let detected = if binding.is_some() {
        None
    } else {
        run_github_blocking(move || git::detect_github_repo_slug(&root)).await?
    };
    Ok(pick_repo_slug(binding, detected)
        .0
        .map(|s| format!("{}/{}", s.owner, s.repo)))
}

/// Creates a release plan (W11) for repositories of a workspace, layered in
/// dependency order. Nothing is dispatched here.
#[tauri::command]
pub fn workspace_release_create(
    state: State<'_, AppState>,
    group_id: String,
    name: String,
    steps: Vec<ReleaseStepInput>,
) -> Result<ReleasePlan, AppError> {
    state.storage.create_release_plan(&group_id, &name, &steps)
}

#[tauri::command]
pub fn workspace_release_list(
    state: State<'_, AppState>,
    group_id: String,
) -> Result<Vec<ReleasePlan>, AppError> {
    state.storage.list_release_plans(&group_id)
}

/// Runs one dispatch step after the user confirmed it: the step must be
/// unlocked (earlier layers succeeded or skipped) and pending/failed. The
/// GitHub repository is resolved from the step's registered repository (never
/// taken from the caller) and the existing workflow dispatch is used; the
/// deployment is recorded in the existing audit history.
#[tauri::command]
pub async fn workspace_release_run_step(
    state: State<'_, AppState>,
    plan_id: String,
    repo_id: String,
    confirmed: bool,
    approved_production: bool,
) -> Result<ReleasePlan, AppError> {
    if !confirmed {
        return Err(AppError::InvalidInput(
            "Each release step needs an explicit confirmation".into(),
        ));
    }
    let plan = state.storage.get_release_plan(&plan_id)?;
    let step = plan
        .steps
        .iter()
        .find(|s| s.repo_id == repo_id)
        .cloned()
        .ok_or_else(|| AppError::NotFound(format!("Repository {repo_id} in release plan")))?;
    let group = state.storage.get_workspace_group(&plan.group_id)?;
    if !group.repos.iter().any(|r| r.workspace_id == repo_id) {
        return Err(AppError::InvalidInput(
            "Repository is no longer part of this workspace".into(),
        ));
    }
    let environment = step.environment.clone().unwrap_or_default();
    if environment.eq_ignore_ascii_case("production") && !approved_production {
        return Err(AppError::GitHubError {
            status: Some(403),
            message:
                "Explicit production approval is required before dispatching a production deployment"
                    .into(),
        });
    }
    let slug = resolve_repo_slug(&state, &repo_id)
        .await?
        .ok_or_else(|| AppError::InvalidInput("Repository has no GitHub remote".into()))?;
    let step = state.storage.claim_release_step(&plan_id, &repo_id)?;
    let workflow_id = step.workflow_id.clone().unwrap_or_default();
    let git_ref = step.git_ref.clone().unwrap_or_default();

    let tracker = Arc::clone(&state.github_tracker);
    let (slug_c, wf_c, ref_c) = (slug.clone(), workflow_id.clone(), git_ref.clone());
    let dispatched = run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.dispatch_workflow(&slug_c, &wf_c, &ref_c, None, None)
    })
    .await;
    if let Err(err) = dispatched {
        let msg = err.to_string();
        state.storage.update_release_step(
            &plan_id,
            &repo_id,
            ReleaseStepStatus::Failed,
            None,
            None,
            Some(&msg),
        )?;
        return Err(err);
    }
    // Best-effort audit entry, as the Ops dispatch does.
    let _ = state.storage.record_deployment_action(
        &repo_id,
        &DeploymentActionInput {
            repo_slug: slug,
            environment,
            git_ref,
            workflow_id: Some(workflow_id),
            action: "deploy".into(),
            status: "dispatched".into(),
            approved_by_user: approved_production,
            server_id: None,
            notes: Some(format!("Release plan: {}", plan.name)),
        },
    );
    state.storage.get_release_plan(&plan_id)
}

/// Records a step's outcome (from the read-back run status, a manual
/// done/failed with link, a confirmed skip, or a retry reset).
#[tauri::command]
pub fn workspace_release_update_step(
    state: State<'_, AppState>,
    plan_id: String,
    repo_id: String,
    status: ReleaseStepStatus,
    run_id: Option<u64>,
    run_url: Option<String>,
    note: Option<String>,
) -> Result<ReleasePlan, AppError> {
    state.storage.update_release_step(
        &plan_id,
        &repo_id,
        status,
        run_id,
        run_url.as_deref(),
        note.as_deref(),
    )
}

#[tauri::command]
pub fn workspace_release_delete(
    state: State<'_, AppState>,
    plan_id: String,
) -> Result<(), AppError> {
    state.storage.delete_release_plan(&plan_id)
}

/// Root of a workspace repository, or the focused folder when `None`.
fn repo_or_focused_root(state: &AppState, workspace_id: Option<&str>) -> Result<PathBuf, AppError> {
    match workspace_id {
        Some(id) => grouped_repo_root(state, id),
        None => state.workspace.current_root(),
    }
}

/// Worktrees of one repository (W6), with agent ownership and live use.
#[tauri::command]
pub fn repo_worktrees(
    state: State<'_, AppState>,
    workspace_id: Option<String>,
) -> Result<Vec<git::RepoWorktreeInfo>, AppError> {
    let root = repo_or_focused_root(&state, workspace_id.as_deref())?;
    git::repo_worktrees(&root, &state.agents.active_workdirs())
}

/// Removes a clean, unused agent worktree of one repository; never forces.
#[tauri::command]
pub fn repo_worktree_remove(
    state: State<'_, AppState>,
    workspace_id: Option<String>,
    worktree_path: String,
) -> Result<(), AppError> {
    let root = repo_or_focused_root(&state, workspace_id.as_deref())?;
    git::remove_agent_worktree(&root, &worktree_path, &state.agents.active_workdirs())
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
pub async fn update_app_settings(
    state: State<'_, AppState>,
    settings: AppSettings,
) -> Result<AppSettings, AppError> {
    let saved = state.storage.update_settings(&settings)?;
    state
        .agents
        .set_workflow_config(saved.agent_workflow.clone());
    Ok(saved)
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
pub fn list_server_profiles(
    state: State<'_, AppState>,
    workspace_id: Option<String>,
) -> Result<Vec<ServerProfile>, AppError> {
    state.storage.list_server_profiles(workspace_id.as_deref())
}

#[tauri::command]
pub fn upsert_server_profile(
    state: State<'_, AppState>,
    input: ServerProfileInput,
) -> Result<ServerProfile, AppError> {
    state.storage.upsert_server_profile(&input)
}

#[tauri::command]
pub fn delete_server_profile(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<(), AppError> {
    state.storage.delete_server_profile(&server_id)
}

#[tauri::command]
pub fn ssh_probe_host_key(
    state: State<'_, AppState>,
    host: String,
    port: u16,
) -> Result<HostVerificationResult, AppError> {
    probe_host_key(&state.known_hosts_path, &host, port, 8)
}

#[tauri::command]
pub fn ssh_trust_host_key(
    state: State<'_, AppState>,
    host: String,
    port: u16,
    observed_entry_line: String,
) -> Result<HostVerificationResult, AppError> {
    trust_host_key(&state.known_hosts_path, &host, port, &observed_entry_line)
}

#[tauri::command]
pub fn ssh_forget_host_key(
    state: State<'_, AppState>,
    host: String,
    port: u16,
) -> Result<(), AppError> {
    forget_host_key(&state.known_hosts_path, &host, port)
}

#[tauri::command]
pub fn ssh_collect_metrics(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<LinuxMetricsSnapshot, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 10)?;
    let snap = collect_remote_metrics(&target)?;
    state.storage.record_health_sample(&server_id, &snap)?;
    Ok(snap)
}

#[tauri::command]
pub fn ssh_get_health_history(
    state: State<'_, AppState>,
    server_id: String,
    limit: Option<usize>,
) -> Result<Vec<LinuxMetricsSnapshot>, AppError> {
    state
        .storage
        .list_health_samples(&server_id, limit.unwrap_or(20))
}

#[tauri::command]
pub fn sftp_list_dir(
    state: State<'_, AppState>,
    server_id: String,
    remote_path: String,
) -> Result<Vec<SftpEntry>, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 10)?;
    sftp::sftp_list_dir(&target, &remote_path)
}

#[tauri::command]
pub fn sftp_mkdir(
    state: State<'_, AppState>,
    server_id: String,
    remote_path: String,
) -> Result<String, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 10)?;
    sftp::sftp_mkdir(&target, &remote_path)
}

#[tauri::command]
pub fn sftp_rename(
    state: State<'_, AppState>,
    server_id: String,
    from_path: String,
    to_path: String,
) -> Result<String, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 10)?;
    sftp::sftp_rename(&target, &from_path, &to_path)
}

#[tauri::command]
pub fn sftp_download_to_workspace(
    state: State<'_, AppState>,
    server_id: String,
    remote_path: String,
    local_relative_path: String,
) -> Result<SftpTransferResult, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 10)?;
    let local_dest = state
        .workspace
        .resolve_scoped_write_path(&local_relative_path)?;
    sftp::sftp_download(&target, &remote_path, &local_dest)
}

#[tauri::command]
pub fn sftp_upload_from_workspace(
    state: State<'_, AppState>,
    server_id: String,
    local_relative_path: String,
    remote_path: String,
    overwrite: Option<bool>,
) -> Result<SftpTransferResult, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 10)?;
    let local_src = state
        .workspace
        .resolve_existing_target(Some(&local_relative_path))?;
    sftp::sftp_upload(
        &target,
        &local_src,
        &remote_path,
        overwrite.unwrap_or(false),
    )
}

#[tauri::command]
pub async fn pty_spawn(
    app: AppHandle,
    state: State<'_, AppState>,
    cols: u16,
    rows: u16,
    workdir: Option<String>,
) -> Result<String, AppError> {
    let cwd = terminal_cwd(&state, workdir.as_deref())?;
    let pty = Arc::clone(&state.pty);
    tauri::async_runtime::spawn_blocking(move || {
        let (on_data, on_exit) = pty_emitters(app);
        pty.spawn_session(cwd, cols, rows, on_data, on_exit)
    })
    .await
    .map_err(|e| AppError::PtyError(format!("PTY spawn task failed: {e}")))?
}

#[tauri::command]
pub fn pty_spawn_ssh(
    app: AppHandle,
    state: State<'_, AppState>,
    server_id: String,
    cols: u16,
    rows: u16,
) -> Result<String, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 10)?;
    let (on_data, on_exit) = pty_emitters(app);
    state
        .pty
        .spawn_ssh_session(&target, cols, rows, on_data, on_exit)
}

#[tauri::command]
pub fn pty_spawn_provider(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    profile_id: Option<String>,
    cols: u16,
    rows: u16,
    workdir: Option<String>,
) -> Result<String, AppError> {
    if !matches!(
        provider,
        Provider::ClaudeTerminal | Provider::Antigravity | Provider::Codex
    ) {
        return Err(AppError::AgentError(format!(
            "Provider {:?} does not use interactive PTY mode",
            provider
        )));
    }
    let bin = resolve_provider_binary(provider).ok_or_else(|| {
        AppError::NotFound(format!(
            "Provider {:?} CLI is not installed in allowlisted paths; explicitly disabled",
            provider
        ))
    })?;
    let extra_env = crate::agents::profiles::profile_env(provider, profile_id.as_deref())?;
    let cwd = terminal_cwd(&state, workdir.as_deref())?;
    let (on_data, on_exit) = pty_emitters(app);
    state.pty.spawn_program_session_with_env(
        &bin,
        &[],
        cwd,
        &extra_env,
        cols,
        rows,
        on_data,
        on_exit,
    )
}

/// Folder a terminal starts in: the selected agent session's folder when one
/// is given (only the workspace's repositories and their registered
/// worktrees are accepted, see `agent_working_dir`), else the workspace root.
fn terminal_cwd(state: &AppState, workdir: Option<&str>) -> Result<PathBuf, AppError> {
    match workdir.map(str::trim).filter(|w| !w.is_empty()) {
        Some(dir) => agent_working_dir(state, dir),
        None => state.workspace.current_root(),
    }
}

fn pty_emitters(
    app: AppHandle,
) -> (
    impl Fn(String, String) + Send + 'static,
    impl Fn(String, Option<u32>) + Send + 'static,
) {
    let app_data = app.clone();
    let app_exit = app;
    (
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
pub async fn pty_write(
    state: State<'_, AppState>,
    session_id: String,
    data: String,
) -> Result<(), AppError> {
    let pty = Arc::clone(&state.pty);
    tauri::async_runtime::spawn_blocking(move || pty.write(&session_id, &data))
        .await
        .map_err(|e| AppError::PtyError(format!("PTY write task failed: {e}")))?
}

#[tauri::command]
pub async fn pty_resize(
    state: State<'_, AppState>,
    session_id: String,
    cols: u16,
    rows: u16,
) -> Result<(), AppError> {
    let pty = Arc::clone(&state.pty);
    tauri::async_runtime::spawn_blocking(move || pty.resize(&session_id, cols, rows))
        .await
        .map_err(|e| AppError::PtyError(format!("PTY resize task failed: {e}")))?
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

fn current_workspace_id(state: &AppState) -> Result<String, AppError> {
    let root = state.workspace.current_root()?;
    let canonical_path = path_to_slash(&root);
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| canonical_path.clone());
    let rec = state.storage.upsert_workspace(&canonical_path, &name)?;
    Ok(rec.id)
}

async fn run_github_blocking<F, T>(f: F) -> Result<T, AppError>
where
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
    T: Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::GitHubError {
            status: None,
            message: format!("GitHub background task failed: {e}"),
        })?
}

#[tauri::command]
pub async fn github_auth_status(
    state: State<'_, AppState>,
    request_id: Option<String>,
) -> Result<GitHubAuthStatus, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.auth_status(request_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn github_detect_workspace_repo(
    state: State<'_, AppState>,
) -> Result<Option<GitHubRepoSlug>, AppError> {
    let root = state.workspace.current_root()?;
    run_github_blocking(move || git::detect_github_repo_slug(&root)).await
}

#[tauri::command]
pub fn github_get_repo_binding(
    state: State<'_, AppState>,
) -> Result<Option<RepositoryBinding>, AppError> {
    let ws_id = current_workspace_id(&state)?;
    state.storage.get_repository_binding(&ws_id)
}

#[tauri::command]
pub fn github_set_repo_binding(
    state: State<'_, AppState>,
    owner: String,
    repo: String,
    source: String,
) -> Result<RepositoryBinding, AppError> {
    let ws_id = current_workspace_id(&state)?;
    state
        .storage
        .set_repository_binding(&ws_id, &owner, &repo, &source)
}

#[tauri::command]
pub fn github_clear_repo_binding(state: State<'_, AppState>) -> Result<(), AppError> {
    let ws_id = current_workspace_id(&state)?;
    state.storage.delete_repository_binding(&ws_id)
}

#[tauri::command]
pub async fn github_get_repo(
    state: State<'_, AppState>,
    slug: String,
    if_none_match: Option<String>,
    request_id: Option<String>,
) -> Result<GitHubApiResult<GitHubRepoSummary>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.get_repo_summary(&slug, if_none_match.as_deref(), request_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn github_list_pulls(
    state: State<'_, AppState>,
    slug: String,
    state_filter: String,
    page: u32,
    per_page: u8,
    if_none_match: Option<String>,
    request_id: Option<String>,
) -> Result<GitHubApiResult<Vec<GitHubPullRequest>>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.list_pulls(
            &slug,
            &state_filter,
            page,
            per_page,
            if_none_match.as_deref(),
            request_id.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn github_list_pull_files(
    state: State<'_, AppState>,
    slug: String,
    number: u64,
    request_id: Option<String>,
) -> Result<GitHubApiResult<Vec<GitHubPullFile>>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.list_pull_files(&slug, number, request_id.as_deref())
    })
    .await
}

/// Opens a github.com page in the system browser. Only `https://github.com/`
/// URLs are allowed; the URL is passed as a single argument (no shell).
#[tauri::command]
pub fn open_github_url(url: String) -> Result<(), AppError> {
    validate_github_web_url(&url)?;
    crate::platform::open_url_in_browser(&url)
}

pub fn validate_github_web_url(url: &str) -> Result<(), AppError> {
    let ok = url.len() <= 512
        && url.starts_with("https://github.com/")
        && url
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '<' | '>' | '`'));
    if ok {
        Ok(())
    } else {
        Err(AppError::InvalidPath(
            "Only https://github.com/ links can be opened".into(),
        ))
    }
}

/// Opens an http(s) link from agent chat or a Markdown preview in the system
/// browser. The URL is passed as a single argument (no shell).
#[tauri::command]
pub fn open_external_url(url: String) -> Result<(), AppError> {
    validate_external_web_url(&url)?;
    crate::platform::open_url_in_browser(&url)
}

/// Accepts only absolute `http://`/`https://` URLs with a host, made of
/// printable ASCII (the frontend normalises IDN hosts and non-ASCII paths
/// with `new URL(..).href` first). Rejects quotes, backslashes, angle
/// brackets and backticks.
pub fn validate_external_web_url(url: &str) -> Result<(), AppError> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"));
    let host_ok = rest
        .and_then(|r| r.split(['/', '?', '#']).next())
        .is_some_and(|authority| {
            let host = authority.rsplit('@').next().unwrap_or("");
            !host.is_empty() && !host.starts_with(':')
        });
    let ok = url.len() <= 2048
        && host_ok
        && url
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\\' | '<' | '>' | '`'));
    if ok {
        Ok(())
    } else {
        Err(AppError::InvalidPath(
            "Only http:// and https:// links can be opened".into(),
        ))
    }
}

/// Checks out a pull request into a `nostd/pr-<n>` worktree (fetch is read-only).
#[tauri::command]
pub async fn git_worktree_for_pull(
    state: State<'_, AppState>,
    number: u64,
) -> Result<GitWorktreeInfo, AppError> {
    let root = state.workspace.current_root()?;
    tauri::async_runtime::spawn_blocking(move || git::worktree_for_pull(&root, number))
        .await
        .map_err(|e| AppError::GitError(format!("Worktree task failed: {e}")))?
}

#[tauri::command]
pub async fn github_list_workflow_runs(
    state: State<'_, AppState>,
    slug: String,
    page: u32,
    per_page: u8,
    if_none_match: Option<String>,
    request_id: Option<String>,
) -> Result<GitHubApiResult<Vec<GitHubWorkflowRun>>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.list_workflow_runs(
            &slug,
            page,
            per_page,
            if_none_match.as_deref(),
            request_id.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn github_list_run_jobs(
    state: State<'_, AppState>,
    slug: String,
    run_id: u64,
    if_none_match: Option<String>,
    request_id: Option<String>,
) -> Result<GitHubApiResult<Vec<GitHubWorkflowJob>>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.list_run_jobs(
            &slug,
            run_id,
            if_none_match.as_deref(),
            request_id.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn github_get_job_logs(
    state: State<'_, AppState>,
    slug: String,
    job_id: u64,
    max_bytes: Option<usize>,
    request_id: Option<String>,
) -> Result<GitHubJobLogs, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    let limit = max_bytes.unwrap_or(DEFAULT_MAX_JOB_LOG_BYTES);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.get_job_logs(&slug, job_id, limit, request_id.as_deref())
    })
    .await
}

#[tauri::command]
pub fn github_cancel_request(
    state: State<'_, AppState>,
    request_id: String,
) -> Result<bool, AppError> {
    Ok(state.github_tracker.cancel(&request_id))
}

#[tauri::command]
pub async fn agent_list_providers() -> Result<Vec<ProviderDescriptor>, AppError> {
    tauri::async_runtime::spawn_blocking(list_provider_descriptors)
        .await
        .map_err(|e| AppError::AgentError(format!("Provider discovery failed: {e}")))
}

#[tauri::command]
pub fn agent_get_provider_key_status() -> Result<Vec<ProviderKeyStatus>, AppError> {
    list_provider_key_statuses()
}

#[tauri::command]
pub fn agent_set_provider_api_key(
    provider: Provider,
    api_key: String,
) -> Result<ProviderKeyStatus, AppError> {
    set_provider_api_key(provider, &api_key)
}

#[tauri::command]
pub fn agent_delete_provider_api_key(provider: Provider) -> Result<ProviderKeyStatus, AppError> {
    delete_provider_api_key(provider)
}

#[tauri::command]
pub async fn agent_get_ollama_config() -> Result<OllamaConfigStatus, AppError> {
    tauri::async_runtime::spawn_blocking(get_ollama_config_status)
        .await
        .map_err(|e| AppError::AgentError(format!("Ollama probe task failed: {e}")))
}

#[tauri::command]
pub async fn agent_set_ollama_endpoint(endpoint: String) -> Result<OllamaConfigStatus, AppError> {
    tauri::async_runtime::spawn_blocking(move || {
        save_ollama_endpoint(&endpoint)?;
        Ok(get_ollama_config_status())
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Ollama update task failed: {e}")))?
}

#[tauri::command]
pub fn agent_list_profiles(
    provider: Provider,
) -> Result<Vec<crate::agents::profiles::AgentAccountProfile>, AppError> {
    crate::agents::profiles::list_profiles(provider)
}

#[tauri::command]
pub fn agent_create_profile(
    provider: Provider,
    label: String,
) -> Result<crate::agents::profiles::AgentAccountProfile, AppError> {
    crate::agents::profiles::create_profile(provider, &label)
}

#[tauri::command]
pub fn agent_delete_profile(provider: Provider, profile_id: String) -> Result<(), AppError> {
    crate::agents::profiles::delete_profile(provider, &profile_id)
}

#[tauri::command]
pub async fn agent_start_acp_session(
    app: AppHandle,
    state: State<'_, AppState>,
    provider: Provider,
    profile_id: Option<String>,
    isolate: Option<bool>,
    workdir: Option<String>,
    repo_id: Option<String>,
) -> Result<AgentSessionSummary, AppError> {
    // Repository-scoped sessions (W5) run in a workspace repository other than
    // the one the editor is focused on; otherwise use the open folder.
    let root = match repo_id.as_deref() {
        Some(id) => grouped_repo_root(&state, id)?,
        None => state.workspace.current_root()?,
    };
    // Set only when this call creates the worktree, so it can be undone if
    // the session fails to start.
    let mut created_worktree: Option<String> = None;
    let cwd = if let Some(wd) = workdir {
        // The workspace root (e.g. a reviewer of a non-isolated session) or an
        // existing linked worktree (e.g. a PR checkout); never an arbitrary directory.
        git::allowed_agent_dir(&root, std::path::Path::new(&wd))?.ok_or_else(|| {
            AppError::GitError("Agent workdir must be a worktree of this repository".into())
        })?
    } else if isolate.unwrap_or(false) {
        // Each isolated session gets its own worktree + branch so concurrent
        // agents never write into the main working tree or each other's.
        let short = uuid::Uuid::new_v4().simple().to_string();
        let wt = git::create_agent_session_worktree(&root, &short[..8])?;
        created_worktree = Some(wt.path.clone());
        std::path::PathBuf::from(wt.path)
    } else {
        root.clone()
    };
    let agents = Arc::clone(&state.agents);
    let app_perm = app.clone();
    let app_state = app;

    let result = tauri::async_runtime::spawn_blocking(move || {
        agents.start_acp_session_with_profile(
            provider,
            &cwd,
            profile_id.as_deref(),
            move |item| {
                let _ = app_perm.emit("agent:permission-request", item);
            },
            move |summary| {
                let _ = app_state.emit("agent:state-changed", summary);
            },
        )
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Agent start task failed: {e}")))
    .and_then(|r| r);
    if result.is_err() {
        if let Some(path) = created_worktree {
            // Unused, clean and on HEAD's commit, so the merged-worktree prune
            // removes it and its branch; it keeps it if anything was written.
            let _ = git::prune_merged_agent_worktree(&root, &path, &[]);
        }
    }
    result
}

#[tauri::command]
pub async fn agent_send_prompt(
    state: State<'_, AppState>,
    session_id: String,
    prompt: String,
    attachments: Option<Vec<PromptAttachment>>,
    model: Option<String>,
    effort: Option<String>,
) -> Result<AgentPromptResult, AppError> {
    let agents = Arc::clone(&state.agents);
    let attachments = attachments.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || {
        agents.send_prompt_with_options(
            &session_id,
            &prompt,
            &attachments,
            model.as_deref(),
            effort.as_deref(),
        )
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Agent prompt task failed: {e}")))?
}

/// Stops the session's running prompt. Off the main thread: stopping Claude
/// waits for its process group to exit.
#[tauri::command]
pub async fn agent_cancel_prompt(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<AgentSessionSummary, AppError> {
    let agents = Arc::clone(&state.agents);
    tauri::async_runtime::spawn_blocking(move || agents.cancel_prompt(&session_id))
        .await
        .map_err(|e| AppError::AgentError(format!("Agent cancel task failed: {e}")))?
}

/// Shares a chat with paired phones or stops sharing it (ADR 0004). Each
/// chat is hidden from phones until the user shares it.
#[tauri::command]
pub fn agent_set_remote_shared(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    shared: bool,
) -> Result<AgentSessionSummary, AppError> {
    let summary = state.agents.set_remote_shared(&session_id, shared)?;
    let _ = app.emit("agent:state-changed", &summary);
    Ok(summary)
}

#[tauri::command]
pub fn agent_respond_permission(
    state: State<'_, AppState>,
    session_id: String,
    request_id: serde_json::Value,
    decision: PermissionDecision,
) -> Result<(), AppError> {
    state
        .agents
        .respond_permission(&session_id, &request_id, decision)
}

#[tauri::command]
pub fn agent_set_approval_mode(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    mode: ApprovalMode,
) -> Result<AgentSessionSummary, AppError> {
    let summary = state.agents.set_approval_mode(&session_id, mode)?;
    let _ = app.emit("agent:state-changed", summary.clone());
    Ok(summary)
}

#[tauri::command]
pub async fn agent_get_session(
    state: State<'_, AppState>,
    session_id: String,
    since_sequence: Option<u64>,
) -> Result<AgentSessionDetail, AppError> {
    let agents = Arc::clone(&state.agents);
    tauri::async_runtime::spawn_blocking(move || {
        agents.get_session_detail_since(&session_id, since_sequence)
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Agent session read failed: {e}")))?
}

/// Shows a live agent session's working folder in the system file manager.
/// Takes a session id, not a path, so only folders an agent already runs in
/// can be revealed.
#[tauri::command]
pub fn agent_reveal_session_folder(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<(), AppError> {
    let workdir = state.agents.session_workdir(&session_id)?;
    let dir = std::fs::canonicalize(&workdir)
        .map_err(|_| AppError::NotFound(format!("Session folder {workdir}")))?;
    crate::platform::reveal_in_file_manager(&dir)
}

#[tauri::command]
pub fn agent_close_session(state: State<'_, AppState>, session_id: String) -> Result<(), AppError> {
    let workdir = state.agents.session_workdir(&session_id).ok();
    state.agents.close_session(&session_id)?;
    // Best effort: drop the session's worktree when nothing in it can be lost
    // (clean, branch already merged). Otherwise it stays for resume/review.
    if let (Some(wd), Ok(roots)) = (workdir, conversation_repo_roots(&state)) {
        let active = state.agents.active_workdirs();
        for root in roots {
            if git::prune_merged_agent_worktree(&root, &wd, &active).unwrap_or(false) {
                break;
            }
        }
    }
    Ok(())
}

/// Continues an open Claude Code chat on another account profile.
#[tauri::command]
pub async fn agent_continue_on_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    from_profile_id: Option<String>,
    to_profile_id: Option<String>,
) -> Result<AgentSessionSummary, AppError> {
    let agents = Arc::clone(&state.agents);
    let app_perm = app.clone();
    let app_state = app;
    tauri::async_runtime::spawn_blocking(move || {
        agents.continue_on_profile(
            &session_id,
            from_profile_id.as_deref(),
            to_profile_id.as_deref(),
            move |item| {
                let _ = app_perm.emit("agent:permission-request", item);
            },
            move |summary| {
                let _ = app_state.emit("agent:state-changed", summary);
            },
        )
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Account switch task failed: {e}")))?
}

/// A saved conversation reopened as a live session, plus the frontend's own
/// saved prompt list (opaque JSON) so the chat timeline can be rebuilt.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumedConversation {
    pub summary: AgentSessionSummary,
    pub conversation: AgentConversationSummary,
    pub prompts: serde_json::Value,
}

/// Where an agent session runs and what it has changed, so concurrent
/// sessions' edits can be told apart.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionEnvironment {
    pub session_id: String,
    pub workspace_root: String,
    pub workdir: String,
    /// True when the session runs in its own linked git worktree.
    pub isolated: bool,
    pub is_repo: bool,
    pub branch: Option<String>,
    pub changed_files: usize,
    pub host: String,
}

#[tauri::command]
pub async fn agent_session_environment(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<AgentSessionEnvironment, AppError> {
    let roots = agent_repo_roots(&state)?;
    let workdir = state.agents.session_workdir(&session_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let workdir_path = PathBuf::from(&workdir);
        let root = agent_root_for(&roots, &workdir_path)?
            .or_else(|| roots.first().cloned())
            .ok_or(AppError::WorkspaceNotOpen)?;
        let isolated = workdir_path != root
            && git::registered_linked_worktree(&root, &workdir_path)?.is_some();
        let status = git::git_status(&workdir_path)?;
        Ok(AgentSessionEnvironment {
            session_id,
            workspace_root: root.to_string_lossy().to_string(),
            workdir,
            isolated,
            is_repo: status.is_repo,
            branch: status.branch,
            changed_files: status.entries.len(),
            host: "local".to_string(),
        })
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Session environment task failed: {e}")))?
}

fn workspace_key(state: &AppState) -> Result<String, AppError> {
    Ok(state
        .workspace
        .current_root()?
        .to_string_lossy()
        .to_string())
}

fn provider_key(provider: Provider) -> Result<String, AppError> {
    serde_json::to_value(provider)
        .ok()
        .and_then(|v| v.as_str().map(ToString::to_string))
        .ok_or_else(|| AppError::AgentError("Unknown provider".into()))
}

/// Saves a live session so it can be resumed after restart. Returns false when
/// there is nothing resumable yet (e.g. Claude has not completed a turn).
#[tauri::command]
pub fn agent_save_conversation(
    state: State<'_, AppState>,
    session_id: String,
    profile_id: Option<String>,
    title: String,
    prompts: serde_json::Value,
) -> Result<bool, AppError> {
    let Some(snapshot) = state.agents.snapshot_for_save(&session_id)? else {
        return Ok(false);
    };
    if !prompts.is_array() {
        return Err(AppError::AgentError("prompts must be an array".into()));
    }
    // File the conversation under the repository it ran in (any repository of
    // the workspace, or the one a linked worktree belongs to).
    let roots = agent_repo_roots(&state)?;
    let workspace_path = match agent_root_for(&roots, std::path::Path::new(&snapshot.workdir))? {
        Some(root) => root.to_string_lossy().to_string(),
        None => workspace_key(&state)?,
    };
    let provider = provider_key(snapshot.provider)?;
    // Transcripts can contain tool output; never persist secrets (AGENTS.md).
    // Only the display copy is redacted; the agent's own context is unaffected.
    let mut events = serde_json::to_value(&snapshot.events)
        .map_err(|e| AppError::StorageError(format!("Failed to encode events: {e}")))?;
    redact_json_strings(&mut events);
    let mut prompts = prompts;
    redact_json_strings(&mut prompts);
    let events_json = serde_json::to_string(&events)
        .map_err(|e| AppError::StorageError(format!("Failed to encode events: {e}")))?;
    let prompts_json = serde_json::to_string(&prompts)
        .map_err(|e| AppError::StorageError(format!("Failed to encode prompts: {e}")))?;
    let title = redact_secrets(&title);
    state
        .storage
        .save_agent_conversation(&AgentConversationInput {
            id: &session_id,
            workspace_path: &workspace_path,
            provider: &provider,
            remote_session_id: &snapshot.remote_session_id,
            profile_id: profile_id.as_deref(),
            title: &title,
            events_json: &events_json,
            prompts_json: &prompts_json,
            workdir: (snapshot.workdir != workspace_path).then_some(snapshot.workdir.as_str()),
        })?;
    Ok(true)
}

#[tauri::command]
pub fn agent_list_conversations(
    state: State<'_, AppState>,
) -> Result<Vec<AgentConversationSummary>, AppError> {
    let paths: Vec<String> = conversation_repo_roots(&state)?
        .iter()
        .map(|r| r.to_string_lossy().to_string())
        .collect();
    state.storage.list_agent_conversations_in(&paths)
}

/// The focused repository plus the other repositories of every workspace
/// that contains it: saved conversations from any of them are listed and resumable.
fn conversation_repo_roots(state: &AppState) -> Result<Vec<PathBuf>, AppError> {
    let current = state.workspace.current_root()?;
    let mut roots = vec![current.clone()];
    let current_str = current.to_string_lossy().to_string();
    for group in state.storage.list_workspace_groups()? {
        if !group.repos.iter().any(|r| r.canonical_path == current_str) {
            continue;
        }
        for repo in group.repos {
            if let Ok(root) = grouped_repo_root(state, &repo.workspace_id) {
                if !roots.contains(&root) {
                    roots.push(root);
                }
            }
        }
    }
    Ok(roots)
}

#[tauri::command]
pub fn agent_delete_conversation(
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<(), AppError> {
    state.storage.delete_agent_conversation(&conversation_id)
}

/// Reopens a saved conversation in the current workspace (Claude: `--resume`;
/// ACP: `session/load` when supported, else a fresh context with a marker).
#[tauri::command]
pub async fn agent_resume_conversation(
    app: AppHandle,
    state: State<'_, AppState>,
    conversation_id: String,
) -> Result<ResumedConversation, AppError> {
    let record = state
        .storage
        .get_agent_conversation(&conversation_id)?
        .ok_or_else(|| AppError::NotFound("Saved conversation not found".into()))?;
    let cwd = conversation_repo_roots(&state)?
        .into_iter()
        .find(|root| root.to_string_lossy() == record.workspace_path.as_str())
        .ok_or_else(|| {
            AppError::AgentError("Saved conversation belongs to a different workspace".into())
        })?;
    let provider: Provider =
        serde_json::from_value(serde_json::Value::String(record.summary.provider.clone()))
            .map_err(|_| {
                AppError::AgentError("Saved conversation has an unknown provider".into())
            })?;
    let events: Vec<AgentEvent> = serde_json::from_str(&record.events_json)
        .map_err(|e| AppError::StorageError(format!("Corrupt saved transcript: {e}")))?;
    let prompts: serde_json::Value = serde_json::from_str(&record.prompts_json)
        .unwrap_or_else(|_| serde_json::Value::Array(Vec::new()));
    // Resume inside the session's isolated worktree only if it is still a
    // registered worktree of this repository; otherwise use the workspace root.
    let roots = agent_repo_roots(&state)?;
    let cwd = match record.workdir.as_deref() {
        Some(wd) => {
            let wd = std::path::Path::new(wd);
            match agent_root_for(&roots, wd)? {
                // The root itself (any workspace repository) or a linked worktree of it.
                Some(root) => git::allowed_agent_dir(&root, wd)?.unwrap_or(cwd),
                None => cwd,
            }
        }
        None => cwd,
    };

    let agents = Arc::clone(&state.agents);
    let app_perm = app.clone();
    let app_state = app;
    let profile_id = record.summary.profile_id.clone();
    let spec = RestoreSpec {
        session_id: record.summary.id.clone(),
        remote_session_id: record.remote_session_id.clone(),
        events,
    };
    let summary = tauri::async_runtime::spawn_blocking(move || {
        agents.restore_session_with_profile(
            provider,
            &cwd,
            profile_id.as_deref(),
            spec,
            move |item| {
                let _ = app_perm.emit("agent:permission-request", item);
            },
            move |summary| {
                let _ = app_state.emit("agent:state-changed", summary);
            },
        )
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Agent resume task failed: {e}")))??;

    // Remote clients (ADR 0004) read prompts from the backend log.
    let _ = state
        .agents
        .seed_prompt_log(&summary.id, &saved_prompt_log(&prompts));

    Ok(ResumedConversation {
        summary,
        conversation: record.summary,
        prompts,
    })
}

/// `(afterSequence, text)` pairs from a saved conversation's prompts JSON.
fn saved_prompt_log(prompts: &serde_json::Value) -> Vec<(u64, String)> {
    prompts
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|p| {
                    let text = p.get("text")?.as_str()?.to_string();
                    let after = p.get("afterSequence").and_then(|v| v.as_u64()).unwrap_or(0);
                    Some((after, text))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[tauri::command]
pub async fn agent_set_model(
    state: State<'_, AppState>,
    session_id: String,
    model_id: String,
) -> Result<(), AppError> {
    let agents = Arc::clone(&state.agents);
    tauri::async_runtime::spawn_blocking(move || agents.set_model(&session_id, &model_id))
        .await
        .map_err(|e| AppError::AgentError(format!("Agent set_model task failed: {e}")))?
}

#[tauri::command]
pub async fn github_list_workflows(
    state: State<'_, AppState>,
    slug: String,
    request_id: Option<String>,
) -> Result<GitHubApiResult<Vec<GitHubWorkflowDef>>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.list_workflows(&slug, request_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn github_list_environments(
    state: State<'_, AppState>,
    slug: String,
    request_id: Option<String>,
) -> Result<GitHubApiResult<Vec<GitHubEnvironment>>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.list_environments(&slug, request_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn github_list_deployments(
    state: State<'_, AppState>,
    slug: String,
    environment: Option<String>,
    page: u32,
    per_page: u8,
    request_id: Option<String>,
) -> Result<GitHubApiResult<Vec<GitHubDeployment>>, AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.list_deployments(
            &slug,
            environment.as_deref(),
            page,
            per_page,
            request_id.as_deref(),
        )
    })
    .await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn github_dispatch_workflow(
    state: State<'_, AppState>,
    slug: String,
    workflow_id: String,
    git_ref: String,
    environment: String,
    approved_production: bool,
    server_id: Option<String>,
    notes: Option<String>,
    inputs: Option<serde_json::Value>,
    request_id: Option<String>,
) -> Result<DeploymentRecord, AppError> {
    let ws_id = current_workspace_id(&state)?;
    let env_clean = environment.trim().to_string();
    if env_clean.eq_ignore_ascii_case("production") && !approved_production {
        return Err(AppError::GitHubError {
            status: Some(403),
            message:
                "Explicit production approval is required before dispatching a production deployment"
                    .into(),
        });
    }

    let tracker = Arc::clone(&state.github_tracker);
    let slug_c = slug.clone();
    let wf_c = workflow_id.clone();
    let ref_c = git_ref.clone();
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.dispatch_workflow(&slug_c, &wf_c, &ref_c, inputs, request_id.as_deref())
    })
    .await?;

    state.storage.record_deployment_action(
        &ws_id,
        &DeploymentActionInput {
            repo_slug: slug,
            environment: env_clean,
            git_ref,
            workflow_id: Some(workflow_id),
            action: "deploy".into(),
            status: "dispatched".into(),
            approved_by_user: approved_production,
            server_id,
            notes,
        },
    )
}

#[tauri::command]
pub async fn github_rerun_workflow(
    state: State<'_, AppState>,
    slug: String,
    run_id: u64,
    failed_only: bool,
    request_id: Option<String>,
) -> Result<(), AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.rerun_workflow(&slug, run_id, failed_only, request_id.as_deref())
    })
    .await
}

#[tauri::command]
pub async fn github_cancel_workflow_run(
    state: State<'_, AppState>,
    slug: String,
    run_id: u64,
    request_id: Option<String>,
) -> Result<(), AppError> {
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        client.cancel_workflow_run(&slug, run_id, request_id.as_deref())
    })
    .await
}

#[tauri::command]
pub fn github_analyze_workflows(
    state: State<'_, AppState>,
) -> Result<Vec<crate::github::WorkflowAnalysis>, AppError> {
    let root = state.workspace.current_root()?;
    crate::github::analyze_workspace_workflows(&root)
}

#[tauri::command]
pub fn project_config_load(
    state: State<'_, AppState>,
) -> Result<Option<crate::workspace::project_config::ProjectConfigSummary>, AppError> {
    let root = state.workspace.current_root()?;
    let path = root.join("nostd.yaml");
    if !path.is_file() {
        return Ok(None);
    }
    let content = std::fs::read_to_string(&path)
        .map_err(|e| AppError::Io(format!("Failed to read nostd.yaml: {e}")))?;
    Ok(Some(
        crate::workspace::project_config::parse_project_config_yaml(&content)?,
    ))
}

#[tauri::command]
pub fn project_config_export(
    state: State<'_, AppState>,
    repository: Option<String>,
) -> Result<String, AppError> {
    let root = state.workspace.current_root()?;
    let name = root
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("workspace");
    let workflow = state.storage.get_settings().map(|s| s.agent_workflow).ok();
    Ok(
        crate::workspace::project_config::export_sanitized_project_config_with_workflow(
            name,
            repository.as_deref(),
            &[],
            workflow.as_ref(),
        ),
    )
}

#[tauri::command]
pub fn cicd_list_deployment_history(
    state: State<'_, AppState>,
    limit: Option<usize>,
) -> Result<Vec<DeploymentRecord>, AppError> {
    let ws_id = current_workspace_id(&state)?;
    state
        .storage
        .list_deployment_records(&ws_id, limit.unwrap_or(50))
}

#[tauri::command]
pub fn cicd_record_rollback(
    state: State<'_, AppState>,
    repo_slug: String,
    environment: String,
    target_ref: String,
    approved_production: bool,
    server_id: Option<String>,
    notes: Option<String>,
) -> Result<DeploymentRecord, AppError> {
    let ws_id = current_workspace_id(&state)?;
    state.storage.record_deployment_action(
        &ws_id,
        &DeploymentActionInput {
            repo_slug,
            environment,
            git_ref: target_ref,
            workflow_id: None,
            action: "rollback".into(),
            status: "rolled_back".into(),
            approved_by_user: approved_production,
            server_id,
            notes,
        },
    )
}

#[tauri::command]
pub async fn infra_get_snapshot(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<InfraSnapshot, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 12)?;
    tauri::async_runtime::spawn_blocking(move || {
        let raw = run_ssh_command(&target, INFRA_READONLY_SNAPSHOT_CMD)?;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        parse_infra_snapshot(&server_id, &raw, now_ms)
    })
    .await
    .map_err(|e| AppError::SshError(format!("Infra snapshot task failed: {e}")))?
}

#[tauri::command]
pub async fn infra_get_logs(
    state: State<'_, AppState>,
    server_id: String,
    kind: String,
    target_name: String,
    lines: Option<usize>,
) -> Result<String, AppError> {
    let profile = state.storage.get_server_profile(&server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 12)?;
    let cmd = build_readonly_logs_command(&kind, &target_name, lines.unwrap_or(100))?;
    tauri::async_runtime::spawn_blocking(move || run_ssh_command(&target, &cmd))
        .await
        .map_err(|e| AppError::SshError(format!("Infra logs task failed: {e}")))?
}

#[tauri::command]
pub async fn infra_execute_action(
    state: State<'_, AppState>,
    request: InfraActionRequest,
) -> Result<InfraActionOutcome, AppError> {
    let profile = state.storage.get_server_profile(&request.server_id)?;
    let target = ssh_target_from_profile(&profile, state.known_hosts_path.clone(), 25)?;
    let ts_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (cmd, backup_path, _) =
        build_guarded_infra_command(&request, &profile.environment, ts_secs)?;

    let req_clone = request.clone();
    let backup_clone = backup_path.clone();
    let exec_result = tauri::async_runtime::spawn_blocking(move || run_ssh_command(&target, &cmd))
        .await
        .map_err(|e| AppError::SshError(format!("Infra action task failed: {e}")))?;

    let (status, output) = match exec_result {
        Ok(out) => ("succeeded".to_string(), out),
        Err(err) => {
            let err_msg = err.to_string();
            let _ = state.storage.record_infra_audit(&InfraAuditInput {
                server_id: &req_clone.server_id,
                category: &req_clone.category,
                action: &req_clone.action,
                target: &req_clone.target,
                environment: &profile.environment,
                backup_path: backup_clone.as_deref(),
                approved_by_user: req_clone.approved_by_user,
                status: "failed",
                output_summary: &err_msg,
            });
            return Err(err);
        }
    };

    let _ = state.storage.record_infra_audit(&InfraAuditInput {
        server_id: &request.server_id,
        category: &request.category,
        action: &request.action,
        target: &request.target,
        environment: &profile.environment,
        backup_path: backup_path.as_deref(),
        approved_by_user: request.approved_by_user,
        status: &status,
        output_summary: &output,
    });

    Ok(InfraActionOutcome {
        category: request.category,
        action: request.action,
        target: request.target,
        backup_path,
        output,
        status,
    })
}

#[tauri::command]
pub fn infra_list_audit_logs(
    state: State<'_, AppState>,
    server_id: String,
    limit: Option<usize>,
) -> Result<Vec<InfraAuditRecord>, AppError> {
    state
        .storage
        .list_infra_audit(&server_id, limit.unwrap_or(40))
}

#[tauri::command]
pub fn agent_sanitize_attachment(
    label: String,
    source_kind: String,
    raw_content: String,
    max_bytes: Option<usize>,
) -> Result<DiagnosticAttachment, AppError> {
    sanitize_diagnostic_attachment(&label, &source_kind, &raw_content, max_bytes)
}

#[tauri::command]
pub fn agent_build_diagnostic_prompt(
    user_question: String,
    attachments: Vec<DiagnosticAttachment>,
) -> Result<String, AppError> {
    build_diagnostic_prompt(&user_question, &attachments)
}

#[tauri::command]
pub fn agent_extract_proposed_fixes(agent_output: String) -> ProposedFixPlan {
    parse_proposed_fixes(&agent_output)
}

/// The task link Rust decides for a review of `session_id` (SC-11): the
/// session's newest task run, its task's linked spec approved for spec.md
/// as read now, and the current plan.md hash. `None` otherwise. Never taken
/// from the renderer.
fn review_task_link(
    storage: &StorageService,
    session_id: &str,
) -> Result<Option<ReviewTaskLink>, AppError> {
    use crate::specs::stage_context::{plan_task_context, TaskStage};
    let Some((ws, task_id, run_id)) = storage.task_run_for_session(session_id)? else {
        return Ok(None);
    };
    let task = storage.get_task(&ws, &task_id)?;
    let Some(spec_id) = task.spec_id.clone() else {
        return Ok(None);
    };
    let plan = plan_task_context(
        storage,
        &task,
        TaskStage::Review,
        None,
        crate::context::retrieve::ContextStrategy::Balanced,
        None,
    )?;
    let (true, Some(spec_hash)) = (
        plan.meta.spec_approved,
        plan.meta.spec_revision_hash.clone(),
    ) else {
        return Ok(None);
    };
    let plan_hash = crate::specs::workflow::fresh_hashes(storage, &ws, &spec_id)?.1;
    Ok(Some(ReviewTaskLink {
        task_id,
        task_run_id: run_id,
        spec_id,
        spec_revision_hash: spec_hash,
        plan_revision_hash: plan_hash,
        requirement_ids: plan.meta.requirement_ids,
        package_id: None,
    }))
}

/// The link for a stored / incoming run document: only committable
/// reviews of a real session (not pull or integration reviews).
fn review_doc_task_link(
    storage: &StorageService,
    run: &serde_json::Value,
) -> Result<Option<ReviewTaskLink>, AppError> {
    let s = |k: &str| run.get(k).and_then(|v| v.as_str());
    let advisory = run.get("pull").is_some_and(|p| !p.is_null())
        || run.get("integrationTaskId").is_some_and(|p| !p.is_null())
        || s("scope") == Some("branch");
    match s("sourceSessionId") {
        Some(sid) if !advisory && !sid.is_empty() && sid.len() <= 200 => {
            review_task_link(storage, sid)
        }
        _ => Ok(None),
    }
}

/// Approved-spec input of a review whose session belongs to a task with an
/// approved linked spec (SC-11). `None` (not linked, no spec, or the spec is
/// not approved for spec.md as read now): the review is built as before.
fn review_task_context(
    app: &AppHandle,
    session_id: &str,
) -> Result<Option<(SpecReviewContext, ReviewTaskLink)>, AppError> {
    use crate::specs::stage_context::{plan_task_context, TaskStage};
    let state = app.state::<AppState>();
    let Some(base_link) = review_task_link(&state.storage, session_id)? else {
        return Ok(None);
    };
    let Some((ws, task_id, run_id)) = state.storage.task_run_for_session(session_id)? else {
        return Ok(None);
    };
    let task = state.storage.get_task(&ws, &task_id)?;
    let Some(spec_id) = task.spec_id.clone() else {
        return Ok(None);
    };
    let plan = plan_task_context(
        &state.storage,
        &task,
        TaskStage::Review,
        None,
        crate::context::retrieve::ContextStrategy::Balanced,
        None,
    )?;
    let (true, Some(spec_hash)) = (
        plan.meta.spec_approved,
        plan.meta.spec_revision_hash.clone(),
    ) else {
        return Ok(None);
    };
    let now = crate::specs::traceability::spec_now(&state.storage, &ws, &spec_id)?;
    if now.hash.as_deref() != Some(spec_hash.as_str()) {
        return Ok(None);
    }
    let ids = plan.meta.requirement_ids.clone();
    let requirements: Vec<SpecReviewItem> = now
        .requirements
        .iter()
        .filter(|r| ids.contains(&r.key))
        .map(|r| SpecReviewItem {
            key: r.key.clone(),
            text: r.text.clone(),
        })
        .collect();
    let acceptance: Vec<SpecReviewItem> = now
        .criteria
        .iter()
        .filter(|a| match &a.requirement_key {
            Some(k) => ids.contains(k),
            None => task.requirement_keys.is_empty(),
        })
        .map(|a| SpecReviewItem {
            key: a.key.clone(),
            text: a.text.clone(),
        })
        .collect();
    // The SC-09 review-stage package: paths and reasons only. The reviewer
    // reads bodies itself; a failed build just leaves the manifest out.
    let (manifest, package_id) = match crate::commands::context::build_task_package(
        app,
        &task,
        TaskStage::Review,
        None,
        crate::context::retrieve::ContextStrategy::Balanced,
        None,
    ) {
        Ok(m) => (
            m.body
                .evidence
                .iter()
                .map(|e| ManifestEntry {
                    repo_id: e.repo_id.clone(),
                    path: e.relative_path.clone(),
                    start_line: e.start_line,
                    end_line: e.end_line,
                    reasons: e.reason_codes.clone(),
                })
                .collect(),
            Some(m.package_id),
        ),
        Err(e) => {
            eprintln!("nostd: review context package not built: {e}");
            (Vec::new(), None)
        }
    };
    let plan_hash = crate::specs::workflow::fresh_hashes(&state.storage, &ws, &spec_id)?.1;
    Ok(Some((
        SpecReviewContext {
            spec_key: now.key,
            requirements,
            acceptance,
            manifest,
        },
        ReviewTaskLink {
            task_id,
            task_run_id: run_id,
            spec_id,
            spec_revision_hash: spec_hash,
            plan_revision_hash: plan_hash,
            requirement_ids: ids,
            package_id,
        },
    )))
    .map(|o| o.filter(|(_, l)| l.spec_revision_hash == base_link.spec_revision_hash))
}

/// The extended approval fingerprint of a task-linked review, read now:
/// spec.md and plan.md hashes of the task's spec and the branch a commit in
/// `dir` goes to (SC-11).
fn task_fingerprint(
    storage: &StorageService,
    link: &ReviewTaskLink,
    dir: &std::path::Path,
) -> Result<TaskFingerprint, AppError> {
    let (ws, task_id) = storage.task_of_run(&link.task_run_id)?.ok_or_else(|| {
        AppError::Conflict("The task run of this review is gone. Review the change again.".into())
    })?;
    let task = storage.get_task(&ws, &task_id)?;
    if task.summary.id != link.task_id || task.spec_id.as_deref() != Some(link.spec_id.as_str()) {
        return Err(AppError::Conflict(
            "The task no longer links the reviewed spec. Review the change again.".into(),
        ));
    }
    let (spec, plan) = crate::specs::workflow::fresh_hashes(storage, &ws, &link.spec_id)?;
    Ok(TaskFingerprint {
        spec_revision_hash: spec,
        plan_revision_hash: plan,
        target_ref: Some(git::commit_target_ref(dir)?),
    })
}

/// Builds a read-only review prompt for the changes in a session's working
/// directory (its isolated worktree, if any) or the workspace root. A
/// session of a task with an approved linked spec gets that spec's
/// requirements instead of the free-text requirements (SC-11).
#[tauri::command]
pub async fn agent_build_review(
    app: AppHandle,
    state: State<'_, AppState>,
    source_session_id: Option<String>,
    workdir: Option<String>,
    input: ReviewRequestInput,
) -> Result<ReviewRequest, AppError> {
    let roots = agent_repo_roots(&state)?;
    // A session's workdir, or an explicit worktree (pull request review);
    // either must be a workspace repository or a registered linked worktree of one.
    let dir = match (source_session_id.as_deref(), workdir) {
        (Some(id), _) => PathBuf::from(state.agents.session_workdir(id)?),
        (None, Some(w)) => PathBuf::from(w),
        (None, None) => state.workspace.current_root()?,
    };
    tauri::async_runtime::spawn_blocking(move || {
        let root = agent_root_for(&roots, &dir)?
            .ok_or_else(|| AppError::PathEscape(dir.to_string_lossy().to_string()))?;
        // Repo policy can only add excludes; a malformed nostd.yaml is ignored here.
        let policy = std::fs::read_to_string(root.join("nostd.yaml"))
            .ok()
            .and_then(|c| crate::workspace::project_config::parse_project_config_yaml(&c).ok())
            .and_then(|cfg| cfg.review_policy);
        let excludes = merged_excludes(policy.as_ref(), input.excludes.as_deref());
        let diff = git::git_review_diff(&dir, input.scope, &excludes, input.base_ref.as_deref())?;
        if diff.files.is_empty() {
            return Err(AppError::GitError("There are no changes to review.".into()));
        }
        let linked = match (&source_session_id, input.scope) {
            (Some(sid), git::ReviewDiffScope::WorkingTree | git::ReviewDiffScope::Staged) => {
                review_task_context(&app, sid)?
            }
            _ => None,
        };
        let mut request = build_review_request_with(&diff, &input, linked.as_ref().map(|l| &l.0));
        request.tree_id = git::review_tree_id(&dir, input.scope).ok();
        request.task_link = linked.map(|l| l.1);
        Ok(request)
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Review task failed: {e}")))?
}

/// Per-file +/- counts of a session's uncommitted changes (the same change
/// set "Review changes" and "Approve & commit" use), for the combined
/// workspace-task review. Read-only; the session's directory must be a
/// workspace repository or a registered worktree of one.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDiffStat {
    pub branch: Option<String>,
    pub files: Vec<git::ReviewFileStat>,
}

#[tauri::command]
pub async fn agent_review_diffstat(
    state: State<'_, AppState>,
    source_session_id: String,
) -> Result<ReviewDiffStat, AppError> {
    let roots = agent_repo_roots(&state)?;
    let dir = PathBuf::from(state.agents.session_workdir(&source_session_id)?);
    tauri::async_runtime::spawn_blocking(move || {
        let root = agent_root_for(&roots, &dir)?
            .ok_or_else(|| AppError::PathEscape(dir.to_string_lossy().to_string()))?;
        let policy = std::fs::read_to_string(root.join("nostd.yaml"))
            .ok()
            .and_then(|c| crate::workspace::project_config::parse_project_config_yaml(&c).ok())
            .and_then(|cfg| cfg.review_policy);
        let excludes = merged_excludes(policy.as_ref(), None);
        let diff = git::git_review_diff(&dir, git::ReviewDiffScope::WorkingTree, &excludes, None)?;
        Ok(ReviewDiffStat {
            branch: diff.branch,
            files: git::diff_file_stats(&diff.diff),
        })
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Diffstat task failed: {e}")))?
}

/// The current change-set fingerprint of a session's directory, the same
/// value a review records as `treeId`. The UI compares the two to show a
/// review as outdated once files change. Read-only (uses a temporary index).
#[tauri::command]
pub async fn agent_review_tree_id(
    state: State<'_, AppState>,
    source_session_id: String,
    scope: git::ReviewDiffScope,
) -> Result<String, AppError> {
    let roots = agent_repo_roots(&state)?;
    let dir = PathBuf::from(state.agents.session_workdir(&source_session_id)?);
    tauri::async_runtime::spawn_blocking(move || {
        if agent_root_for(&roots, &dir)?.is_none() {
            return Err(AppError::PathEscape(dir.to_string_lossy().to_string()));
        }
        git::review_tree_id(&dir, scope)
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Fingerprint task failed: {e}")))?
}

/// Commits the reviewed changes after the user clicks "Approve & commit".
/// Never called automatically; refuses if the files changed since the review.
/// Also requires the recorded, unused approval of that review (SC-03): it is
/// claimed before the commit, kept on success and released on failure.
#[tauri::command]
pub async fn agent_review_commit(
    app: AppHandle,
    state: State<'_, AppState>,
    source_session_id: Option<String>,
    scope: git::ReviewDiffScope,
    approved_tree: String,
    message: String,
    review_run_id: String,
) -> Result<git::ReviewCommitResult, AppError> {
    let roots = agent_repo_roots(&state)?;
    let dir = match source_session_id.as_deref() {
        Some(id) => PathBuf::from(state.agents.session_workdir(id)?),
        None => state.workspace.current_root()?,
    };
    tauri::async_runtime::spawn_blocking(move || {
        if agent_root_for(&roots, &dir)?.is_none() {
            return Err(AppError::PathEscape(dir.to_string_lossy().to_string()));
        }
        let st = app.state::<AppState>();
        let link = st
            .storage
            .get_review_run(&review_run_id)?
            .and_then(|r| r.run.task_link);
        // Task-linked approvals: spec, plan and target branch are read again
        // right before the git write (SC-11).
        let current = || match &link {
            Some(l) => task_fingerprint(&st.storage, l, &dir),
            None => Err(AppError::Conflict(
                "This approval belongs to a task, but the review has no task link".into(),
            )),
        };
        let res = st.storage.commit_approved_review_checked(
            &dir,
            &ApprovalClaim {
                run_id: &review_run_id,
                source_session_id: source_session_id.as_deref().unwrap_or_default(),
                scope,
                approved_tree: &approved_tree,
            },
            &message,
            &current,
        )?;
        // SC-16: the commit of a task-linked review is linked to the task.
        // The commit already happened; a failure here is only logged.
        if let Err(e) = st.storage.record_review_task_link(
            &review_run_id,
            &res.sha,
            crate::storage::TaskLinkKind::Commit,
            &res.sha,
        ) {
            eprintln!("nostd: task commit link not recorded: {}", e.code());
        }
        Ok(res)
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Commit task failed: {e}")))?
}

/// Pushes an approved, committed review and opens a pull request. Only from
/// the user's "Push & open PR" click; never forced, never automatic.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn agent_review_publish(
    app: AppHandle,
    state: State<'_, AppState>,
    source_session_id: Option<String>,
    approved_sha: String,
    base: String,
    title: String,
    body: String,
    draft: bool,
    review_run_id: Option<String>,
) -> Result<git::ReviewPublishResult, AppError> {
    let roots = agent_repo_roots(&state)?;
    let dir = match source_session_id.as_deref() {
        Some(id) => PathBuf::from(state.agents.session_workdir(id)?),
        None => state.workspace.current_root()?,
    };
    tauri::async_runtime::spawn_blocking(move || {
        if agent_root_for(&roots, &dir)?.is_none() {
            return Err(AppError::PathEscape(dir.to_string_lossy().to_string()));
        }
        let res = git::publish_approved_commit(&dir, &approved_sha, &base, &title, &body, draft)?;
        // SC-16: link the opened PR to the task of a task-linked review,
        // from the URL `gh` returned (never from the renderer).
        if let Some(run_id) = review_run_id.as_deref() {
            record_publish_link(
                &app.state::<AppState>().storage,
                run_id,
                &approved_sha,
                &res.url,
            );
        }
        Ok(res)
    })
    .await
    .map_err(|e| AppError::AgentError(format!("Publish task failed: {e}")))?
}

/// Records the PR (and, again, the approved commit) of a published review
/// against its task. Publishing already happened: failures are logged.
fn record_publish_link(storage: &StorageService, review_run_id: &str, sha: &str, url: &str) {
    use crate::storage::TaskLinkKind;
    if url.is_empty() {
        return;
    }
    for (kind, value) in [
        (TaskLinkKind::PullRequest, url),
        (TaskLinkKind::Commit, sha),
    ] {
        // Refused unless the review's consumed approval committed `sha`.
        if let Err(e) = storage.record_review_task_link(review_run_id, sha, kind, value) {
            eprintln!(
                "nostd: task {} link not recorded: {}",
                kind.as_str(),
                e.code()
            );
        }
    }
}

/// Task links (SC-16) of pull requests shown in Ops, by URL.
#[tauri::command]
pub async fn task_links_for_pulls(
    app: AppHandle,
    workspace_id: String,
    urls: Vec<String>,
) -> Result<Vec<crate::storage::TaskLink>, AppError> {
    on_blocking_thread(app, move |state| {
        validate_id_arg("workspace", &workspace_id)?;
        state.storage.task_links_for_urls(&workspace_id, &urls)
    })
    .await
}

/// Every link of one task (SC-16).
#[tauri::command]
pub async fn task_links_list(
    app: AppHandle,
    workspace_id: String,
    task_id: String,
) -> Result<Vec<crate::storage::TaskLink>, AppError> {
    on_blocking_thread(app, move |state| {
        validate_id_arg("workspace", &workspace_id)?;
        validate_id_arg("task", &task_id)?;
        state.storage.task_links(&workspace_id, &task_id)
    })
    .await
}

/// "Record CI result" (SC-16): reads the Actions runs of the linked PR's
/// approved commit through the read-only `gh` transport and stores one
/// `ci` evidence row. Only from the user's click.
#[tauri::command]
pub async fn task_link_record_ci(
    state: State<'_, AppState>,
    app: AppHandle,
    workspace_id: String,
    task_id: String,
    pull_url: String,
) -> Result<crate::specs::ci_evidence::CiRecordResult, AppError> {
    validate_id_arg("workspace", &workspace_id)?;
    validate_id_arg("task", &task_id)?;
    crate::storage::validate_github_url(&pull_url)?;
    let tracker = Arc::clone(&state.github_tracker);
    run_github_blocking(move || {
        let client = GitHubClient::new(GhCliReadOnlyTransport::new(tracker));
        crate::specs::ci_evidence::record_ci_result(
            &app.state::<AppState>().storage,
            &client,
            &workspace_id,
            &task_id,
            &pull_url,
        )
    })
    .await
}

fn validate_id_arg(kind: &str, id: &str) -> Result<(), AppError> {
    if id.is_empty() || id.len() > 128 || id.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(AppError::InvalidInput(format!("Invalid {kind} id")));
    }
    Ok(())
}

/// Saves (inserts or updates) one review run document (SC-03).
#[tauri::command]
pub async fn review_run_save(
    app: AppHandle,
    run: serde_json::Value,
    task_run_id: Option<String>,
) -> Result<ReviewRunRecord, AppError> {
    on_blocking_thread(app, move |state| {
        // Rust decides the task link (SC-11); the renderer's is ignored.
        let link = review_doc_task_link(&state.storage, &run)?;
        state
            .storage
            .save_review_run_linked(run, task_run_id.as_deref(), link)
    })
    .await
}

/// Newest review runs first, optionally for one session or working folder.
#[tauri::command]
pub async fn review_run_list(
    app: AppHandle,
    source_session_id: Option<String>,
    workdir: Option<String>,
    limit: Option<u32>,
) -> Result<Vec<ReviewRunRecord>, AppError> {
    on_blocking_thread(app, move |state| {
        state
            .storage
            .list_review_runs(source_session_id.as_deref(), workdir.as_deref(), limit)
    })
    .await
}

#[tauri::command]
pub fn review_run_delete(state: State<'_, AppState>, run_id: String) -> Result<(), AppError> {
    state.storage.delete_review_run(&run_id)
}

#[tauri::command]
pub fn review_finding_set_status(
    state: State<'_, AppState>,
    run_id: String,
    finding_id: String,
    status: FindingStatus,
    reason: Option<String>,
) -> Result<ReviewFindingRow, AppError> {
    state
        .storage
        .set_review_finding_status(&run_id, &finding_id, status, reason.as_deref())
}

/// Records the user's approval (or rejection) of a review's exact tree; an
/// approval is consumed by the commit it allows. A task-linked review's
/// approval also binds the spec / plan revisions and target branch (SC-11).
#[tauri::command]
pub async fn review_approval_record(
    app: AppHandle,
    run_id: String,
    tree_id: String,
    decision: ApprovalDecision,
) -> Result<ReviewApprovalRow, AppError> {
    on_blocking_thread(app, move |state| {
        let rec = state.storage.get_review_run(&run_id)?;
        let fp = match rec {
            Some(r) if decision == ApprovalDecision::Approved => {
                // Recomputed from the session now; the stored link is the
                // one Rust recorded on the first save.
                let doc = serde_json::to_value(&r.run)
                    .map_err(|e| AppError::StorageError(e.to_string()))?;
                let fresh = review_doc_task_link(&state.storage, &doc)?;
                match (r.run.task_link, fresh) {
                    (Some(link), _) => {
                        let dir = PathBuf::from(state.agents.session_workdir(&r.run.source_session_id)?);
                        Some(task_fingerprint(&state.storage, &link, &dir)?)
                    }
                    (None, Some(_)) => {
                        return Err(AppError::Conflict(
                            "This session now belongs to a task with an approved spec. Review the change again."
                                .into(),
                        ))
                    }
                    (None, None) => None,
                }
            }
            _ => None,
        };
        state
            .storage
            .record_review_approval_bound(&run_id, &tree_id, decision, fp.as_ref())
    })
    .await
}

/// One-time import of the legacy localStorage review runs.
#[tauri::command]
pub async fn review_import_legacy(
    app: AppHandle,
    runs: Vec<serde_json::Value>,
) -> Result<LegacyImportCounts, AppError> {
    on_blocking_thread(app, move |state| {
        state.storage.import_legacy_review_runs(runs)
    })
    .await
}

/// `requirement_ids`: the ids a task-linked reviewer was given (SC-11);
/// omitted for every other review (plain parse).
#[tauri::command]
pub fn agent_parse_review(
    agent_output: String,
    requirement_ids: Option<Vec<String>>,
) -> ReviewReport {
    parse_review_report_with(&agent_output, requirement_ids.as_deref())
}

#[tauri::command]
pub fn runtime_get_budget_snapshot(state: State<'_, AppState>) -> RuntimeBudgetSnapshot {
    collect_runtime_budget(
        state.pty.active_session_count(),
        state.agents.active_session_count(),
    )
}

#[tauri::command]
pub fn runtime_list_lsp_servers() -> Vec<LspServerStatus> {
    discover_lsp_servers()
}

#[tauri::command]
pub fn runtime_validate_preview_url(url: String) -> Result<String, AppError> {
    validate_local_preview_url(&url)
}

#[tauri::command]
pub fn remote_check_reconnect_conflict(
    server_id: String,
    remote_path: String,
    base_hash: String,
    latest_remote_content: String,
    local_draft_dirty: bool,
) -> RemoteReconnectCheck {
    check_remote_reconnect_conflict(
        &server_id,
        &remote_path,
        &base_hash,
        &latest_remote_content,
        local_draft_dirty,
    )
}

#[tauri::command]
pub fn lsp_start_server(
    state: State<'_, AppState>,
    server_id: String,
) -> Result<LspSessionInfo, AppError> {
    let root = state.workspace.current_root()?;
    state.lsp.start_server(&server_id, &root)
}

#[tauri::command]
pub fn lsp_stop_server(state: State<'_, AppState>, server_id: String) -> Result<(), AppError> {
    state.lsp.stop_server(&server_id)
}

#[tauri::command]
pub fn lsp_notify_document(
    state: State<'_, AppState>,
    server_id: String,
    relative_path: String,
    language_id: String,
    version: i64,
    text: String,
    is_open: bool,
) -> Result<(), AppError> {
    state.lsp.notify_document(
        &server_id,
        &relative_path,
        &language_id,
        version,
        &text,
        is_open,
    )
}

#[tauri::command]
pub fn lsp_get_diagnostics(
    state: State<'_, AppState>,
    server_id: String,
    relative_path: String,
) -> Result<Vec<LspDiagnostic>, AppError> {
    state.lsp.get_diagnostics(&server_id, &relative_path)
}

#[tauri::command]
pub async fn lsp_request_completions(
    state: State<'_, AppState>,
    server_id: String,
    relative_path: String,
    line: u32,
    character: u32,
) -> Result<Vec<crate::runtime::lsp::LspCompletionItem>, AppError> {
    let lsp = Arc::clone(&state.lsp);
    tauri::async_runtime::spawn_blocking(move || {
        lsp.request_completions(&server_id, &relative_path, line, character)
    })
    .await
    .map_err(|e| AppError::Io(format!("LSP completion task failed: {e}")))?
}

#[tauri::command]
pub async fn lsp_request_hover(
    state: State<'_, AppState>,
    server_id: String,
    relative_path: String,
    line: u32,
    character: u32,
) -> Result<Option<crate::runtime::lsp::LspHoverResult>, AppError> {
    let lsp = Arc::clone(&state.lsp);
    tauri::async_runtime::spawn_blocking(move || {
        lsp.request_hover(&server_id, &relative_path, line, character)
    })
    .await
    .map_err(|e| AppError::Io(format!("LSP hover task failed: {e}")))?
}

#[tauri::command]
pub fn lsp_list_active(state: State<'_, AppState>) -> Vec<LspSessionInfo> {
    state.lsp.list_active()
}

#[tauri::command]
pub fn extensions_list(state: State<'_, AppState>) -> Result<Vec<ExtensionRecord>, AppError> {
    let root = state.workspace.current_root()?;
    let enabled = state
        .enabled_extensions
        .lock()
        .map_err(|_| AppError::Io("Extensions lock poisoned".into()))?
        .clone();
    discover_extensions(&root, &enabled)
}

#[tauri::command]
pub fn extensions_set_enabled(
    state: State<'_, AppState>,
    extension_id: String,
    enabled: bool,
) -> Result<Vec<ExtensionRecord>, AppError> {
    let root = state.workspace.current_root()?;
    {
        let mut guard = state
            .enabled_extensions
            .lock()
            .map_err(|_| AppError::Io("Extensions lock poisoned".into()))?;
        if enabled {
            if !guard.iter().any(|id| id == &extension_id) {
                guard.push(extension_id);
            }
        } else {
            guard.retain(|id| id != &extension_id);
        }
    }
    let current = state
        .enabled_extensions
        .lock()
        .map_err(|_| AppError::Io("Extensions lock poisoned".into()))?
        .clone();
    discover_extensions(&root, &current)
}

#[cfg(test)]
mod url_tests {
    use super::{validate_external_web_url, validate_github_web_url};

    #[test]
    fn github_web_url_validation_is_strict() {
        assert!(validate_github_web_url("https://github.com/rockyru/nostd/pull/23").is_ok());
        assert!(validate_github_web_url("http://github.com/rockyru/nostd").is_err());
        assert!(validate_github_web_url("https://github.com.evil.io/x").is_err());
        assert!(validate_github_web_url("https://example.com/").is_err());
        assert!(validate_github_web_url("https://github.com/a b").is_err());
        assert!(validate_github_web_url("-a https://github.com/").is_err());

        assert!(validate_external_web_url("https://example.com/a?b=1#c").is_ok());
        assert!(validate_external_web_url("http://localhost:5173/").is_ok());
        assert!(validate_external_web_url("https://xn--bcher-kva.example/%C3%A9").is_ok());
        assert!(validate_external_web_url("file:///etc/passwd").is_err());
        assert!(validate_external_web_url("javascript:alert(1)").is_err());
        assert!(validate_external_web_url("https://").is_err());
        assert!(validate_external_web_url("https:///path").is_err());
        assert!(validate_external_web_url("https://a b.com/").is_err());
        assert!(validate_external_web_url("https://example.com/\"x").is_err());
        assert!(validate_external_web_url("-a https://example.com/").is_err());
        let long = format!("https://e.com/{}", "a".repeat(2050));
        assert!(validate_external_web_url(&long).is_err());
    }
}

#[cfg(test)]
mod agent_root_tests {
    use super::{agent_root_for, agent_working_dir_in};
    use std::path::Path;
    use std::process::Command;
    use tempfile::tempdir;

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "-c",
                "user.name=nostd-test",
                "-c",
                "user.email=test@nostd.local",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn new_repo() -> tempfile::TempDir {
        let d = tempdir().expect("tempdir");
        run_git(d.path(), &["init", "-q"]);
        run_git(d.path(), &["commit", "-q", "--allow-empty", "-m", "init"]);
        d
    }

    #[test]
    fn agent_dirs_resolve_to_their_own_workspace_repository_only() {
        let api = new_repo();
        let web = new_repo();
        let api_root = std::fs::canonicalize(api.path()).unwrap();
        let web_root = std::fs::canonicalize(web.path()).unwrap();
        let roots = vec![api_root.clone(), web_root.clone()];

        // A session in the second repository resolves to that repository.
        assert_eq!(
            agent_root_for(&roots, &web_root).unwrap(),
            Some(web_root.clone())
        );

        // So does its isolated worktree.
        let wt_parent = tempdir().unwrap();
        let wt = wt_parent.path().join("wt");
        run_git(
            &web_root,
            &["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()],
        );
        assert_eq!(agent_root_for(&roots, &wt).unwrap(), Some(web_root));

        // A folder outside every repository is refused, as is a worktree of a
        // repository that is not in the allowed set.
        let stray = tempdir().unwrap();
        assert_eq!(agent_root_for(&roots, stray.path()).unwrap(), None);
        assert_eq!(agent_root_for(&[api_root], &wt).unwrap(), None);
    }

    #[test]
    fn agent_files_are_read_only_from_allowed_session_folders() {
        let web = new_repo();
        let web_root = std::fs::canonicalize(web.path()).unwrap();
        let plain = tempdir().unwrap(); // a non-Git open folder
        let plain_root = std::fs::canonicalize(plain.path()).unwrap();
        let roots = vec![plain_root.clone(), web_root.clone()];

        let wt_parent = tempdir().unwrap();
        let wt = wt_parent.path().join("wt");
        run_git(
            &web_root,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "wt-files",
                wt.to_str().unwrap(),
            ],
        );
        std::fs::write(wt.join("notes.md"), "# from the agent").unwrap();
        std::fs::write(wt.join("chart.png"), b"\x89PNG\r\n\x1a\n").unwrap();

        // The session's worktree and the non-Git root are both accepted.
        let dir = agent_working_dir_in(&roots, wt.to_str().unwrap()).unwrap();
        assert_eq!(dir, std::fs::canonicalize(&wt).unwrap());
        assert!(agent_working_dir_in(&roots, plain_root.to_str().unwrap()).is_ok());
        let text = crate::workspace::read_text_file_in(&dir, "notes.md").unwrap();
        assert_eq!(text.content, "# from the agent");
        let media = crate::workspace::read_media_file_in(&dir, "chart.png").unwrap();
        assert_eq!(media.mime_type, "image/png");

        // A subfolder or an unrelated folder is not a session folder, and
        // traversal out of the worktree is refused.
        std::fs::create_dir(wt.join("sub")).unwrap();
        assert!(agent_working_dir_in(&roots, wt.join("sub").to_str().unwrap()).is_err());
        let stray = tempdir().unwrap();
        assert!(agent_working_dir_in(&roots, stray.path().to_str().unwrap()).is_err());
        assert!(crate::workspace::read_text_file_in(&dir, "../outside.md").is_err());
    }
}

#[cfg(test)]
mod repo_slug_tests {
    use super::{pick_repo_slug, GitHubRepoSlug, RepositoryBinding};

    fn slug(o: &str, r: &str) -> GitHubRepoSlug {
        GitHubRepoSlug {
            owner: o.into(),
            repo: r.into(),
        }
    }

    #[test]
    fn saved_binding_wins_over_remote_and_missing_remote_is_none() {
        let binding = RepositoryBinding {
            workspace_id: "w".into(),
            owner: "acme".into(),
            repo: "api".into(),
            source: "manual".into(),
            updated_at_ms: 1,
        };
        assert_eq!(
            pick_repo_slug(Some(binding), Some(slug("x", "y"))),
            (Some(slug("acme", "api")), Some("binding".into()))
        );
        assert_eq!(
            pick_repo_slug(None, Some(slug("acme", "web"))),
            (Some(slug("acme", "web")), Some("remote".into()))
        );
        assert_eq!(pick_repo_slug(None, None), (None, None));
    }
}
