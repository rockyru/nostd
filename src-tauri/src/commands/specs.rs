//! Specification IPC (SC-04). Ids only; the home repository is resolved
//! through `workspace::scope::resolve_scope` inside `crate::specs`. All
//! commands touch the filesystem and run on a blocking thread.

use std::collections::BTreeMap;

use tauri::{AppHandle, Manager};

use crate::commands::AppState;
use crate::error::AppError;
use crate::specs::files::SpecFileKind;
use crate::specs::{self, speckit, speckit_actions, workflow, SpecDetail, SpecExport};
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

/// Preview of an optional Spec Kit CLI action (SC-13): exact argv, the
/// resolved binary, affected paths and their dirty state. Runs nothing.
#[tauri::command]
pub async fn speckit_action_preview(
    app: AppHandle,
    workspace_id: String,
    repo_id: String,
    action: speckit_actions::SpeckitAction,
) -> Result<speckit_actions::ActionPreview, AppError> {
    blocking(app, move |s| {
        speckit_actions::preview(&s.storage, &workspace_id, &repo_id, action)
    })
    .await
}

/// Runs a previewed Spec Kit action (re-validated; single use). Cancel
/// with `speckit_action_cancel(preview_id)`.
#[tauri::command]
pub async fn speckit_action_run(
    app: AppHandle,
    workspace_id: String,
    preview_id: String,
    acknowledge_ignored: Option<bool>,
) -> Result<speckit_actions::ActionResult, AppError> {
    blocking(app, move |_s| {
        let flag = validation::register_op(&preview_id);
        let res = speckit_actions::run(
            &workspace_id,
            &preview_id,
            acknowledge_ignored.unwrap_or(false),
            &crate::platform::resolve_specify_binary,
            speckit_actions::RUN_TIMEOUT,
            &flag,
        );
        validation::finish_op(&preview_id);
        res
    })
    .await
}

/// `true` if the action was still running.
#[tauri::command]
pub fn speckit_action_cancel(preview_id: String) -> bool {
    validation::cancel_op(&preview_id)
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

// ---------------------------------------------------------------------------
// SC-10: validation commands, evidence, waivers and coverage.

use crate::specs::traceability::{self, TraceabilityView};
use crate::specs::validation::{self, RepoValidation, ValidationRunRequest, ValidationRunResult};
use crate::storage::{EvidenceResult, EvidenceRow, WaiverKind, WaiverRow};
use crate::workspace::scope::{self as repo_scope, RepoScope};

/// Declared validation commands of a workspace repository (read-only; the
/// file is parsed as untrusted and nothing runs).
#[tauri::command]
pub async fn validation_commands(
    app: AppHandle,
    workspace_id: String,
    repo_id: String,
) -> Result<RepoValidation, AppError> {
    blocking(app, move |s| {
        let resolved = repo_scope::resolve_scope(
            &s.storage,
            &RepoScope {
                workspace_id,
                repo_ids: vec![repo_id.clone()],
                ..Default::default()
            },
        )?;
        let root = &resolved.repos[0].canonical_root;
        Ok(validation::repo_validation(&repo_id, root))
    })
    .await
}

/// Runs one declared command after an explicit user click and records the
/// result as evidence for the chosen ACs. `run_id` runs it in that task
/// run's session worktree (it must belong to the repository).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn validation_run(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    repo_id: String,
    command_id: String,
    expected_argv: Vec<String>,
    criterion_keys: Vec<String>,
    task_id: Option<String>,
    run_id: Option<String>,
    op_id: String,
) -> Result<ValidationRunResult, AppError> {
    if op_id.is_empty()
        || op_id.len() > 64
        || !op_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(AppError::InvalidInput("Invalid operation id".into()));
    }
    blocking(app, move |s| {
        let mut workdir = None;
        if let Some(run) = &run_id {
            let task = task_id
                .as_deref()
                .ok_or_else(|| AppError::InvalidInput("A run needs its task".into()))?;
            let t = s.storage.get_task(&workspace_id, task)?;
            let r = t
                .runs
                .iter()
                .find(|r| &r.id == run)
                .ok_or_else(|| AppError::NotFound(format!("Run {run}")))?;
            if r.repo_id != repo_id {
                return Err(AppError::InvalidInput(
                    "The run belongs to another repository".into(),
                ));
            }
            let sid = r.session_id.as_deref().ok_or_else(|| {
                AppError::InvalidInput("The run has no session; run in the repository root".into())
            })?;
            let dir = std::path::PathBuf::from(s.agents.session_workdir(sid)?);
            let resolved = repo_scope::resolve_scope(
                &s.storage,
                &RepoScope {
                    workspace_id: workspace_id.clone(),
                    repo_ids: vec![repo_id.clone()],
                    ..Default::default()
                },
            )?;
            let (repo, found) = resolved
                .repo_for_dir(&dir)?
                .ok_or_else(|| AppError::PathEscape("session directory".into()))?;
            if repo.id != repo_id {
                return Err(AppError::PathEscape("session directory".into()));
            }
            if found != repo.canonical_root {
                workdir = Some(found);
            }
        }
        let flag = validation::register_op(&op_id);
        let res = validation::run_validation(
            &s.storage,
            &ValidationRunRequest {
                workspace_id,
                spec_id,
                repo_id,
                command_id,
                expected_argv,
                criterion_keys,
                task_id,
                run_id,
            },
            workdir,
            &flag,
        );
        validation::finish_op(&op_id);
        res
    })
    .await
}

/// `true` if the validation run was still going.
#[tauri::command]
pub fn validation_cancel(op_id: String) -> bool {
    validation::cancel_op(&op_id)
}

#[tauri::command]
pub async fn traceability_get(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
) -> Result<TraceabilityView, AppError> {
    blocking(app, move |s| {
        traceability::traceability_get(&s.storage, &workspace_id, &spec_id)
    })
    .await
}

/// Manual evidence (a note is required; labelled "Manual").
#[tauri::command]
pub async fn evidence_add_manual(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    repo_id: String,
    criterion_keys: Vec<String>,
    result: EvidenceResult,
    note: String,
) -> Result<Vec<EvidenceRow>, AppError> {
    blocking(app, move |s| {
        traceability::add_manual_evidence(
            &s.storage,
            &workspace_id,
            &spec_id,
            &repo_id,
            &criterion_keys,
            result,
            &note,
        )
    })
    .await
}

/// Links an unlinked passing row to ACs after the run.
#[tauri::command]
pub async fn evidence_link(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    evidence_id: String,
    criterion_keys: Vec<String>,
) -> Result<Vec<EvidenceRow>, AppError> {
    blocking(app, move |s| {
        traceability::link_evidence(
            &s.storage,
            &workspace_id,
            &spec_id,
            &evidence_id,
            &criterion_keys,
        )
    })
    .await
}

/// Waives (or marks not applicable) one requirement or AC for the current
/// spec.md; a reason is required. Shown separately; never a pass.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn evidence_waive(
    app: AppHandle,
    workspace_id: String,
    spec_id: String,
    requirement_key: Option<String>,
    criterion_key: Option<String>,
    kind: Option<WaiverKind>,
    reason: String,
) -> Result<WaiverRow, AppError> {
    blocking(app, move |s| {
        traceability::waive(
            &s.storage,
            &workspace_id,
            &spec_id,
            requirement_key.as_deref(),
            criterion_key.as_deref(),
            kind.unwrap_or(WaiverKind::Waived),
            &reason,
        )
    })
    .await
}

// ---------------------------------------------------------------------------
// SC-11: drift propagation.

use crate::specs::drift::{self, DriftItem, DriftTarget};

/// Stale dependencies of a spec or a task (exactly one id), computed from
/// hashes now. Read-only apart from SC-06's usual re-index of native specs.
#[tauri::command]
pub async fn drift_get(
    app: AppHandle,
    workspace_id: String,
    spec_id: Option<String>,
    task_id: Option<String>,
) -> Result<Vec<DriftItem>, AppError> {
    let target = match (spec_id, task_id) {
        (Some(s), None) => DriftTarget::Spec(s),
        (None, Some(t)) => DriftTarget::Task(t),
        _ => {
            return Err(AppError::InvalidInput(
                "Ask for the drift of one spec or one task".into(),
            ))
        }
    };
    blocking(app, move |s| {
        drift::drift_get(&s.storage, &workspace_id, &target)
    })
    .await
}
