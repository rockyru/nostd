//! Spec-driven multi-repository execution (SC-12): a W8 orchestration that
//! runs an SC-02 task. Each per-repository session records a task run, W8
//! status changes finish it, and the task's SC-06 gates apply before a
//! layer is released. Plain W8 orchestrations (no task) are untouched.

use crate::error::AppError;
use crate::storage::{
    Orchestration, OrchestrationRepoStatus, RunState, StorageService, TaskDetail,
    TaskRunFinishInput, TaskRunStartInput,
};

/// The task's gates (SC-06, read from disk) for a task-linked
/// orchestration; always met for a plain one.
pub fn require_orchestration_gates(
    storage: &StorageService,
    o: &Orchestration,
) -> Result<(), AppError> {
    let Some(tid) = o.task_id.as_deref() else {
        return Ok(());
    };
    let t = storage.get_task(&o.group_id, tid)?;
    crate::specs::workflow::require_gates(storage, &t)
}

/// Keeps a task-linked orchestration's task runs in step with a W8 status
/// change of `repo_id`: `running` with its session starts a task run
/// through `start` (which checks scope and gates); `done` / `failed`
/// finish the linked run when it is still active. Plain W8: nothing.
pub fn sync_orchestration_run(
    storage: &StorageService,
    o: &Orchestration,
    repo_id: &str,
    status: OrchestrationRepoStatus,
    session_id: Option<&str>,
    start: &dyn Fn(&TaskRunStartInput) -> Result<TaskDetail, AppError>,
) -> Result<(), AppError> {
    let Some(task_id) = o.task_id.as_deref() else {
        return Ok(());
    };
    let row = o
        .repos
        .iter()
        .find(|r| r.repo_id == repo_id)
        .ok_or_else(|| {
            AppError::NotFound(format!("Repository {repo_id} in orchestration {}", o.id))
        })?;
    match status {
        OrchestrationRepoStatus::Running if row.task_run_id.is_none() => {
            // `start` checks scope and gates, then starts with the revision
            // read in its own transaction (`start_task_run_latest`).
            let detail = start(&TaskRunStartInput {
                workspace_id: o.group_id.clone(),
                task_id: task_id.to_string(),
                expected_revision: 0,
                repo_id: repo_id.to_string(),
                session_id: session_id.map(str::to_string),
                provider: Some(o.provider),
                profile_id: o.profile_id.clone(),
            })?;
            if let Some(run) = detail
                .runs
                .iter()
                .find(|r| r.repo_id == repo_id && r.state.is_active())
            {
                storage.set_orchestration_repo_run(&o.id, repo_id, Some(&run.id))?;
            }
        }
        OrchestrationRepoStatus::Done | OrchestrationRepoStatus::Failed => {
            let Some(run_id) = row.task_run_id.as_deref() else {
                return Ok(());
            };
            let task = storage.get_task(&o.group_id, task_id)?;
            if task
                .runs
                .iter()
                .any(|r| r.id == run_id && r.state.is_active())
            {
                let done = status == OrchestrationRepoStatus::Done;
                storage.finish_task_run_latest(&TaskRunFinishInput {
                    workspace_id: o.group_id.clone(),
                    task_id: task_id.to_string(),
                    run_id: run_id.to_string(),
                    expected_revision: task.summary.revision,
                    state: if done {
                        RunState::Completed
                    } else {
                        RunState::Failed
                    },
                    checkpoint_head: None,
                    error: (!done).then(|| "Failed in the workspace task".to_string()),
                })?;
            }
        }
        _ => {}
    }
    Ok(())
}

#[cfg(test)]
#[path = "task_orchestration_tests.rs"]
mod tests;
