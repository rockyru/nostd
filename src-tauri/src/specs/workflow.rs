//! Approvals and workflow gates over spec files (SC-06).
//!
//! Every approval and every gate check re-reads the files on disk first
//! (never trusting the index alone): native specs are re-indexed under the
//! spec lock, Spec Kit imports are re-hashed read-only. The approval itself
//! is bound to the hash read. Nothing here writes user Markdown; native
//! approvals only rewrite nostd's own `manifest.json`.

use serde::Serialize;

use super::files::{self, SpecFileKind};
use super::{
    ensure_native, get_spec, index_folder_locked, resolve_home, spec_lock, speckit, write_manifest,
    SpecDetail,
};
use crate::error::AppError;
use crate::storage::{
    evaluate_gates, unmet_lines, ApprovalTargetKind, Plan, SpecSourceKind, SpecState, SpecSummary,
    StorageService, TaskDetail, TaskGates, WorkflowMode,
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PlanView {
    pub spec_id: String,
    /// Current revision (`None` until plan.md exists).
    pub current: Option<Plan>,
    /// Newest first.
    pub revisions: Vec<Plan>,
    /// plan.md as read now (`None` when missing).
    pub content: Option<String>,
    pub hash: Option<String>,
}

/// Why the spec's last approval no longer applies (drift), if it does not.
pub(crate) fn spec_stale_reason(
    storage: &StorageService,
    summary: &SpecSummary,
) -> Result<Option<String>, AppError> {
    if summary.state == SpecState::Approved {
        return Ok(None);
    }
    let last = storage
        .spec_approvals(&summary.id)?
        .into_iter()
        .find(|a| a.target_kind == ApprovalTargetKind::Spec);
    Ok(last.and_then(|a| a.superseded_reason))
}

fn file_hash(d: &SpecDetail, kind: SpecFileKind) -> Option<String> {
    d.files
        .iter()
        .find(|f| f.file == kind)
        .map(|f| f.hash.clone())
}

/// spec.md / plan.md hashes as on disk now (re-indexing native specs).
pub(crate) fn fresh_hashes(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
) -> Result<(Option<String>, Option<String>), AppError> {
    let d = get_spec(storage, workspace_id, spec_id)?;
    if d.summary.source_kind == SpecSourceKind::Speckit {
        return match speckit::disk_hashes(storage, workspace_id, &d.summary) {
            Ok(h) => Ok(h),
            Err(_) => Ok((None, None)),
        };
    }
    Ok((
        file_hash(&d, SpecFileKind::Spec),
        file_hash(&d, SpecFileKind::Plan),
    ))
}

/// Approves a spec bound to the spec.md hash on disk, which must equal
/// `expected_hash` (what the UI loaded).
pub fn approve_spec(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    expected_hash: &str,
    note: Option<&str>,
) -> Result<SpecDetail, AppError> {
    let summary = storage.spec_summary(workspace_id, spec_id)?;
    if summary.source_kind == SpecSourceKind::Speckit {
        // Read-only: hash the external file; nothing is written.
        let (disk, _) = speckit::disk_hashes(storage, workspace_id, &summary)?;
        storage.approve_spec(workspace_id, spec_id, expected_hash, disk.as_deref(), note)?;
        return get_spec(storage, workspace_id, spec_id);
    }
    let home = resolve_home(storage, workspace_id, &summary.home_repo_id)?;
    {
        let lock = spec_lock(&home.root, &summary.rel_dir);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let name = files::name_of_rel_dir(&summary.rel_dir)?.to_string();
        let read = index_folder_locked(
            storage,
            workspace_id,
            &summary.home_repo_id,
            &home.root,
            &name,
            "Changed on disk",
        )?
        .ok_or_else(|| AppError::NotFound(summary.rel_dir.clone()))?;
        let disk = read
            .files
            .iter()
            .find(|f| f.file == SpecFileKind::Spec)
            .map(|f| f.hash.clone());
        storage.approve_spec(workspace_id, spec_id, expected_hash, disk.as_deref(), note)?;
        let fresh = storage.spec_summary(workspace_id, spec_id)?;
        if let Err(e) = write_manifest(storage, &fresh, &home) {
            eprintln!("nostd: manifest update failed: {e}");
        }
    }
    get_spec(storage, workspace_id, spec_id)
}

/// Approves the spec's current plan revision bound to the plan.md hash on
/// disk (= `expected_hash`) and the approved spec.md hash.
pub fn approve_plan(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    expected_hash: &str,
    note: Option<&str>,
) -> Result<SpecDetail, AppError> {
    let summary = storage.spec_summary(workspace_id, spec_id)?;
    if summary.source_kind == SpecSourceKind::Speckit {
        // Bring the plan rows up to date with the files first.
        get_spec(storage, workspace_id, spec_id)?;
        let (spec, plan) = speckit::disk_hashes(storage, workspace_id, &summary)?;
        storage.approve_plan(
            workspace_id,
            spec_id,
            expected_hash,
            spec.as_deref(),
            plan.as_deref(),
            note,
        )?;
        return get_spec(storage, workspace_id, spec_id);
    }
    ensure_native(&summary)?;
    let home = resolve_home(storage, workspace_id, &summary.home_repo_id)?;
    {
        let lock = spec_lock(&home.root, &summary.rel_dir);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let name = files::name_of_rel_dir(&summary.rel_dir)?.to_string();
        let read = index_folder_locked(
            storage,
            workspace_id,
            &summary.home_repo_id,
            &home.root,
            &name,
            "Changed on disk",
        )?
        .ok_or_else(|| AppError::NotFound(summary.rel_dir.clone()))?;
        let hash = |k: SpecFileKind| {
            read.files
                .iter()
                .find(|f| f.file == k)
                .map(|f| f.hash.clone())
        };
        storage.approve_plan(
            workspace_id,
            spec_id,
            expected_hash,
            hash(SpecFileKind::Spec).as_deref(),
            hash(SpecFileKind::Plan).as_deref(),
            note,
        )?;
    }
    get_spec(storage, workspace_id, spec_id)
}

/// The spec's plan: current revision, history and plan.md as read now.
pub fn plan_get(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
) -> Result<PlanView, AppError> {
    let d = get_spec(storage, workspace_id, spec_id)?;
    let file = d.files.iter().find(|f| f.file == SpecFileKind::Plan);
    Ok(PlanView {
        spec_id: d.summary.id.clone(),
        current: storage.current_plan(spec_id)?,
        revisions: storage.plan_revisions(spec_id)?,
        content: file.map(|f| f.content.clone()),
        hash: file.map(|f| f.hash.clone()),
    })
}

/// Gates of a task's workflow mode, evaluated against the files on disk.
/// Direct mode has no gate and touches no file.
///
/// Plan gate: always the *latest* plan revision of the relevant spec (the
/// linked spec, or for plan_first the spec of the linked `plan_id`). A
/// task's `plan_id` names the plan, not a frozen revision, so any plan.md
/// edit leaves the gate unmet until that newest revision is approved for
/// the current spec.md and plan.md hashes.
pub fn task_gates(storage: &StorageService, task: &TaskDetail) -> Result<TaskGates, AppError> {
    let ws = &task.summary.workspace_id;
    let mode = WorkflowMode::parse(&task.summary.workflow_mode);
    if mode == WorkflowMode::Direct {
        return Ok(TaskGates {
            mode,
            gates: Vec::new(),
        });
    }
    let spec_id = match mode {
        WorkflowMode::PlanFirst => match &task.plan_id {
            Some(p) => storage.plan_spec_id(ws, p).ok(),
            None => None,
        },
        _ => task.spec_id.clone(),
    };
    let facts = match spec_id {
        Some(id) => match fresh_hashes(storage, ws, &id) {
            Ok((spec, plan)) => Some(storage.spec_gate_facts(&id, spec, plan)?),
            Err(AppError::NotFound(_)) => None,
            Err(e) => return Err(e),
        },
        None => None,
    };
    Ok(TaskGates {
        mode,
        gates: evaluate_gates(
            mode,
            task.plan_id.is_some(),
            task.spec_id.is_some(),
            facts.as_ref(),
        ),
    })
}

/// Fails with [`AppError::GatesUnmet`] unless every gate is met.
pub fn require_gates(storage: &StorageService, task: &TaskDetail) -> Result<(), AppError> {
    let g = task_gates(storage, task)?;
    let unmet = unmet_lines(&g.gates);
    if unmet.is_empty() {
        Ok(())
    } else {
        Err(AppError::GatesUnmet { gates: unmet })
    }
}

#[cfg(test)]
#[path = "workflow_tests.rs"]
mod tests;
