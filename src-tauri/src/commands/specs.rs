//! Specification IPC (SC-04). Ids only; the home repository is resolved
//! through `workspace::scope::resolve_scope` inside `crate::specs`. All
//! commands touch the filesystem and run on a blocking thread.

use std::collections::BTreeMap;

use tauri::{AppHandle, Manager};

use crate::commands::AppState;
use crate::error::AppError;
use crate::specs::files::SpecFileKind;
use crate::specs::{self, speckit, workflow, SpecDetail, SpecExport};
use crate::storage::{
    ApprovalRecord, ApprovalTargetKind, ClarificationStatus, SpecListFilter, SpecPage, SpecState,
    StageRun, TaskDetail, TaskGates, WorkflowMode,
};

async fn blocking<T, F>(app: AppHandle, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&AppState) -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(move || f(&app.state::<AppState>()))
        .await
        .map_err(|e| AppError::StorageError(format!("Spec worker failed: {e}")))?
}

#[tauri::command]
pub async fn spec_list(
    app: AppHandle,
    workspace_id: String,
    filter: Option<SpecListFilter>,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<SpecPage, AppError> {
    blocking(app, move |s| {
        specs::list_specs(
            &s.storage,
            &workspace_id,
            &filter.unwrap_or_default(),
            limit,
            offset,
        )
    })
    .await
}

#[tauri::command]
pub async fn spec_create(
    app: AppHandle,
    workspace_id: String,
    home_repo_id: String,
    title: String,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        specs::create_spec(&s.storage, &workspace_id, &home_repo_id, &title)
    })
    .await
}

#[tauri::command]
pub async fn spec_get(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        specs::get_spec(&s.storage, &workspace_id, &spec_id)
    })
    .await
}

#[tauri::command]
pub async fn spec_save_file(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    file: SpecFileKind,
    content: String,
    expected_hash: Option<String>,
    line_ending: Option<specs::LineEnding>,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        specs::save_spec_file(
            &s.storage,
            &workspace_id,
            &spec_id,
            file,
            &content,
            expected_hash.as_deref(),
            line_ending,
        )
    })
    .await
}

#[tauri::command]
pub async fn spec_transition(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    to: SpecState,
    expected_revision: i64,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        specs::transition_spec(&s.storage, &workspace_id, &spec_id, to, expected_revision)
    })
    .await
}

#[tauri::command]
pub async fn spec_archive(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    expected_revision: i64,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        specs::transition_spec(
            &s.storage,
            &workspace_id,
            &spec_id,
            SpecState::Archived,
            expected_revision,
        )
    })
    .await
}

#[tauri::command]
pub async fn spec_restore(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    expected_revision: i64,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        specs::transition_spec(
            &s.storage,
            &workspace_id,
            &spec_id,
            SpecState::Draft,
            expected_revision,
        )
    })
    .await
}

#[tauri::command]
pub async fn spec_set_clarification(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    key: String,
    answer: Option<String>,
    status: ClarificationStatus,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        specs::set_clarification(
            &s.storage,
            &workspace_id,
            &spec_id,
            &key,
            answer.as_deref(),
            status,
        )
    })
    .await
}

#[tauri::command]
pub async fn spec_export(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
) -> Result<SpecExport, AppError> {
    blocking(app, move |s| {
        specs::export_spec(&s.storage, &workspace_id, &spec_id)
    })
    .await
}

/// Links a task to a spec of the same workspace (`spec_id: null` unlinks).
#[tauri::command]
pub fn task_set_spec(
    state: tauri::State<'_, AppState>,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
    spec_id: Option<String>,
) -> Result<TaskDetail, AppError> {
    state.storage.set_task_spec(
        &workspace_id,
        &task_id,
        expected_revision,
        spec_id.as_deref(),
    )
}

/// Replaces the requirement keys a task addresses (SC-09); every key must
/// exist in the linked spec's current spec.md.
#[tauri::command]
pub async fn task_set_requirements(
    app: AppHandle,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
    requirement_keys: Vec<String>,
) -> Result<TaskDetail, AppError> {
    blocking(app, move |s| {
        specs::stage_context::set_task_requirements(
            &s.storage,
            &workspace_id,
            &task_id,
            expected_revision,
            &requirement_keys,
        )
    })
    .await
}

/// Read-only Spec Kit discovery of one repository (SC-05). Writes nothing.
#[tauri::command]
pub async fn speckit_discover(
    app: AppHandle,
    workspace_id: String,
    repo_id: String,
) -> Result<speckit::SpeckitDiscovery, AppError> {
    blocking(app, move |s| {
        speckit::discover(&s.storage, &workspace_id, &repo_id)
    })
    .await
}

/// What importing the chosen feature folders would index. Writes nothing.
#[tauri::command]
pub async fn speckit_import_preview(
    app: AppHandle,
    workspace_id: String,
    repo_id: String,
    feature_dirs: Vec<String>,
    patterns: Option<Vec<speckit::IdPattern>>,
) -> Result<speckit::ImportPreview, AppError> {
    blocking(app, move |s| {
        speckit::import_preview(&s.storage, &workspace_id, &repo_id, &feature_dirs, patterns)
    })
    .await
}

/// Indexes the chosen features in place (SQLite only; no repository writes).
/// `expected_hashes` (relative path -> sha256) come from the preview.
#[tauri::command]
pub async fn speckit_import(
    app: AppHandle,
    workspace_id: String,
    repo_id: String,
    feature_dirs: Vec<String>,
    expected_hashes: BTreeMap<String, String>,
    patterns: Option<Vec<speckit::IdPattern>>,
    patterns_digest: String,
) -> Result<Vec<speckit::ImportedFeature>, AppError> {
    blocking(app, move |s| {
        speckit::import(
            &s.storage,
            &workspace_id,
            &repo_id,
            &feature_dirs,
            &expected_hashes,
            patterns,
            &patterns_digest,
        )
    })
    .await
}

// Plans, approvals, workflow modes, gates and stages (SC-06).

/// Approves a spec bound to the spec.md hash on disk (= `expected_hash`).
#[tauri::command]
pub async fn spec_approve(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    expected_hash: String,
    note: Option<String>,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        workflow::approve_spec(
            &s.storage,
            &workspace_id,
            &spec_id,
            &expected_hash,
            note.as_deref(),
        )
    })
    .await
}

/// Approves the spec's current plan revision (plan.md hash = `expected_hash`).
#[tauri::command]
pub async fn plan_approve(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    expected_hash: String,
    note: Option<String>,
) -> Result<SpecDetail, AppError> {
    blocking(app, move |s| {
        workflow::approve_plan(
            &s.storage,
            &workspace_id,
            &spec_id,
            &expected_hash,
            note.as_deref(),
        )
    })
    .await
}

#[tauri::command]
pub async fn plan_get(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
) -> Result<workflow::PlanView, AppError> {
    blocking(app, move |s| {
        workflow::plan_get(&s.storage, &workspace_id, &spec_id)
    })
    .await
}

#[tauri::command]
pub fn approval_list(
    state: tauri::State<'_, AppState>,
    workspace_id: String,
    target_kind: ApprovalTargetKind,
    target_id: String,
) -> Result<Vec<ApprovalRecord>, AppError> {
    state
        .storage
        .list_approvals(&workspace_id, target_kind, &target_id)
}

/// Changes a task's workflow mode; refused while the task has active runs.
#[tauri::command]
pub fn task_set_workflow_mode(
    state: tauri::State<'_, AppState>,
    workspace_id: String,
    task_id: String,
    mode: WorkflowMode,
    expected_revision: i64,
) -> Result<TaskDetail, AppError> {
    state
        .storage
        .set_task_workflow_mode(&workspace_id, &task_id, mode, expected_revision)
}

/// Links a plan revision of the same workspace (`plan_id: null` unlinks).
#[tauri::command]
pub fn task_link_plan(
    state: tauri::State<'_, AppState>,
    workspace_id: String,
    task_id: String,
    expected_revision: i64,
    plan_id: Option<String>,
) -> Result<TaskDetail, AppError> {
    state.storage.set_task_plan(
        &workspace_id,
        &task_id,
        expected_revision,
        plan_id.as_deref(),
    )
}

/// The task's gates evaluated now against the files on disk (preview).
#[tauri::command]
pub async fn task_gates(
    app: AppHandle,
    workspace_id: String,
    task_id: String,
) -> Result<TaskGates, AppError> {
    blocking(app, move |s| {
        let task = s.storage.get_task(&workspace_id, &task_id)?;
        workflow::task_gates(&s.storage, &task)
    })
    .await
}

#[tauri::command]
pub fn task_stages(
    state: tauri::State<'_, AppState>,
    workspace_id: String,
    task_id: String,
) -> Result<Vec<StageRun>, AppError> {
    state.storage.task_stages(&workspace_id, &task_id)
}

/// The task most recently run with this agent session, if any (the
/// composer shows its workflow mode only then).
#[tauri::command]
pub fn task_for_session(
    state: tauri::State<'_, AppState>,
    session_id: String,
) -> Result<Option<TaskDetail>, AppError> {
    match state.storage.task_for_session(&session_id)? {
        Some((ws, id)) => state.storage.get_task(&ws, &id).map(Some),
        None => Ok(None),
    }
}
