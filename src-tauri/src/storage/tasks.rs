//! Persistent tasks (SC-02, ADR 0003 decision 2).
//!
//! A task is the parent entity of work in a workspace: it has a stable
//! per-workspace key (`TASK-0001`), a persisted repository scope (re-resolved
//! through `workspace::scope::resolve_scope` before anything acts on it), a
//! prerequisite DAG and any number of runs. A run links an optional agent
//! session but never owns the task's identity.
//!
//! State changes go through the pure transition table below
//! ([`TaskState::allowed_next`]); every mutation carries the caller's
//! `expected_revision` and fails with [`AppError::Conflict`] when stale.
//! Free text (description, reasons, run errors) is bounded and redacted.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{map_sqlite_err, now_ms, StorageService};
use crate::agents::protocol::Provider;
use crate::agents::redaction::redact_secrets;
use crate::error::AppError;
use crate::workspace::dependency_graph::{dependency_order, GraphError, RepoNode};
use crate::workspace::scope::ResolvedScope;

const MAX_TITLE_CHARS: usize = 200;
const MAX_DESCRIPTION_CHARS: usize = 20_000;
const MAX_REASON_CHARS: usize = 500;
const MAX_ERROR_CHARS: usize = 2_000;
const MAX_ID_LEN: usize = 200;
const MAX_CHECKPOINT_LEN: usize = 64;
/// Most prerequisites one task may name.
pub const MAX_TASK_PREREQUISITES: usize = 64;
/// Most tasks one workspace may hold (archived ones included).
const MAX_TASKS_PER_WORKSPACE: i64 = 10_000;
/// Finished runs kept per task; the oldest beyond this are pruned.
const MAX_FINISHED_RUNS_PER_TASK: i64 = 100;
pub const DEFAULT_TASK_PAGE: u32 = 100;
pub const MAX_TASK_PAGE: u32 = 200;

/// Task lifecycle (`docs/spec-driven.md` §5).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TaskState {
    Backlog,
    Ready,
    Running,
    AwaitingInput,
    AwaitingApproval,
    Blocked,
    Validating,
    Reviewing,
    Completed,
    Failed,
    Canceled,
    Stale,
}

impl TaskState {
    pub const ALL: [TaskState; 12] = [
        Self::Backlog,
        Self::Ready,
        Self::Running,
        Self::AwaitingInput,
        Self::AwaitingApproval,
        Self::Blocked,
        Self::Validating,
        Self::Reviewing,
        Self::Completed,
        Self::Failed,
        Self::Canceled,
        Self::Stale,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::AwaitingInput => "awaiting_input",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Blocked => "blocked",
            Self::Validating => "validating",
            Self::Reviewing => "reviewing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Stale => "stale",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// The transition table. Every state can be archived (`canceled`) except
    /// `canceled` itself, which can only be restored to `backlog`. `running`
    /// is reachable from states where work can (re)start; prerequisite gating
    /// is checked separately. `completed` is never reached from `backlog`,
    /// `ready` or `blocked` without running first.
    pub fn allowed_next(self) -> &'static [TaskState] {
        use TaskState::*;
        match self {
            Backlog => &[Ready, Canceled],
            Ready => &[Backlog, Running, Blocked, Canceled],
            Running => &[
                AwaitingInput,
                AwaitingApproval,
                Blocked,
                Validating,
                Reviewing,
                Completed,
                Failed,
                Canceled,
            ],
            AwaitingInput => &[Running, Blocked, Failed, Canceled],
            AwaitingApproval => &[Running, Completed, Blocked, Failed, Canceled],
            Blocked => &[Ready, Running, Failed, Canceled],
            Validating => &[Running, Reviewing, Completed, Failed, Blocked, Canceled],
            Reviewing => &[
                Running,
                AwaitingApproval,
                Completed,
                Failed,
                Blocked,
                Canceled,
            ],
            Completed => &[Stale, Canceled],
            Failed => &[Ready, Running, Canceled],
            Canceled => &[Backlog],
            Stale => &[Ready, Backlog, Canceled],
        }
    }

    pub fn can_transition_to(self, to: TaskState) -> bool {
        self.allowed_next().contains(&to)
    }

    /// States a task may be in while it has active runs.
    pub fn is_working(self) -> bool {
        matches!(
            self,
            Self::Running
                | Self::AwaitingInput
                | Self::AwaitingApproval
                | Self::Validating
                | Self::Reviewing
        )
    }
}

/// Transitions a user may request by hand. On top of the table: a task
/// reaches `running` only with an active run behind it (normally through
/// `task_run_start`), and while runs are active it may only move between
/// working states (see [`TaskState::is_working`]).
pub fn manual_targets(from: TaskState, has_active_runs: bool) -> Vec<TaskState> {
    from.allowed_next()
        .iter()
        .copied()
        .filter(|&to| run_invariant(to, has_active_runs, true).is_ok())
        .collect()
}

/// The run invariants of a target state (the table is checked separately).
fn run_invariant(to: TaskState, has_active_runs: bool, manual: bool) -> Result<(), AppError> {
    if manual && to == TaskState::Running && !has_active_runs {
        return Err(AppError::InvalidInput(
            "A task becomes running by starting a run".into(),
        ));
    }
    if has_active_runs && !to.is_working() {
        return Err(AppError::InvalidInput(
            "Finish the task's active runs first".into(),
        ));
    }
    Ok(())
}

/// Rejects transitions the table does not allow.
pub fn check_transition(from: TaskState, to: TaskState) -> Result<(), AppError> {
    if from.can_transition_to(to) {
        Ok(())
    } else {
        Err(AppError::InvalidInput(format!(
            "A task cannot move from {} to {}",
            from.as_str(),
            to.as_str()
        )))
    }
}

/// Run lifecycle (`docs/spec-driven.md` §5).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Queued,
    Running,
    Paused,
    AwaitingInput,
    AwaitingApproval,
    Failed,
    Canceled,
    Completed,
    Interrupted,
}

impl RunState {
    const ALL: [RunState; 9] = [
        Self::Queued,
        Self::Running,
        Self::Paused,
        Self::AwaitingInput,
        Self::AwaitingApproval,
        Self::Failed,
        Self::Canceled,
        Self::Completed,
        Self::Interrupted,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::AwaitingInput => "awaiting_input",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Failed => "failed",
            Self::Canceled => "canceled",
            Self::Completed => "completed",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// Still holds its (task, repository) slot.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued
                | Self::Running
                | Self::Paused
                | Self::AwaitingInput
                | Self::AwaitingApproval
        )
    }

    /// States a caller may finish a run with.
    pub fn is_finish_state(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Canceled)
    }
}

/// SQL list of [`RunState::is_active`] states (kept in sync by a test).
const ACTIVE_RUN_STATES_SQL: &str =
    "('queued', 'running', 'paused', 'awaiting_input', 'awaiting_approval')";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskSummary {
    pub id: String,
    pub workspace_id: String,
    pub stable_key: String,
    pub title: String,
    pub state: TaskState,
    /// Why the task is in its state (e.g. interrupted by a restart), redacted.
    pub state_reason: Option<String>,
    pub workflow_mode: String,
    pub primary_repo_id: Option<String>,
    /// Persisted scope, in order.
    pub repo_ids: Vec<String>,
    pub revision: i64,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskRepo {
    pub repo_id: String,
    pub base_ref: Option<String>,
    /// Set when the user took the repository out of the task's scope after
    /// a partial failure (SC-12); no run starts there.
    pub out_of_scope_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskRef {
    pub id: String,
    pub stable_key: String,
    pub title: String,
    pub state: TaskState,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskRun {
    pub id: String,
    pub task_id: String,
    pub session_id: Option<String>,
    pub provider: Option<String>,
    pub profile_id: Option<String>,
    pub repo_id: String,
    pub state: RunState,
    pub checkpoint_base: Option<String>,
    pub checkpoint_head: Option<String>,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskDetail {
    #[serde(flatten)]
    pub summary: TaskSummary,
    /// Redacted.
    pub description: String,
    pub spec_id: Option<String>,
    pub plan_id: Option<String>,
    pub created_ms: u64,
    pub repos: Vec<TaskRepo>,
    /// Prerequisites of this task.
    pub dependencies: Vec<TaskRef>,
    /// Tasks that list this one as a prerequisite.
    pub dependents: Vec<TaskRef>,
    /// Stable keys of prerequisites that are not completed yet.
    pub blocked_by: Vec<String>,
    /// Legal next states from the transition table.
    pub allowed_transitions: Vec<TaskState>,
    /// Newest first, at most [`MAX_FINISHED_RUNS_PER_TASK`] finished plus active ones.
    pub runs: Vec<TaskRun>,
    /// Requirement keys of the linked spec this task addresses (SC-09).
    pub requirement_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskPage {
    pub tasks: Vec<TaskSummary>,
    /// Matching tasks in total (for the current filter).
    pub total: u64,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCreateInput {
    pub scope: crate::workspace::scope::RepoScope,
    pub title: String,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRunStartInput {
    pub workspace_id: String,
    pub task_id: String,
    pub expected_revision: i64,
    pub repo_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub provider: Option<Provider>,
    #[serde(default)]
    pub profile_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRunFinishInput {
    pub workspace_id: String,
    pub task_id: String,
    pub run_id: String,
    pub expected_revision: i64,
    pub state: RunState,
    #[serde(default)]
    pub checkpoint_head: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

fn validate_title(title: &str) -> Result<String, AppError> {
    let t = title.trim();
    let n = t.chars().count();
    if n == 0 || n > MAX_TITLE_CHARS || t.chars().any(char::is_control) {
        return Err(AppError::InvalidInput(format!(
            "Title must be 1–{MAX_TITLE_CHARS} printable characters"
        )));
    }
    Ok(redact_secrets(t))
}

/// Bounded, redacted free text; `None` when blank.
fn bounded_text(kind: &str, text: Option<&str>, max: usize) -> Result<Option<String>, AppError> {
    let Some(t) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if t.chars().count() > max || t.contains('\0') {
        return Err(AppError::InvalidInput(format!(
            "{kind} must be at most {max} characters"
        )));
    }
    Ok(Some(redact_secrets(t)))
}

fn validate_opt_id(kind: &str, id: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(id) = id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    validate_id(kind, id)?;
    Ok(Some(id.to_string()))
}

/// Agent session ids are generated by nostd (uuids) or providers; only a
/// conservative character set is stored. Existence is not checked: a run may
/// legitimately name a session that has since been closed.
fn validate_session_id(id: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(id) = id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if id.len() > MAX_ID_LEN
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return Err(AppError::InvalidInput("Invalid session id".into()));
    }
    Ok(Some(id.to_string()))
}

fn validate_id(kind: &str, id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > MAX_ID_LEN
        || id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput(format!("Invalid {kind} id")));
    }
    Ok(())
}

/// A commit id (abbreviated or full, SHA-1 or SHA-256).
pub fn validate_checkpoint(rev: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(r) = rev.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if r.len() < 7 || r.len() > MAX_CHECKPOINT_LEN || !r.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput(
            "Checkpoint must be a commit id".into(),
        ));
    }
    Ok(Some(r.to_ascii_lowercase()))
}

fn provider_str(p: Provider) -> String {
    serde_json::to_value(p)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// Fails with `Conflict` unless the task's current revision is `expected`.
pub(super) fn check_revision(current: i64, expected: i64) -> Result<(), AppError> {
    if current != expected {
        return Err(AppError::Conflict(format!(
            "The task changed (revision {current}, expected {expected}); reload and retry"
        )));
    }
    Ok(())
}

pub(super) struct TaskHead {
    pub(super) state: TaskState,
    pub(super) revision: i64,
}

/// Loads a task of `workspace_id`; tasks of other workspaces are not found.
pub(super) fn task_head(
    tx: &Transaction<'_>,
    workspace_id: &str,
    task_id: &str,
) -> Result<TaskHead, AppError> {
    tx.query_row(
        "SELECT state, revision FROM tasks WHERE id = ?1 AND workspace_id = ?2",
        params![task_id, workspace_id],
        |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
    )
    .optional()
    .map_err(map_sqlite_err)?
    .map(|(s, revision)| TaskHead {
        state: TaskState::parse(&s).unwrap_or(TaskState::Backlog),
        revision,
    })
    .ok_or_else(|| AppError::NotFound(format!("Task {task_id}")))
}

/// Bumps the revision iff it is still `expected` (the optimistic check).
pub(super) fn bump(tx: &Transaction<'_>, task_id: &str, expected: i64) -> Result<(), AppError> {
    let n = tx
        .execute(
            "UPDATE tasks SET revision = revision + 1, updated_ms = ?3
             WHERE id = ?1 AND revision = ?2",
            params![task_id, expected, now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    if n != 1 {
        return Err(AppError::Conflict(
            "The task changed; reload and retry".into(),
        ));
    }
    Ok(())
}

/// Stable keys (with state) of prerequisites that are not completed.
fn incomplete_prerequisites(
    tx: &Transaction<'_>,
    task_id: &str,
) -> Result<Vec<(String, String)>, AppError> {
    let mut stmt = tx
        .prepare(
            "SELECT t.stable_key, t.state FROM task_dependencies d
             JOIN tasks t ON t.id = d.prerequisite_id
             WHERE d.task_id = ?1 AND t.state <> 'completed' ORDER BY t.seq",
        )
        .map_err(map_sqlite_err)?;
    let rows = stmt
        .query_map(params![task_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(map_sqlite_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_sqlite_err);
    rows
}

/// Where a `running` task goes when its last active run ends, so `running`
/// always has a run behind it: a completed run waits for the user's
/// approval (never `completed`), a failed run fails the task, a canceled run
/// blocks it.
pub fn after_last_run(run: RunState) -> (TaskState, Option<&'static str>) {
    match run {
        RunState::Completed => (
            TaskState::AwaitingApproval,
            Some("Run finished; review the result"),
        ),
        RunState::Failed => (TaskState::Failed, Some("The last run failed")),
        _ => (TaskState::Blocked, Some("The last run was canceled")),
    }
}

/// Fails unless every prerequisite is completed, naming those that are not.
fn require_prerequisites(tx: &Transaction<'_>, task_id: &str) -> Result<(), AppError> {
    let blocked = incomplete_prerequisites(tx, task_id)?;
    if blocked.is_empty() {
        return Ok(());
    }
    let list: Vec<String> = blocked.iter().map(|(k, s)| format!("{k} ({s})")).collect();
    Err(AppError::InvalidInput(format!(
        "Blocked by prerequisites that are not completed: {}",
        list.join(", ")
    )))
}

pub(super) fn active_run_count(tx: &Transaction<'_>, task_id: &str) -> Result<i64, AppError> {
    tx.query_row(
        &format!(
            "SELECT COUNT(*) FROM task_runs WHERE task_id = ?1 AND state IN {ACTIVE_RUN_STATES_SQL}"
        ),
        params![task_id],
        |row| row.get(0),
    )
    .map_err(map_sqlite_err)
}

/// Applies a checked transition inside `tx` (revision bumped by the caller).
fn apply_transition(
    tx: &Transaction<'_>,
    task_id: &str,
    from: TaskState,
    to: TaskState,
    reason: Option<&str>,
    manual: bool,
) -> Result<(), AppError> {
    check_transition(from, to)?;
    run_invariant(to, active_run_count(tx, task_id)? > 0, manual)?;
    if to == TaskState::Running {
        require_prerequisites(tx, task_id)?;
    }
    let reason = bounded_text("Reason", reason, MAX_REASON_CHARS)?;
    tx.execute(
        "UPDATE tasks SET state = ?2, state_reason = ?3 WHERE id = ?1",
        params![task_id, to.as_str(), reason],
    )
    .map_err(map_sqlite_err)?;
    Ok(())
}

fn row_to_run(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskRun> {
    Ok(TaskRun {
        id: row.get(0)?,
        task_id: row.get(1)?,
        session_id: row.get(2)?,
        provider: row.get(3)?,
        profile_id: row.get(4)?,
        repo_id: row.get(5)?,
        state: RunState::parse(&row.get::<_, String>(6)?).unwrap_or(RunState::Interrupted),
        checkpoint_base: row.get(7)?,
        checkpoint_head: row.get(8)?,
        started_ms: row.get::<_, i64>(9)?.max(0) as u64,
        ended_ms: row.get::<_, Option<i64>>(10)?.map(|v| v.max(0) as u64),
        error: row.get(11)?,
    })
}

const RUN_COLUMNS: &str = "id, task_id, session_id, provider, profile_id, repo_id, state,
    checkpoint_base, checkpoint_head, started_ms, ended_ms, error";

fn task_refs(
    conn: &rusqlite::Connection,
    sql: &str,
    task_id: &str,
) -> Result<Vec<TaskRef>, AppError> {
    let mut stmt = conn.prepare(sql).map_err(map_sqlite_err)?;
    let rows = stmt
        .query_map(params![task_id], |row| {
            Ok(TaskRef {
                id: row.get(0)?,
                stable_key: row.get(1)?,
                title: row.get(2)?,
                state: TaskState::parse(&row.get::<_, String>(3)?).unwrap_or(TaskState::Backlog),
            })
        })
        .map_err(map_sqlite_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_sqlite_err);
    rows
}

fn task_repo_ids(conn: &rusqlite::Connection, task_id: &str) -> Result<Vec<TaskRepo>, AppError> {
    let mut stmt = conn
        .prepare(
            "SELECT repo_id, base_ref, out_of_scope_reason FROM task_repos
             WHERE task_id = ?1 ORDER BY position",
        )
        .map_err(map_sqlite_err)?;
    let rows = stmt
        .query_map(params![task_id], |row| {
            Ok(TaskRepo {
                repo_id: row.get(0)?,
                base_ref: row.get(1)?,
                out_of_scope_reason: row.get(2)?,
            })
        })
        .map_err(map_sqlite_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_sqlite_err);
    rows
}

const SUMMARY_COLUMNS: &str = "id, workspace_id, stable_key, title, state, state_reason,
    workflow_mode, primary_repo_id, revision, updated_ms";

fn row_to_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskSummary> {
    Ok(TaskSummary {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        stable_key: row.get(2)?,
        title: row.get(3)?,
        state: TaskState::parse(&row.get::<_, String>(4)?).unwrap_or(TaskState::Backlog),
        state_reason: row.get(5)?,
        workflow_mode: row.get(6)?,
        primary_repo_id: row.get(7)?,
        repo_ids: Vec::new(),
        revision: row.get(8)?,
        updated_ms: row.get::<_, i64>(9)?.max(0) as u64,
    })
}

impl StorageService {
    /// Creates a task in `backlog` for an already resolved scope.
    pub fn create_task(
        &self,
        scope: &ResolvedScope,
        title: &str,
        description: &str,
    ) -> Result<TaskDetail, AppError> {
        let title = validate_title(title)?;
        let description = bounded_text("Description", Some(description), MAX_DESCRIPTION_CHARS)?
            .unwrap_or_default();
        if scope.repos.is_empty() {
            return Err(AppError::InvalidInput(
                "A task needs at least one repository".into(),
            ));
        }
        let primary = scope
            .primary
            .clone()
            .unwrap_or_else(|| scope.repos[0].id.clone());
        let id = Uuid::new_v4().to_string();
        let now = now_ms() as i64;
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let (count, max_seq): (i64, i64) = tx
                .query_row(
                    "SELECT COUNT(*), COALESCE(MAX(seq), 0) FROM tasks WHERE workspace_id = ?1",
                    params![scope.workspace_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(map_sqlite_err)?;
            if count >= MAX_TASKS_PER_WORKSPACE {
                return Err(AppError::InvalidInput(format!(
                    "A workspace can hold at most {MAX_TASKS_PER_WORKSPACE} tasks"
                )));
            }
            let seq = max_seq + 1;
            tx.execute(
                "INSERT INTO tasks (id, workspace_id, seq, stable_key, title, description, state,
                    workflow_mode, primary_repo_id, created_ms, updated_ms, revision)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'backlog', 'direct', ?7, ?8, ?8, 1)",
                params![
                    id,
                    scope.workspace_id,
                    seq,
                    format!("TASK-{seq:04}"),
                    title,
                    description,
                    primary,
                    now
                ],
            )
            .map_err(map_sqlite_err)?;
            for (pos, r) in scope.repos.iter().enumerate() {
                tx.execute(
                    "INSERT INTO task_repos (task_id, repo_id, position, base_ref)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, r.id, pos as i64, scope.base_refs.get(&r.id)],
                )
                .map_err(map_sqlite_err)?;
            }
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(&scope.workspace_id, &id)
    }

    /// One page of a workspace's task summaries, most recently updated first.
    pub fn list_tasks(
        &self,
        workspace_id: &str,
        state: Option<TaskState>,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<TaskPage, AppError> {
        let limit = limit.unwrap_or(DEFAULT_TASK_PAGE).clamp(1, MAX_TASK_PAGE);
        let offset = offset.unwrap_or(0);
        let state_s = state.map(TaskState::as_str);
        let conn = self.lock_conn()?;
        let total: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM tasks WHERE workspace_id = ?1 AND (?2 IS NULL OR state = ?2)",
                params![workspace_id, state_s],
                |row| row.get(0),
            )
            .map_err(map_sqlite_err)?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {SUMMARY_COLUMNS} FROM tasks
                 WHERE workspace_id = ?1 AND (?2 IS NULL OR state = ?2)
                 ORDER BY updated_ms DESC, id ASC LIMIT ?3 OFFSET ?4"
            ))
            .map_err(map_sqlite_err)?;
        let mut tasks = stmt
            .query_map(
                params![workspace_id, state_s, limit as i64, offset as i64],
                row_to_summary,
            )
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        for t in &mut tasks {
            t.repo_ids = task_repo_ids(&conn, &t.id)?
                .into_iter()
                .map(|r| r.repo_id)
                .collect();
        }
        let end = offset as u64 + tasks.len() as u64;
        Ok(TaskPage {
            next_offset: (end < total as u64).then_some(end as u32),
            total: total.max(0) as u64,
            tasks,
        })
    }

    /// Full task: scope, dependencies both ways, runs, legal next states.
    pub fn get_task(&self, workspace_id: &str, task_id: &str) -> Result<TaskDetail, AppError> {
        let conn = self.lock_conn()?;
        let (mut summary, description, spec_id, plan_id, created_ms) = conn
            .query_row(
                &format!(
                    "SELECT {SUMMARY_COLUMNS}, description, spec_id, plan_id, created_ms
                     FROM tasks WHERE id = ?1 AND workspace_id = ?2"
                ),
                params![task_id, workspace_id],
                |row| {
                    Ok((
                        row_to_summary(row)?,
                        row.get::<_, String>(10)?,
                        row.get::<_, Option<String>>(11)?,
                        row.get::<_, Option<String>>(12)?,
                        row.get::<_, i64>(13)?,
                    ))
                },
            )
            .optional()
            .map_err(map_sqlite_err)?
            .ok_or_else(|| AppError::NotFound(format!("Task {task_id}")))?;
        let repos = task_repo_ids(&conn, task_id)?;
        summary.repo_ids = repos.iter().map(|r| r.repo_id.clone()).collect();
        let dependencies = task_refs(
            &conn,
            "SELECT t.id, t.stable_key, t.title, t.state FROM task_dependencies d
             JOIN tasks t ON t.id = d.prerequisite_id WHERE d.task_id = ?1 ORDER BY t.seq",
            task_id,
        )?;
        let dependents = task_refs(
            &conn,
            "SELECT t.id, t.stable_key, t.title, t.state FROM task_dependencies d
             JOIN tasks t ON t.id = d.task_id WHERE d.prerequisite_id = ?1 ORDER BY t.seq",
            task_id,
        )?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {RUN_COLUMNS} FROM task_runs WHERE task_id = ?1
                 ORDER BY started_ms DESC, rowid DESC"
            ))
            .map_err(map_sqlite_err)?;
        let runs = stmt
            .query_map(params![task_id], row_to_run)
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        let has_active_runs = runs.iter().any(|r| r.state.is_active());
        let requirement_keys = super::traceability::task_requirement_keys(&conn, task_id)?;
        let blocked_by = dependencies
            .iter()
            .filter(|d| d.state != TaskState::Completed)
            .map(|d| d.stable_key.clone())
            .collect();
        Ok(TaskDetail {
            allowed_transitions: manual_targets(summary.state, has_active_runs),
            summary,
            description,
            spec_id,
            plan_id,
            created_ms: created_ms.max(0) as u64,
            repos,
            dependencies,
            dependents,
            blocked_by,
            runs,
            requirement_keys,
        })
    }

    /// Edits title and/or description.
    pub fn update_task(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
        title: Option<&str>,
        description: Option<&str>,
    ) -> Result<TaskDetail, AppError> {
        let title = title.map(validate_title).transpose()?;
        let description = description
            .map(|d| {
                bounded_text("Description", Some(d), MAX_DESCRIPTION_CHARS)
                    .map(Option::unwrap_or_default)
            })
            .transpose()?;
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, workspace_id, task_id)?;
            check_revision(head.revision, expected_revision)?;
            tx.execute(
                "UPDATE tasks SET title = COALESCE(?2, title),
                    description = COALESCE(?3, description) WHERE id = ?1",
                params![task_id, title, description],
            )
            .map_err(map_sqlite_err)?;
            bump(&tx, task_id, expected_revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }

    /// Moves a task along the transition table. Moving to `running`
    /// requires every prerequisite to be completed; moving to
    /// completed/failed/canceled requires no active runs.
    pub fn transition_task(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
        to: TaskState,
        reason: Option<&str>,
    ) -> Result<TaskDetail, AppError> {
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, workspace_id, task_id)?;
            check_revision(head.revision, expected_revision)?;
            apply_transition(&tx, task_id, head.state, to, reason, true)?;
            bump(&tx, task_id, expected_revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }

    /// Archiving is a transition to `canceled` (restorable to `backlog`).
    pub fn archive_task(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
    ) -> Result<TaskDetail, AppError> {
        self.transition_task(
            workspace_id,
            task_id,
            expected_revision,
            TaskState::Canceled,
            Some("Archived"),
        )
    }

    /// Replaces the task's prerequisites. Rejects self-dependencies,
    /// prerequisites of another workspace and cycles (reusing the workspace
    /// dependency-graph algorithm over task ids).
    pub fn set_task_dependencies(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
        prerequisite_ids: &[String],
    ) -> Result<TaskDetail, AppError> {
        let mut prereqs: Vec<String> = Vec::new();
        for p in prerequisite_ids {
            validate_id("task", p)?;
            if p == task_id {
                return Err(AppError::InvalidInput(
                    "A task cannot depend on itself".into(),
                ));
            }
            if !prereqs.contains(p) {
                prereqs.push(p.clone());
            }
        }
        if prereqs.len() > MAX_TASK_PREREQUISITES {
            return Err(AppError::InvalidInput(format!(
                "A task may have at most {MAX_TASK_PREREQUISITES} prerequisites"
            )));
        }
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, workspace_id, task_id)?;
            check_revision(head.revision, expected_revision)?;
            for p in &prereqs {
                let owner: Option<String> = tx
                    .query_row(
                        "SELECT workspace_id FROM tasks WHERE id = ?1",
                        params![p],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(map_sqlite_err)?;
                match owner {
                    None => return Err(AppError::NotFound(format!("Task {p}"))),
                    Some(w) if w != workspace_id => {
                        return Err(AppError::InvalidInput(
                            "A prerequisite must belong to the same workspace".into(),
                        ))
                    }
                    Some(_) => {}
                }
            }

            // A working task (or one with active runs) must not gain a
            // prerequisite that is not completed: it would run unblocked.
            if head.state.is_working() || active_run_count(&tx, task_id)? > 0 {
                for p in &prereqs {
                    let (key, state): (String, String) = tx
                        .query_row(
                            "SELECT stable_key, state FROM tasks WHERE id = ?1",
                            params![p],
                            |row| Ok((row.get(0)?, row.get(1)?)),
                        )
                        .map_err(map_sqlite_err)?;
                    let existing: bool = tx
                        .query_row(
                            "SELECT 1 FROM task_dependencies
                             WHERE task_id = ?1 AND prerequisite_id = ?2",
                            params![task_id, p],
                            |_| Ok(()),
                        )
                        .optional()
                        .map_err(map_sqlite_err)?
                        .is_some();
                    if !existing && state != TaskState::Completed.as_str() {
                        return Err(AppError::InvalidInput(format!(
                            "{key} is not completed; a running task cannot gain it as a prerequisite"
                        )));
                    }
                }
            }

            // Every edge of the workspace, with this task's replaced.
            let mut edges: HashMap<String, Vec<String>> = HashMap::new();
            {
                let mut stmt = tx
                    .prepare(
                        "SELECT d.task_id, d.prerequisite_id FROM task_dependencies d
                         JOIN tasks t ON t.id = d.task_id
                         WHERE t.workspace_id = ?1 AND d.task_id <> ?2",
                    )
                    .map_err(map_sqlite_err)?;
                let rows = stmt
                    .query_map(params![workspace_id, task_id], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                    })
                    .map_err(map_sqlite_err)?;
                for r in rows {
                    let (t, p) = r.map_err(map_sqlite_err)?;
                    edges.entry(t).or_default().push(p);
                }
            }
            edges.insert(task_id.to_string(), prereqs.clone());
            let mut involved: HashSet<String> = HashSet::new();
            for (t, ps) in &edges {
                involved.insert(t.clone());
                involved.extend(ps.iter().cloned());
            }
            // Creation order keeps cycle messages deterministic.
            let ids: Vec<String> = {
                let mut stmt = tx
                    .prepare("SELECT id FROM tasks WHERE workspace_id = ?1 ORDER BY seq")
                    .map_err(map_sqlite_err)?;
                let all = stmt
                    .query_map(params![workspace_id], |row| row.get::<_, String>(0))
                    .map_err(map_sqlite_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sqlite_err)?;
                all.into_iter().filter(|id| involved.contains(id)).collect()
            };
            let nodes: Vec<RepoNode> = ids
                .iter()
                .map(|id| RepoNode {
                    id: id.clone(),
                    depends_on: edges.get(id).cloned().unwrap_or_default(),
                })
                .collect();
            if let Err(e) = dependency_order(&nodes) {
                let key = |id: &str| -> String {
                    tx.query_row(
                        "SELECT stable_key FROM tasks WHERE id = ?1",
                        params![id],
                        |row| row.get(0),
                    )
                    .unwrap_or_else(|_| id.to_string())
                };
                return Err(AppError::InvalidInput(match e {
                    GraphError::Cycle(path) => format!(
                        "Dependency cycle: {}",
                        path.iter()
                            .map(|id| key(id))
                            .collect::<Vec<_>>()
                            .join(" -> ")
                    ),
                    other => other.to_string(),
                }));
            }

            tx.execute(
                "DELETE FROM task_dependencies WHERE task_id = ?1",
                params![task_id],
            )
            .map_err(map_sqlite_err)?;
            for p in &prereqs {
                tx.execute(
                    "INSERT INTO task_dependencies (task_id, prerequisite_id) VALUES (?1, ?2)",
                    params![task_id, p],
                )
                .map_err(map_sqlite_err)?;
            }
            bump(&tx, task_id, expected_revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }

    /// Starts a run in one of the task's repositories (validated by the
    /// caller through `resolve_scope`). Moves the task to `running` (gated on
    /// prerequisites) unless it already is. At most one active run per
    /// (task, repository).
    pub fn start_task_run(
        &self,
        input: &TaskRunStartInput,
        checkpoint_base: Option<&str>,
    ) -> Result<TaskDetail, AppError> {
        self.start_task_run_inner(input, checkpoint_base, true)
    }

    /// [`Self::start_task_run`] for nostd's own callers (W8 orchestration,
    /// SC-12): the revision is read in the same transaction as the start,
    /// so concurrent starts of one task never conflict.
    pub fn start_task_run_latest(
        &self,
        input: &TaskRunStartInput,
        checkpoint_base: Option<&str>,
    ) -> Result<TaskDetail, AppError> {
        self.start_task_run_inner(input, checkpoint_base, false)
    }

    fn start_task_run_inner(
        &self,
        input: &TaskRunStartInput,
        checkpoint_base: Option<&str>,
        check: bool,
    ) -> Result<TaskDetail, AppError> {
        let session_id = validate_session_id(input.session_id.as_deref())?;
        let profile_id = validate_opt_id("profile", input.profile_id.as_deref())?;
        let checkpoint_base = validate_checkpoint(checkpoint_base)?;
        let provider = input.provider.map(provider_str);
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, &input.workspace_id, &input.task_id)?;
            if check {
                check_revision(head.revision, input.expected_revision)?;
            }
            let scope_row: Option<Option<String>> = tx
                .query_row(
                    "SELECT out_of_scope_reason FROM task_repos WHERE task_id = ?1 AND repo_id = ?2",
                    params![input.task_id, input.repo_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(map_sqlite_err)?;
            match scope_row {
                None => {
                    return Err(AppError::InvalidInput(
                        "The repository is not in the task's scope".into(),
                    ))
                }
                Some(Some(_)) => {
                    return Err(AppError::InvalidInput(
                        "The repository was marked out of scope for this task".into(),
                    ))
                }
                Some(None) => {}
            }
            let busy: bool = tx
                .query_row(
                    &format!(
                        "SELECT 1 FROM task_runs WHERE task_id = ?1 AND repo_id = ?2
                         AND state IN {ACTIVE_RUN_STATES_SQL}"
                    ),
                    params![input.task_id, input.repo_id],
                    |_| Ok(()),
                )
                .optional()
                .map_err(map_sqlite_err)?
                .is_some();
            if busy {
                return Err(AppError::InvalidInput(
                    "The task already has an active run in this repository".into(),
                ));
            }
            // Prerequisites gate every run, whatever the task's state.
            require_prerequisites(&tx, &input.task_id)?;
            if head.state != TaskState::Running {
                apply_transition(
                    &tx,
                    &input.task_id,
                    head.state,
                    TaskState::Running,
                    None,
                    false,
                )?;
            }
            let run_id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO task_runs (id, task_id, session_id, provider, profile_id, repo_id,
                    state, checkpoint_base, started_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'running', ?7, ?8)",
                params![
                    run_id,
                    input.task_id,
                    session_id,
                    provider,
                    profile_id,
                    input.repo_id,
                    checkpoint_base,
                    now_ms() as i64
                ],
            )
            .map_err(map_sqlite_err)?;
            super::plans::on_run_started(&tx, &input.task_id, &run_id)?;
            bump(&tx, &input.task_id, head.revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(&input.workspace_id, &input.task_id)
    }

    /// Ends an active run as completed, failed or canceled. A `running` task
    /// whose last active run ends leaves `running` (see [`after_last_run`]);
    /// a finished run never completes a task.
    pub fn finish_task_run(&self, input: &TaskRunFinishInput) -> Result<TaskDetail, AppError> {
        self.finish_task_run_inner(input, true)
    }

    /// [`Self::finish_task_run`] reading the revision in its own
    /// transaction (W8 orchestration, SC-12).
    pub fn finish_task_run_latest(
        &self,
        input: &TaskRunFinishInput,
    ) -> Result<TaskDetail, AppError> {
        self.finish_task_run_inner(input, false)
    }

    fn finish_task_run_inner(
        &self,
        input: &TaskRunFinishInput,
        check: bool,
    ) -> Result<TaskDetail, AppError> {
        if !input.state.is_finish_state() {
            return Err(AppError::InvalidInput(
                "A run can only be finished as completed, failed or canceled".into(),
            ));
        }
        let head_rev = validate_checkpoint(input.checkpoint_head.as_deref())?;
        let error = bounded_text("Error", input.error.as_deref(), MAX_ERROR_CHARS)?;
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, &input.workspace_id, &input.task_id)?;
            if check {
                check_revision(head.revision, input.expected_revision)?;
            }
            let state: String = tx
                .query_row(
                    "SELECT state FROM task_runs WHERE id = ?1 AND task_id = ?2",
                    params![input.run_id, input.task_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_sqlite_err)?
                .ok_or_else(|| AppError::NotFound(format!("Run {}", input.run_id)))?;
            if !RunState::parse(&state).is_some_and(RunState::is_active) {
                return Err(AppError::InvalidInput(format!(
                    "The run already ended ({state})"
                )));
            }
            tx.execute(
                "UPDATE task_runs SET state = ?2, checkpoint_head = ?3, error = ?4, ended_ms = ?5
                 WHERE id = ?1",
                params![
                    input.run_id,
                    input.state.as_str(),
                    head_rev,
                    error,
                    now_ms() as i64
                ],
            )
            .map_err(map_sqlite_err)?;
            super::plans::on_run_finished(&tx, &input.run_id, input.state == RunState::Completed)?;
            tx.execute(
                &format!(
                    "DELETE FROM task_runs WHERE task_id = ?1
                     AND state NOT IN {ACTIVE_RUN_STATES_SQL} AND id NOT IN (
                       SELECT id FROM task_runs WHERE task_id = ?1
                       AND state NOT IN {ACTIVE_RUN_STATES_SQL}
                       ORDER BY started_ms DESC, rowid DESC LIMIT ?2)"
                ),
                params![input.task_id, MAX_FINISHED_RUNS_PER_TASK],
            )
            .map_err(map_sqlite_err)?;
            if head.state == TaskState::Running && active_run_count(&tx, &input.task_id)? == 0 {
                let (to, reason) = after_last_run(input.state);
                apply_transition(&tx, &input.task_id, head.state, to, reason, false)?;
            }
            bump(&tx, &input.task_id, head.revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(&input.workspace_id, &input.task_id)
    }

    /// Marks one of the task's repositories out of scope (with a reason) or
    /// back in scope (`reason = None`), after a partial failure (SC-12).
    /// Refused while the repository has an active run.
    pub fn set_task_repo_scope(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
        repo_id: &str,
        out_of_scope_reason: Option<&str>,
    ) -> Result<TaskDetail, AppError> {
        let reason = match out_of_scope_reason {
            Some(r) => Some(
                bounded_text("Reason", Some(r), MAX_ERROR_CHARS)?.ok_or_else(|| {
                    AppError::InvalidInput("Say why the repository is out of scope".into())
                })?,
            ),
            None => None,
        };
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, workspace_id, task_id)?;
            check_revision(head.revision, expected_revision)?;
            if reason.is_some() {
                let busy: bool = tx
                    .query_row(
                        &format!(
                            "SELECT 1 FROM task_runs WHERE task_id = ?1 AND repo_id = ?2
                             AND state IN {ACTIVE_RUN_STATES_SQL}"
                        ),
                        params![task_id, repo_id],
                        |_| Ok(()),
                    )
                    .optional()
                    .map_err(map_sqlite_err)?
                    .is_some();
                if busy {
                    return Err(AppError::InvalidInput(
                        "Finish the repository's active run first".into(),
                    ));
                }
            }
            let n = tx
                .execute(
                    "UPDATE task_repos SET out_of_scope_reason = ?3 WHERE task_id = ?1 AND repo_id = ?2",
                    params![task_id, repo_id, reason],
                )
                .map_err(map_sqlite_err)?;
            if n == 0 {
                return Err(AppError::InvalidInput(
                    "The repository is not in the task's scope".into(),
                ));
            }
            bump(&tx, task_id, expected_revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }

    /// Startup reconciliation: no run can still be active in a new process,
    /// so every active run becomes `interrupted` (never completed). Every
    /// task with such a run records a reason; one that was `running`,
    /// `awaiting_input` or `awaiting_approval` also moves to `blocked`. Any
    /// other `running` task (no active run behind it) moves to `blocked` too.
    /// A blocked task resumes by starting a new run. Returns the number of
    /// runs changed.
    pub(super) fn reconcile_interrupted_task_runs(&self) -> Result<usize, AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let task_ids: Vec<String> = {
            let mut stmt = tx
                .prepare(&format!(
                    "SELECT DISTINCT task_id FROM task_runs WHERE state IN {ACTIVE_RUN_STATES_SQL}"
                ))
                .map_err(map_sqlite_err)?;
            let rows = stmt
                .query_map([], |row| row.get(0))
                .map_err(map_sqlite_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sqlite_err)?;
            rows
        };
        let now = now_ms() as i64;
        let changed = tx
            .execute(
                &format!(
                    "UPDATE task_runs SET state = 'interrupted', ended_ms = ?1,
                        error = COALESCE(error, 'Interrupted: the app was closed while it ran')
                     WHERE state IN {ACTIVE_RUN_STATES_SQL}"
                ),
                params![now],
            )
            .map_err(map_sqlite_err)?;
        for id in &task_ids {
            tx.execute(
                "UPDATE tasks SET
                    state = CASE WHEN state IN ('running', 'awaiting_input', 'awaiting_approval')
                        THEN 'blocked' ELSE state END,
                    state_reason = 'Interrupted: the app was closed while a run was active',
                    revision = revision + 1, updated_ms = ?2
                 WHERE id = ?1",
                params![id, now],
            )
            .map_err(map_sqlite_err)?;
        }
        // Every active run is gone now, so nothing can be `running`.
        tx.execute(
            "UPDATE tasks SET state = 'blocked',
                state_reason = 'No active run after restart; start a run to resume',
                revision = revision + 1, updated_ms = ?1
             WHERE state = 'running'",
            params![now],
        )
        .map_err(map_sqlite_err)?;
        super::plans::fail_running_stages(&tx)?;
        // W8 rows keep their own `failed` state for interrupted runs (SC-12).
        tx.execute(
            "UPDATE workspace_orchestration_repos SET status = 'failed'
             WHERE status = 'running' AND task_run_id IN
                (SELECT id FROM task_runs WHERE state = 'interrupted')",
            [],
        )
        .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::scope::ResolvedRepo;
    use std::path::PathBuf;

    struct Fx {
        svc: StorageService,
        ws: String,
        other_ws: String,
        api: String,
        web: String,
        other_repo: String,
    }

    fn fx_with(svc: StorageService) -> Fx {
        let g = svc.create_workspace_group("W").unwrap();
        svc.add_repo_to_workspace_group(&g.id, "/tmp/sc02-api", "api")
            .unwrap();
        let g = svc
            .add_repo_to_workspace_group(&g.id, "/tmp/sc02-web", "web")
            .unwrap();
        let o = svc.create_workspace_group("Other").unwrap();
        let o = svc
            .add_repo_to_workspace_group(&o.id, "/tmp/sc02-other", "other")
            .unwrap();
        Fx {
            api: g.repos[0].workspace_id.clone(),
            web: g.repos[1].workspace_id.clone(),
            other_repo: o.repos[0].workspace_id.clone(),
            ws: g.id,
            other_ws: o.id,
            svc,
        }
    }

    fn fx() -> Fx {
        fx_with(StorageService::open_in_memory().unwrap())
    }

    /// A resolved scope without touching the filesystem (storage trusts
    /// its caller to have run `resolve_scope`).
    fn scope(ws: &str, ids: &[&str]) -> ResolvedScope {
        ResolvedScope {
            workspace_id: ws.into(),
            repos: ids
                .iter()
                .map(|id| ResolvedRepo {
                    id: id.to_string(),
                    canonical_root: PathBuf::from("/tmp"),
                    name: id.to_string(),
                })
                .collect(),
            primary: None,
            base_refs: Default::default(),
        }
    }

    fn create(f: &Fx, title: &str) -> TaskDetail {
        f.svc
            .create_task(&scope(&f.ws, &[&f.api]), title, "")
            .unwrap()
    }

    fn go(f: &Fx, t: &TaskDetail, to: TaskState) -> Result<TaskDetail, AppError> {
        f.svc
            .transition_task(&f.ws, &t.summary.id, t.summary.revision, to, None)
    }

    fn start_input(f: &Fx, t: &TaskDetail, repo: &str) -> TaskRunStartInput {
        TaskRunStartInput {
            workspace_id: f.ws.clone(),
            task_id: t.summary.id.clone(),
            expected_revision: t.summary.revision,
            repo_id: repo.into(),
            session_id: Some("sess-1".into()),
            provider: Some(Provider::Codex),
            profile_id: None,
        }
    }

    fn start(f: &Fx, t: &TaskDetail, repo: &str) -> Result<TaskDetail, AppError> {
        f.svc.start_task_run(&start_input(f, t, repo), None)
    }

    fn finish(f: &Fx, t: &TaskDetail, run_id: &str, state: RunState) -> TaskDetail {
        f.svc
            .finish_task_run(&TaskRunFinishInput {
                workspace_id: f.ws.clone(),
                task_id: t.summary.id.clone(),
                run_id: run_id.into(),
                expected_revision: t.summary.revision,
                state,
                checkpoint_head: None,
                error: None,
            })
            .unwrap()
    }

    fn active_run(t: &TaskDetail) -> String {
        t.runs
            .iter()
            .find(|r| r.state.is_active())
            .unwrap()
            .id
            .clone()
    }

    /// backlog -> ready -> (run) running -> (run done) awaiting_approval.
    fn to_awaiting(f: &Fx, t: &TaskDetail) -> TaskDetail {
        let t = go(f, t, TaskState::Ready).unwrap();
        let t = start(f, &t, &f.api).unwrap();
        let run = active_run(&t);
        finish(f, &t, &run, RunState::Completed)
    }

    #[test]
    fn manual_targets_follow_run_invariants() {
        use TaskState::*;
        // Running is never a manual target without a run behind it.
        for s in TaskState::ALL {
            assert!(!manual_targets(s, false).contains(&Running), "{s:?}");
        }
        assert_eq!(
            manual_targets(Ready, false),
            vec![Backlog, Blocked, Canceled]
        );
        // With active runs only working states are reachable.
        assert_eq!(
            manual_targets(Running, true),
            vec![AwaitingInput, AwaitingApproval, Validating, Reviewing]
        );
        assert_eq!(manual_targets(AwaitingInput, true), vec![Running]);
        assert!(manual_targets(Backlog, true).is_empty());
        assert_eq!(after_last_run(RunState::Completed).0, AwaitingApproval);
        assert_eq!(after_last_run(RunState::Failed).0, Failed);
        assert_eq!(after_last_run(RunState::Canceled).0, Blocked);
        assert!(validate_session_id(Some("a1b2-c3_d.e:f")).is_ok());
        for bad in ["has space", "semi;colon", "slash/x", "quote'"] {
            assert!(validate_session_id(Some(bad)).is_err(), "{bad}");
        }
        assert!(validate_session_id(Some(&"a".repeat(201))).is_err());
    }

    #[test]
    fn transition_table_is_closed_and_sane() {
        for s in TaskState::ALL {
            assert_eq!(TaskState::parse(s.as_str()), Some(s));
            assert!(!s.can_transition_to(s), "{s:?} self-loop");
            if s != TaskState::Canceled {
                assert!(s.can_transition_to(TaskState::Canceled), "{s:?} archivable");
            }
        }
        assert_eq!(TaskState::Canceled.allowed_next(), &[TaskState::Backlog]);
        for from in [TaskState::Backlog, TaskState::Ready, TaskState::Blocked] {
            assert!(!from.can_transition_to(TaskState::Completed));
        }
        assert!(check_transition(TaskState::Backlog, TaskState::Running).is_err());
        assert!(check_transition(TaskState::Ready, TaskState::Running).is_ok());
        for r in RunState::ALL {
            assert_eq!(RunState::parse(r.as_str()), Some(r));
            assert_eq!(
                ACTIVE_RUN_STATES_SQL.contains(&format!("'{}'", r.as_str())),
                r.is_active()
            );
        }
    }

    #[test]
    fn creates_with_stable_keys_redaction_and_scope() {
        let f = fx();
        let mut s = scope(&f.ws, &[&f.web, &f.api]);
        s.base_refs.insert(f.api.clone(), "origin/main".into());
        let t = f
            .svc
            .create_task(
                &s,
                "  Add login  ",
                "key token=ghp_abcdefghijklmnopqrstuvwxyz0123456789",
            )
            .unwrap();
        assert_eq!(t.summary.stable_key, "TASK-0001");
        assert_eq!(t.summary.title, "Add login");
        assert_eq!(t.summary.state, TaskState::Backlog);
        assert_eq!(t.summary.workflow_mode, "direct");
        assert_eq!(t.summary.revision, 1);
        assert_eq!(t.summary.primary_repo_id.as_deref(), Some(f.web.as_str()));
        assert_eq!(t.summary.repo_ids, vec![f.web.clone(), f.api.clone()]);
        assert_eq!(t.repos[1].base_ref.as_deref(), Some("origin/main"));
        assert!(!t
            .description
            .contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
        assert_eq!(create(&f, "two").summary.stable_key, "TASK-0002");
        // Keys are per workspace.
        let o = f
            .svc
            .create_task(&scope(&f.other_ws, &[&f.other_repo]), "x", "")
            .unwrap();
        assert_eq!(o.summary.stable_key, "TASK-0001");

        assert!(f.svc.create_task(&s, "  ", "").is_err());
        assert!(f.svc.create_task(&s, &"x".repeat(201), "").is_err());
        assert!(f.svc.create_task(&s, "a\u{7}b", "").is_err());
        assert!(f
            .svc
            .create_task(&s, "ok", &"x".repeat(MAX_DESCRIPTION_CHARS + 1))
            .is_err());
        assert!(f.svc.create_task(&scope(&f.ws, &[]), "ok", "").is_err());
    }

    #[test]
    fn transitions_and_revisions() {
        let f = fx();
        let t = create(&f, "t");
        // Illegal.
        let e = go(&f, &t, TaskState::Completed).unwrap_err();
        assert!(matches!(e, AppError::InvalidInput(_)), "{e:?}");
        let t1 = go(&f, &t, TaskState::Ready).unwrap();
        assert_eq!(t1.summary.revision, 2);
        assert_eq!(t1.summary.state, TaskState::Ready);
        // Ready -> running is not a manual transition; a run does it.
        assert!(!t1.allowed_transitions.contains(&TaskState::Running));
        let e = go(&f, &t1, TaskState::Running).unwrap_err();
        assert!(e.to_string().contains("starting a run"), "{e}");
        // Stale revision.
        let e = go(&f, &t, TaskState::Blocked).unwrap_err();
        assert!(matches!(e, AppError::Conflict(_)), "{e:?}");
        assert_eq!(e.code(), "CONFLICT");
        let e = f
            .svc
            .update_task(&f.ws, &t.summary.id, 1, Some("new"), None)
            .unwrap_err();
        assert!(matches!(e, AppError::Conflict(_)));
        let t2 = f
            .svc
            .update_task(&f.ws, &t.summary.id, 2, Some("new"), Some("desc"))
            .unwrap();
        assert_eq!(
            (t2.summary.title.as_str(), t2.description.as_str()),
            ("new", "desc")
        );
        assert_eq!(t2.summary.revision, 3);
        let t3 = start(&f, &t2, &f.api).unwrap();
        assert_eq!(t3.summary.state, TaskState::Running);
        // Non-working states are refused while a run is active.
        for to in [
            TaskState::Blocked,
            TaskState::Completed,
            TaskState::Failed,
            TaskState::Canceled,
        ] {
            let e = go(&f, &t3, to).unwrap_err();
            assert!(e.to_string().contains("active runs"), "{to:?}: {e}");
        }
        // Working states are fine, and back to running with the run behind it.
        let tv = go(&f, &t3, TaskState::Validating).unwrap();
        let t3 = go(&f, &tv, TaskState::Running).unwrap();
        let run = active_run(&t3);
        let t3 = finish(&f, &t3, &run, RunState::Completed);
        assert_eq!(t3.summary.state, TaskState::AwaitingApproval);
        assert!(!t3.allowed_transitions.contains(&TaskState::Running));
        let t4 = go(&f, &t3, TaskState::Completed).unwrap();
        assert_eq!(
            t4.allowed_transitions,
            vec![TaskState::Stale, TaskState::Canceled]
        );
        let t5 = f
            .svc
            .archive_task(&f.ws, &t.summary.id, t4.summary.revision)
            .unwrap();
        assert_eq!(t5.summary.state, TaskState::Canceled);
        assert_eq!(t5.summary.state_reason.as_deref(), Some("Archived"));
        let t6 = go(&f, &t5, TaskState::Backlog).unwrap();
        assert_eq!(t6.summary.state_reason, None);
        // Another workspace cannot see or change it.
        assert!(matches!(
            f.svc
                .transition_task(
                    &f.other_ws,
                    &t.summary.id,
                    t6.summary.revision,
                    TaskState::Ready,
                    None
                )
                .unwrap_err(),
            AppError::NotFound(_)
        ));
        assert!(f.svc.get_task(&f.other_ws, &t.summary.id).is_err());
    }

    #[test]
    fn dependencies_reject_self_cross_workspace_and_cycles() {
        let f = fx();
        let a = create(&f, "a");
        let b = create(&f, "b");
        let c = create(&f, "c");
        let other = f
            .svc
            .create_task(&scope(&f.other_ws, &[&f.other_repo]), "o", "")
            .unwrap();
        let set = |t: &TaskDetail, deps: &[&TaskDetail]| {
            let cur = f.svc.get_task(&f.ws, &t.summary.id).unwrap();
            f.svc.set_task_dependencies(
                &f.ws,
                &t.summary.id,
                cur.summary.revision,
                &deps
                    .iter()
                    .map(|d| d.summary.id.clone())
                    .collect::<Vec<_>>(),
            )
        };
        assert!(matches!(
            set(&a, &[&a]).unwrap_err(),
            AppError::InvalidInput(_)
        ));
        let e = set(&a, &[&other]).unwrap_err();
        assert!(e.to_string().contains("same workspace"), "{e}");
        assert!(matches!(
            f.svc
                .set_task_dependencies(&f.ws, &a.summary.id, 1, &["ghost".into()])
                .unwrap_err(),
            AppError::NotFound(_)
        ));
        // a -> b -> c, then c -> a closes a cycle.
        let a1 = set(&a, &[&b, &b]).unwrap();
        assert_eq!(a1.dependencies.len(), 1);
        assert_eq!(a1.blocked_by, vec!["TASK-0002".to_string()]);
        set(&b, &[&c]).unwrap();
        let e = set(&c, &[&a]).unwrap_err();
        assert_eq!(
            e.to_string(),
            "Invalid input: Dependency cycle: TASK-0001 -> TASK-0002 -> TASK-0003 -> TASK-0001"
        );
        assert!(f
            .svc
            .get_task(&f.ws, &c.summary.id)
            .unwrap()
            .dependencies
            .is_empty());
        let b_now = f.svc.get_task(&f.ws, &b.summary.id).unwrap();
        assert_eq!(b_now.dependents[0].stable_key, "TASK-0001");
        // Stale revision.
        assert!(matches!(
            f.svc
                .set_task_dependencies(&f.ws, &c.summary.id, 99, &[])
                .unwrap_err(),
            AppError::Conflict(_)
        ));
        // Clearing works.
        let a2 = set(&a, &[]).unwrap();
        assert!(a2.dependencies.is_empty());
        assert!(f
            .svc
            .set_task_dependencies(
                &f.ws,
                &a.summary.id,
                a2.summary.revision,
                &(0..=MAX_TASK_PREREQUISITES)
                    .map(|i| format!("t{i}"))
                    .collect::<Vec<_>>()
            )
            .is_err());
    }

    #[test]
    fn prerequisites_gate_running() {
        let f = fx();
        let pre = create(&f, "pre");
        let t = f
            .svc
            .create_task(&scope(&f.ws, &[&f.api, &f.web]), "t", "")
            .unwrap();
        let t = f
            .svc
            .set_task_dependencies(
                &f.ws,
                &t.summary.id,
                1,
                std::slice::from_ref(&pre.summary.id),
            )
            .unwrap();
        let t = go(&f, &t, TaskState::Ready).unwrap();
        let e = start(&f, &t, &f.api).unwrap_err();
        assert_eq!(
            e.to_string(),
            "Invalid input: Blocked by prerequisites that are not completed: TASK-0001 (backlog)"
        );
        let pre = to_awaiting(&f, &pre);
        assert!(
            start(&f, &t, &f.api).is_err(),
            "awaiting approval is not completed"
        );
        go(&f, &pre, TaskState::Completed).unwrap();
        let t = start(&f, &t, &f.api).unwrap();
        assert_eq!(t.summary.state, TaskState::Running);
        assert!(t.blocked_by.is_empty());

        // Starting another run checks prerequisites again, whatever the state:
        // the prerequisite went stale meanwhile.
        let pre = f.svc.get_task(&f.ws, &pre.summary.id).unwrap();
        go(&f, &pre, TaskState::Stale).unwrap();
        let multi = f
            .svc
            .create_task(&scope(&f.ws, &[&f.api, &f.web]), "multi", "")
            .unwrap();
        let multi = go(&f, &multi, TaskState::Ready).unwrap();
        let multi = start(&f, &multi, &f.api).unwrap();
        // A running task cannot gain an incomplete prerequisite...
        let e = f
            .svc
            .set_task_dependencies(
                &f.ws,
                &multi.summary.id,
                multi.summary.revision,
                std::slice::from_ref(&pre.summary.id),
            )
            .unwrap_err();
        assert!(e.to_string().contains("not completed"), "{e}");
        // ...and an existing incomplete prerequisite blocks a further run.
        let e = start(&f, &t, &f.web).unwrap_err();
        assert!(e.to_string().contains("TASK-0001 (stale)"), "{e}");
    }

    #[test]
    fn runs_one_active_per_repo_and_finish() {
        let f = fx();
        let t = f
            .svc
            .create_task(&scope(&f.ws, &[&f.api, &f.web]), "t", "")
            .unwrap();
        let t = go(&f, &t, TaskState::Ready).unwrap();
        let t = f
            .svc
            .start_task_run(&start_input(&f, &t, &f.api), Some("ABCDEF0123"))
            .unwrap();
        assert_eq!(t.summary.state, TaskState::Running);
        assert_eq!(t.runs.len(), 1);
        let run = t.runs[0].clone();
        assert_eq!(run.state, RunState::Running);
        assert_eq!(run.session_id.as_deref(), Some("sess-1"));
        assert_eq!(run.provider.as_deref(), Some("codex"));
        assert_eq!(run.checkpoint_base.as_deref(), Some("abcdef0123"));
        // Second active run in the same repository is refused; another repo is fine.
        let e = f
            .svc
            .start_task_run(&start_input(&f, &t, &f.api), None)
            .unwrap_err();
        assert!(e.to_string().contains("active run"), "{e}");
        let t = f
            .svc
            .start_task_run(&start_input(&f, &t, &f.web), None)
            .unwrap();
        assert_eq!(t.runs.len(), 2);
        // Outside the task's scope.
        let mut bad = start_input(&f, &t, &f.other_repo);
        assert!(f.svc.start_task_run(&bad, None).is_err());
        bad.repo_id = f.api.clone();
        bad.session_id = Some("has space".into());
        assert!(f.svc.start_task_run(&bad, None).is_err());
        assert!(f
            .svc
            .start_task_run(&start_input(&f, &t, &f.web), Some("zz"))
            .is_err());
        // Cannot complete while runs are active.
        assert!(go(&f, &t, TaskState::Completed).is_err());

        let finish = |t: &TaskDetail, run_id: &str, state: RunState| {
            f.svc.finish_task_run(&TaskRunFinishInput {
                workspace_id: f.ws.clone(),
                task_id: t.summary.id.clone(),
                run_id: run_id.into(),
                expected_revision: t.summary.revision,
                state,
                checkpoint_head: Some("1234567".into()),
                error: Some(format!(
                    "boom {}={}",
                    "password",
                    ["hunter2", "hunter2"].concat()
                )),
            })
        };
        assert!(finish(&t, &run.id, RunState::Interrupted).is_err());
        let t = finish(&t, &run.id, RunState::Failed).unwrap();
        let r = t.runs.iter().find(|r| r.id == run.id).unwrap();
        assert_eq!(r.state, RunState::Failed);
        assert_eq!(r.checkpoint_head.as_deref(), Some("1234567"));
        assert!(r.ended_ms.is_some());
        assert!(!r.error.as_deref().unwrap().contains("hunter2hunter2"));
        assert!(finish(&t, &run.id, RunState::Completed).is_err());
        // The task state is untouched by a finished run.
        assert_eq!(t.summary.state, TaskState::Running);
        // Many runs per task; the slot is free again.
        let t = f
            .svc
            .start_task_run(&start_input(&f, &t, &f.api), None)
            .unwrap();
        assert_eq!(t.runs.len(), 3);
    }

    #[test]
    fn list_filters_and_paginates() {
        let f = fx();
        for i in 0..5 {
            create(&f, &format!("t{i}"));
        }
        let first = f.svc.list_tasks(&f.ws, None, Some(2), None).unwrap();
        assert_eq!(first.total, 5);
        assert_eq!(first.tasks.len(), 2);
        assert_eq!(first.next_offset, Some(2));
        assert_eq!(first.tasks[0].repo_ids, vec![f.api.clone()]);
        let last = f.svc.list_tasks(&f.ws, None, Some(2), Some(4)).unwrap();
        assert_eq!(last.tasks.len(), 1);
        assert_eq!(last.next_offset, None);
        let t = f.svc.get_task(&f.ws, &first.tasks[0].id).unwrap();
        go(&f, &t, TaskState::Ready).unwrap();
        let ready = f
            .svc
            .list_tasks(&f.ws, Some(TaskState::Ready), None, None)
            .unwrap();
        assert_eq!(ready.total, 1);
        assert_eq!(ready.tasks[0].state, TaskState::Ready);
        assert_eq!(
            f.svc
                .list_tasks(&f.other_ws, None, None, None)
                .unwrap()
                .total,
            0
        );
        // Equal timestamps page in id order (stable).
        f.svc
            .lock_conn()
            .unwrap()
            .execute("UPDATE tasks SET updated_ms = 5", [])
            .unwrap();
        let all = f.svc.list_tasks(&f.ws, None, None, None).unwrap().tasks;
        let mut ids: Vec<String> = all.iter().map(|t| t.id.clone()).collect();
        ids.sort();
        assert_eq!(all.iter().map(|t| t.id.clone()).collect::<Vec<_>>(), ids);
        // Limit is clamped.
        assert_eq!(
            f.svc
                .list_tasks(&f.ws, None, Some(0), None)
                .unwrap()
                .tasks
                .len(),
            1
        );
    }

    #[test]
    fn restart_interrupts_runs_and_blocks_task() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("t.db");
        let (ws, id, validating, orphan) = {
            let f = fx_with(StorageService::open_path(&db).unwrap());
            let t = f
                .svc
                .create_task(&scope(&f.ws, &[&f.api, &f.web]), "t", "")
                .unwrap();
            let t = go(&f, &t, TaskState::Ready).unwrap();
            let t = start(&f, &t, &f.api).unwrap();
            let t = start(&f, &t, &f.web).unwrap();
            let run = t
                .runs
                .iter()
                .find(|r| r.repo_id == f.api)
                .unwrap()
                .id
                .clone();
            let t = finish(&f, &t, &run, RunState::Completed);
            assert_eq!(t.summary.state, TaskState::Running, "web run still active");
            // A working task that is not `running` keeps its state, gains a reason.
            let v = create(&f, "v");
            let v = go(&f, &v, TaskState::Ready).unwrap();
            let v = start(&f, &v, &f.api).unwrap();
            let v = go(&f, &v, TaskState::Validating).unwrap();
            // A `running` task with no run behind it (e.g. an older build).
            let o = create(&f, "orphan");
            f.svc
                .lock_conn()
                .unwrap()
                .execute(
                    "UPDATE tasks SET state = 'running' WHERE id = ?1",
                    params![o.summary.id],
                )
                .unwrap();
            (f.ws.clone(), t.summary.id, v.summary.id, o.summary.id)
        };
        let svc = StorageService::open_path(&db).unwrap();
        let t = svc.get_task(&ws, &id).unwrap();
        assert_eq!(t.summary.state, TaskState::Blocked);
        assert!(t
            .summary
            .state_reason
            .as_deref()
            .unwrap()
            .contains("Interrupted"));
        let states: Vec<RunState> = t.runs.iter().map(|r| r.state).collect();
        assert!(states.contains(&RunState::Interrupted));
        assert!(!states.iter().any(|s| s.is_active()));
        assert_eq!(
            states.iter().filter(|s| **s == RunState::Completed).count(),
            1
        );
        let v = svc.get_task(&ws, &validating).unwrap();
        assert_eq!(v.summary.state, TaskState::Validating);
        assert!(v
            .summary
            .state_reason
            .as_deref()
            .unwrap()
            .contains("Interrupted"));
        let o = svc.get_task(&ws, &orphan).unwrap();
        assert_eq!(o.summary.state, TaskState::Blocked);
        assert!(o
            .summary
            .state_reason
            .as_deref()
            .unwrap()
            .contains("No active run"));
        // Second open is a no-op; the task resumes by starting a run.
        drop(svc);
        let svc = StorageService::open_path(&db).unwrap();
        let t2 = svc.get_task(&ws, &id).unwrap();
        assert_eq!(t2.summary.revision, t.summary.revision);
        assert!(!t2.allowed_transitions.contains(&TaskState::Running));
        assert!(TaskState::Blocked.can_transition_to(TaskState::Running));
    }

    #[test]
    fn last_run_moves_task_out_of_running() {
        let f = fx();
        for (run_state, expect) in [
            (RunState::Completed, TaskState::AwaitingApproval),
            (RunState::Failed, TaskState::Failed),
            (RunState::Canceled, TaskState::Blocked),
        ] {
            let t = create(&f, "t");
            let t = go(&f, &t, TaskState::Ready).unwrap();
            let t = start(&f, &t, &f.api).unwrap();
            let run = active_run(&t);
            let t = finish(&f, &t, &run, run_state);
            assert_eq!(t.summary.state, expect, "{run_state:?}");
            assert!(t.summary.state_reason.is_some());
        }
        // A failed or blocked task can run again.
        let t = f
            .svc
            .list_tasks(&f.ws, Some(TaskState::Failed), None, None)
            .unwrap()
            .tasks[0]
            .clone();
        let t = f.svc.get_task(&f.ws, &t.id).unwrap();
        assert_eq!(
            start(&f, &t, &f.api).unwrap().summary.state,
            TaskState::Running
        );
    }

    #[test]
    fn deleting_workspace_cascades_and_orchestration_link_is_nullable() {
        let f = fx();
        let a = create(&f, "a");
        let b = create(&f, "b");
        let b = f
            .svc
            .set_task_dependencies(&f.ws, &b.summary.id, 1, std::slice::from_ref(&a.summary.id))
            .unwrap();
        let b = go(&f, &b, TaskState::Ready).unwrap();
        let _ = b;
        let a = go(&f, &a, TaskState::Ready).unwrap();
        f.svc
            .start_task_run(&start_input(&f, &a, &f.api), None)
            .unwrap();
        let o = f
            .svc
            .create_orchestration(
                &f.ws,
                "w8",
                Provider::Codex,
                None,
                std::slice::from_ref(&f.api),
            )
            .unwrap();
        {
            let conn = f.svc.lock_conn().unwrap();
            let link: Option<String> = conn
                .query_row(
                    "SELECT task_id FROM workspace_orchestrations WHERE id = ?1",
                    params![o.id],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(link, None);
            conn.execute(
                "UPDATE workspace_orchestrations SET task_id = ?2 WHERE id = ?1",
                params![o.id, a.summary.id],
            )
            .unwrap();
        }
        f.svc.delete_workspace_group(&f.ws).unwrap();
        let conn = f.svc.lock_conn().unwrap();
        for table in ["tasks", "task_repos", "task_dependencies", "task_runs"] {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{table} not cascaded");
        }
        let orch: i64 = conn
            .query_row("SELECT COUNT(*) FROM workspace_orchestrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(orch, 0);
    }

    #[test]
    fn upgrades_a_v12_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("v12.db");
        {
            let mut conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            super::super::apply_migrations_through(&mut conn, 12).unwrap();
            let tables: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'tasks'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(tables, 0);
            conn.execute_batch(
                "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                     VALUES ('g1', 'Old', NULL, 1, 1);
                 INSERT INTO workspace_orchestrations
                     (id, group_id, task, provider, profile_id, released_layer, created_ms, updated_ms)
                     VALUES ('o1', 'g1', 'old task', 'codex', NULL, -1, 1, 1);",
            )
            .unwrap();
        }
        let svc = StorageService::open_path(&db).unwrap();
        // W8 rows survive untouched and gain a NULL task link.
        let list = svc.list_orchestrations("g1").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].task, "old task");
        let conn = svc.lock_conn().unwrap();
        let link: Option<String> = conn
            .query_row(
                "SELECT task_id FROM workspace_orchestrations WHERE id = 'o1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(link, None);
        let v: i64 = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, super::super::LATEST_SCHEMA_VERSION as i64);
        drop(conn);
        assert_eq!(svc.list_tasks("g1", None, None, None).unwrap().total, 0);
    }
}
