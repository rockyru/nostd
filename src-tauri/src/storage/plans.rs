//! Plans, revision-bound approvals, workflow modes and persisted stages
//! (SC-06, ADR 0003 decision 7).
//!
//! A plan is the `plan.md` of a spec. Each new content hash of that file is
//! one `plans` row (hash only, never the body), written against the spec.md
//! hash current at the time. Approvals bind to exact hashes: a spec approval
//! to the spec.md hash, a plan approval to the plan.md hash plus the approved
//! spec.md hash. When a file changes the matching approvals are superseded
//! (never deleted): an approved spec goes back to `clarifying`, dependent
//! plans become `stale`, and a changed plan starts a new `draft` revision.
//! [`reconcile_artifacts`] applies these rules from the hashes actually
//! read from disk; it never touches the files.
//!
//! Stage runs are recorded from real events only (approvals, run start and
//! finish, linked review runs) for tasks in a non-direct mode; direct tasks
//! record nothing, so their behaviour is unchanged.

use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::tasks::{active_run_count, bump, check_revision, task_head};
use super::{map_sqlite_err, now_ms, StorageService, TaskDetail};
use crate::agents::redaction::redact_secrets;
use crate::error::AppError;

const MAX_NOTE_CHARS: usize = 2_000;
const MAX_ID_LEN: usize = 200;
const MAX_APPROVALS_RETURNED: i64 = 200;
const MAX_PLANS_RETURNED: i64 = 50;
const MAX_STAGES_RETURNED: i64 = 500;

pub const REASON_SPEC_CHANGED: &str = "spec.md changed after approval";
pub const REASON_PLAN_SPEC_CHANGED: &str = "spec.md changed since this plan revision was written";
pub const REASON_PLAN_CHANGED: &str = "plan.md changed after approval";
pub const REASON_PLAN_REPLACED: &str = "A newer plan.md revision replaced this one";
pub const REASON_PLAN_REMOVED: &str = "plan.md was removed";
const REASON_REAPPROVED: &str = "Approved again";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanState {
    Draft,
    Analyzing,
    AwaitingApproval,
    Approved,
    Stale,
    Superseded,
}

impl PlanState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Analyzing => "analyzing",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Approved => "approved",
            Self::Stale => "stale",
            Self::Superseded => "superseded",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Draft,
            Self::Analyzing,
            Self::AwaitingApproval,
            Self::Approved,
            Self::Stale,
            Self::Superseded,
        ]
        .into_iter()
        .find(|p| p.as_str() == s)
    }

    /// States a plan can be approved from.
    pub fn approvable(self) -> bool {
        matches!(self, Self::Draft | Self::Analyzing | Self::AwaitingApproval)
    }
}

/// Per-task workflow mode (`docs/spec-driven.md` §4). Direct is the default.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowMode {
    Direct,
    PlanFirst,
    SpecLean,
    SpecFull,
}

impl WorkflowMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::PlanFirst => "plan_first",
            Self::SpecLean => "spec_lean",
            Self::SpecFull => "spec_full",
        }
    }

    /// Unknown stored values are treated as direct (no gate is invented).
    pub fn parse(s: &str) -> Self {
        match s {
            "plan_first" => Self::PlanFirst,
            "spec_lean" => Self::SpecLean,
            "spec_full" => Self::SpecFull,
            _ => Self::Direct,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Direct => "Direct",
            Self::PlanFirst => "Plan first",
            Self::SpecLean => "Spec-driven (lean)",
            Self::SpecFull => "Spec-driven (full)",
        }
    }

    /// Stages of the mode's default pipeline; the others are recorded as
    /// skipped when a run starts.
    pub fn stages(self) -> &'static [Stage] {
        use Stage::*;
        match self {
            Self::Direct => &[Implement, Validate],
            Self::PlanFirst => &[Plan, Implement, Validate, Review],
            Self::SpecLean => &[Specify, Plan, Tasks, Implement, Validate],
            Self::SpecFull => &Stage::ALL,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Specify,
    Clarify,
    Plan,
    Tasks,
    Analyze,
    Implement,
    Validate,
    Review,
    Converge,
}

impl Stage {
    pub const ALL: [Stage; 9] = [
        Self::Specify,
        Self::Clarify,
        Self::Plan,
        Self::Tasks,
        Self::Analyze,
        Self::Implement,
        Self::Validate,
        Self::Review,
        Self::Converge,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Specify => "specify",
            Self::Clarify => "clarify",
            Self::Plan => "plan",
            Self::Tasks => "tasks",
            Self::Analyze => "analyze",
            Self::Implement => "implement",
            Self::Validate => "validate",
            Self::Review => "review",
            Self::Converge => "converge",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StageState {
    Pending,
    Running,
    Completed,
    Skipped,
    Failed,
}

impl StageState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "completed" => Self::Completed,
            "skipped" => Self::Skipped,
            "failed" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalTargetKind {
    Spec,
    Plan,
}

impl ApprovalTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spec => "spec",
            Self::Plan => "plan",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: String,
    pub spec_id: String,
    pub revision: i64,
    pub content_hash: String,
    /// The spec.md hash this revision was written against.
    pub spec_revision_hash: String,
    pub state: PlanState,
    /// Why the plan is stale / superseded / back to draft.
    pub state_reason: Option<String>,
    pub created_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRecord {
    pub id: String,
    pub target_kind: ApprovalTargetKind,
    pub target_id: String,
    /// The exact content hash approved.
    pub fingerprint: String,
    /// Plans: the approved spec.md hash the plan was bound to.
    pub spec_fingerprint: Option<String>,
    pub decision: String,
    pub note: Option<String>,
    pub decided_ms: u64,
    pub superseded_ms: Option<u64>,
    pub superseded_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StageRun {
    pub id: String,
    pub task_id: String,
    pub run_id: Option<String>,
    pub stage: Stage,
    pub state: StageState,
    pub skipped_reason: Option<String>,
    pub sequence: i64,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
}

/// One gate of a task's workflow mode, evaluated from current files.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Gate {
    pub key: String,
    pub label: String,
    pub met: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskGates {
    pub mode: WorkflowMode,
    /// Empty for direct mode (no gate beyond the existing checks).
    pub gates: Vec<Gate>,
}

/// What the gates of one spec are evaluated from. Hashes come from a fresh
/// read of the files on disk (`None` = missing or unreadable).
#[derive(Debug, Clone, Default)]
pub struct SpecGateFacts {
    pub spec_key: String,
    pub spec_state: String,
    pub disk_spec_hash: Option<String>,
    pub disk_plan_hash: Option<String>,
    /// Active approved spec approval fingerprint.
    pub spec_approval: Option<String>,
    pub plan: Option<Plan>,
    /// Active plan approval (fingerprint, spec fingerprint).
    pub plan_approval: Option<(String, Option<String>)>,
    pub blocking_questions: Vec<String>,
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

fn validate_hash(hash: &str) -> Result<(), AppError> {
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput("Invalid content hash".into()));
    }
    Ok(())
}

/// Optional, bounded, redacted approval note.
pub fn validate_note(note: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(n) = note.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if n.chars().count() > MAX_NOTE_CHARS
        || n.chars().any(|c| c.is_control() && c != '\n' && c != '\t')
    {
        return Err(AppError::InvalidInput(format!(
            "A note must be at most {MAX_NOTE_CHARS} printable characters"
        )));
    }
    Ok(Some(redact_secrets(n)))
}

/// Evaluates the gates of a mode. `plan_first` uses the facts of the linked
/// plan's spec; the spec modes those of the linked spec. Pure, for tests.
pub fn evaluate_gates(
    mode: WorkflowMode,
    plan_linked: bool,
    spec_linked: bool,
    facts: Option<&SpecGateFacts>,
) -> Vec<Gate> {
    let gate = |key: &str, label: &str, met: bool, detail: String| Gate {
        key: key.into(),
        label: label.into(),
        met,
        detail,
    };
    let plan_gate = |f: Option<&SpecGateFacts>| -> Gate {
        let label = "Plan approved for the current files";
        let Some(f) = f else {
            return gate("plan_approved", label, false, "No plan to check".into());
        };
        let Some(plan) = &f.plan else {
            return gate(
                "plan_approved",
                label,
                false,
                format!("{} has no plan.md", f.spec_key),
            );
        };
        let detail = |s: &str| format!("{} plan r{}: {s}", f.spec_key, plan.revision);
        if plan.state != PlanState::Approved {
            let why = plan
                .state_reason
                .clone()
                .unwrap_or_else(|| format!("state is {}", plan.state.as_str()));
            return gate("plan_approved", label, false, detail(&why));
        }
        let Some((fp, spec_fp)) = &f.plan_approval else {
            return gate("plan_approved", label, false, detail("no active approval"));
        };
        if f.disk_plan_hash.as_deref() != Some(fp.as_str()) {
            return gate(
                "plan_approved",
                label,
                false,
                detail("plan.md on disk differs from the approved revision"),
            );
        }
        if spec_fp.as_deref() != f.disk_spec_hash.as_deref() || spec_fp.is_none() {
            return gate(
                "plan_approved",
                label,
                false,
                detail("spec.md on disk differs from the revision the plan was approved against"),
            );
        }
        gate("plan_approved", label, true, detail("approved"))
    };
    match mode {
        WorkflowMode::Direct => Vec::new(),
        WorkflowMode::PlanFirst => {
            let linked = plan_linked && facts.is_some();
            vec![
                gate(
                    "plan_linked",
                    "Plan linked",
                    linked,
                    if linked {
                        "A plan is linked".into()
                    } else {
                        "Link a plan to this task".into()
                    },
                ),
                plan_gate(facts),
            ]
        }
        WorkflowMode::SpecLean | WorkflowMode::SpecFull => {
            let linked = spec_linked && facts.is_some();
            let mut out = vec![gate(
                "spec_linked",
                "Spec linked",
                linked,
                if linked {
                    "A spec is linked".into()
                } else {
                    "Link a spec to this task".into()
                },
            )];
            let spec_ok = facts.map(|f| {
                let ok = f.spec_state == "approved"
                    && f.spec_approval.is_some()
                    && f.spec_approval.as_deref() == f.disk_spec_hash.as_deref();
                let detail = if ok {
                    format!("{} approved", f.spec_key)
                } else if f.spec_state != "approved" {
                    format!("{} is {}", f.spec_key, f.spec_state.replace('_', " "))
                } else {
                    format!(
                        "{}: spec.md on disk differs from the approved revision",
                        f.spec_key
                    )
                };
                (ok, detail)
            });
            let (ok, detail) = spec_ok.unwrap_or((false, "No spec to check".into()));
            out.push(gate(
                "spec_approved",
                "Spec approved for the current files",
                ok,
                detail,
            ));
            out.push(plan_gate(facts));
            if mode == WorkflowMode::SpecFull {
                let (met, detail) = match facts {
                    None => (false, "No spec to check".into()),
                    Some(f) if f.blocking_questions.is_empty() => {
                        (true, "No blocking questions".into())
                    }
                    Some(f) => (
                        false,
                        format!("Blocking: {}", f.blocking_questions.join(", ")),
                    ),
                };
                out.push(gate(
                    "no_blocking_questions",
                    "No blocking questions open",
                    met,
                    detail,
                ));
            }
            out
        }
    }
}

/// Unmet gates as short lines for [`AppError::GatesUnmet`].
pub fn unmet_lines(gates: &[Gate]) -> Vec<String> {
    gates
        .iter()
        .filter(|g| !g.met)
        .map(|g| format!("{}: {}", g.label, g.detail))
        .collect()
}

fn row_to_plan(r: &rusqlite::Row<'_>) -> rusqlite::Result<Plan> {
    let state: String = r.get(5)?;
    Ok(Plan {
        id: r.get(0)?,
        spec_id: r.get(1)?,
        revision: r.get(2)?,
        content_hash: r.get(3)?,
        spec_revision_hash: r.get(4)?,
        state: PlanState::parse(&state).unwrap_or(PlanState::Draft),
        state_reason: r.get(6)?,
        created_ms: r.get::<_, i64>(7)?.max(0) as u64,
    })
}

const PLAN_COLUMNS: &str =
    "id, spec_id, revision, content_hash, spec_revision_hash, state, state_reason, created_ms";

fn row_to_approval(r: &rusqlite::Row<'_>) -> rusqlite::Result<ApprovalRecord> {
    let kind: String = r.get(1)?;
    Ok(ApprovalRecord {
        id: r.get(0)?,
        target_kind: if kind == "plan" {
            ApprovalTargetKind::Plan
        } else {
            ApprovalTargetKind::Spec
        },
        target_id: r.get(2)?,
        fingerprint: r.get(3)?,
        spec_fingerprint: r.get(4)?,
        decision: r.get(5)?,
        note: r.get(6)?,
        decided_ms: r.get::<_, i64>(7)?.max(0) as u64,
        superseded_ms: r.get::<_, Option<i64>>(8)?.map(|v| v.max(0) as u64),
        superseded_reason: r.get(9)?,
    })
}

const APPROVAL_COLUMNS: &str = "id, target_kind, target_id, fingerprint, spec_fingerprint,
    decision, note, decided_ms, superseded_ms, superseded_reason";

fn latest_plan(tx: &rusqlite::Connection, spec_id: &str) -> Result<Option<Plan>, AppError> {
    tx.query_row(
        &format!(
            "SELECT {PLAN_COLUMNS} FROM plans WHERE spec_id = ?1 ORDER BY revision DESC LIMIT 1"
        ),
        params![spec_id],
        row_to_plan,
    )
    .optional()
    .map_err(map_sqlite_err)
}

/// Active approved approval of a target: (id, fingerprint, spec fingerprint).
fn active_approval(
    conn: &rusqlite::Connection,
    kind: ApprovalTargetKind,
    target_id: &str,
) -> Result<Option<(String, String, Option<String>)>, AppError> {
    conn.query_row(
        "SELECT id, fingerprint, spec_fingerprint FROM approvals
         WHERE target_kind = ?1 AND target_id = ?2 AND decision = 'approved'
            AND superseded_ms IS NULL
         ORDER BY decided_ms DESC LIMIT 1",
        params![kind.as_str(), target_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
    .map_err(map_sqlite_err)
}

fn supersede(
    tx: &Transaction<'_>,
    kind: ApprovalTargetKind,
    target_id: &str,
    reason: &str,
    now: i64,
) -> Result<usize, AppError> {
    tx.execute(
        "UPDATE approvals SET superseded_ms = ?3, superseded_reason = ?4
         WHERE target_kind = ?1 AND target_id = ?2 AND superseded_ms IS NULL",
        params![kind.as_str(), target_id, now, reason],
    )
    .map_err(map_sqlite_err)
}

/// Applies the drift rules for one spec from the hashes just read from its
/// files. Idempotent: unchanged hashes change nothing.
pub(super) fn reconcile_artifacts(
    tx: &Transaction<'_>,
    spec_id: &str,
    spec_hash: Option<&str>,
    plan_hash: Option<&str>,
) -> Result<(), AppError> {
    let now = now_ms() as i64;
    // Spec approvals bound to another hash are superseded.
    let stale_spec: Vec<String> = {
        let mut stmt = tx
            .prepare(
                "SELECT id FROM approvals WHERE target_kind = 'spec' AND target_id = ?1
                    AND superseded_ms IS NULL AND (?2 IS NULL OR fingerprint <> ?2)",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id, spec_hash], |r| r.get::<_, String>(0))
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        rows
    };
    for id in &stale_spec {
        tx.execute(
            "UPDATE approvals SET superseded_ms = ?2, superseded_reason = ?3 WHERE id = ?1",
            params![id, now, REASON_SPEC_CHANGED],
        )
        .map_err(map_sqlite_err)?;
    }
    let state: Option<String> = tx
        .query_row(
            "SELECT state FROM specifications WHERE id = ?1",
            params![spec_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    if state.as_deref() == Some("approved")
        && active_approval(tx, ApprovalTargetKind::Spec, spec_id)?.is_none()
    {
        // Decision: drift sends an approved spec back to `clarifying`.
        tx.execute(
            "UPDATE specifications SET state = 'clarifying', updated_ms = ?2 WHERE id = ?1",
            params![spec_id, now],
        )
        .map_err(map_sqlite_err)?;
    }

    let latest = latest_plan(tx, spec_id)?;
    match (plan_hash, &latest) {
        (Some(h), l) if l.as_ref().map(|p| p.content_hash.as_str()) != Some(h) => {
            let was_approved = l.as_ref().is_some_and(|p| p.state == PlanState::Approved);
            let open: Vec<String> = {
                let mut stmt = tx
                    .prepare("SELECT id FROM plans WHERE spec_id = ?1 AND state <> 'superseded'")
                    .map_err(map_sqlite_err)?;
                let rows = stmt
                    .query_map(params![spec_id], |r| r.get::<_, String>(0))
                    .map_err(map_sqlite_err)?
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(map_sqlite_err)?;
                rows
            };
            for id in &open {
                supersede(tx, ApprovalTargetKind::Plan, id, REASON_PLAN_CHANGED, now)?;
                tx.execute(
                    "UPDATE plans SET state = 'superseded', state_reason = ?2 WHERE id = ?1",
                    params![id, REASON_PLAN_REPLACED],
                )
                .map_err(map_sqlite_err)?;
            }
            let revision = l.as_ref().map(|p| p.revision).unwrap_or(0) + 1;
            tx.execute(
                "INSERT INTO plans (id, spec_id, revision, content_hash, spec_revision_hash,
                    state, state_reason, created_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'draft', ?6, ?7)",
                params![
                    Uuid::new_v4().to_string(),
                    spec_id,
                    revision,
                    h,
                    spec_hash.unwrap_or(""),
                    was_approved.then_some(REASON_PLAN_CHANGED),
                    now
                ],
            )
            .map_err(map_sqlite_err)?;
        }
        (None, Some(p)) if p.state != PlanState::Superseded => {
            supersede(
                tx,
                ApprovalTargetKind::Plan,
                &p.id,
                REASON_PLAN_REMOVED,
                now,
            )?;
            tx.execute(
                "UPDATE plans SET state = 'superseded', state_reason = ?2 WHERE id = ?1",
                params![p.id, REASON_PLAN_REMOVED],
            )
            .map_err(map_sqlite_err)?;
        }
        (Some(_), Some(p))
            if !matches!(p.state, PlanState::Stale | PlanState::Superseded)
                && Some(p.spec_revision_hash.as_str()) != spec_hash =>
        {
            supersede(
                tx,
                ApprovalTargetKind::Plan,
                &p.id,
                REASON_PLAN_SPEC_CHANGED,
                now,
            )?;
            tx.execute(
                "UPDATE plans SET state = 'stale', state_reason = ?2 WHERE id = ?1",
                params![p.id, REASON_PLAN_SPEC_CHANGED],
            )
            .map_err(map_sqlite_err)?;
        }
        _ => {}
    }
    Ok(())
}

fn next_sequence(tx: &Transaction<'_>, task_id: &str) -> Result<i64, AppError> {
    tx.query_row(
        "SELECT COALESCE(MAX(sequence), 0) + 1 FROM stage_runs WHERE task_id = ?1",
        params![task_id],
        |r| r.get(0),
    )
    .map_err(map_sqlite_err)
}

/// One row per (task, stage, run id or NULL): updates the existing row's
/// state, or inserts a new one at the next sequence number.
fn upsert_stage(
    tx: &Transaction<'_>,
    task_id: &str,
    run_id: Option<&str>,
    stage: Stage,
    state: StageState,
    reason: Option<&str>,
    ended: bool,
) -> Result<(), AppError> {
    let now = now_ms() as i64;
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM stage_runs WHERE task_id = ?1 AND stage = ?2 AND run_id IS ?3
             ORDER BY sequence DESC LIMIT 1",
            params![task_id, stage.as_str(), run_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    if let Some(id) = existing {
        tx.execute(
            "UPDATE stage_runs SET state = ?2, skipped_reason = ?3,
                ended_ms = CASE WHEN ?4 THEN COALESCE(ended_ms, ?5) ELSE NULL END
             WHERE id = ?1",
            params![id, state.as_str(), reason, ended, now],
        )
        .map_err(map_sqlite_err)?;
        return Ok(());
    }
    tx.execute(
        "INSERT INTO stage_runs (id, task_id, run_id, stage, state, skipped_reason, sequence,
            started_ms, ended_ms)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            Uuid::new_v4().to_string(),
            task_id,
            run_id,
            stage.as_str(),
            state.as_str(),
            reason,
            next_sequence(tx, task_id)?,
            now,
            ended.then_some(now)
        ],
    )
    .map_err(map_sqlite_err)?;
    Ok(())
}

/// Records `stage` completed for every task matched by `sql` (one `?1`
/// parameter; selects id, workflow_mode) whose mode includes the stage.
/// A stage outside the mode is never recorded as completed.
fn complete_stage_for(
    tx: &Transaction<'_>,
    sql: &str,
    param: &str,
    stage: Stage,
) -> Result<(), AppError> {
    let rows: Vec<(String, String)> = {
        let mut stmt = tx.prepare(sql).map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![param], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        rows
    };
    for (id, mode) in rows {
        let mode = WorkflowMode::parse(&mode);
        if mode != WorkflowMode::Direct && mode.stages().contains(&stage) {
            upsert_stage(tx, &id, None, stage, StageState::Completed, None, true)?;
        }
    }
    Ok(())
}

/// A run started: records the mode's skipped stages once, then `implement`.
pub(super) fn on_run_started(
    tx: &Transaction<'_>,
    task_id: &str,
    run_id: &str,
) -> Result<(), AppError> {
    let mode: String = tx
        .query_row(
            "SELECT workflow_mode FROM tasks WHERE id = ?1",
            params![task_id],
            |r| r.get(0),
        )
        .map_err(map_sqlite_err)?;
    let mode = WorkflowMode::parse(&mode);
    if mode == WorkflowMode::Direct {
        return Ok(());
    }
    let reason = format!("Not part of {} mode", mode.label());
    for stage in Stage::ALL {
        if mode.stages().contains(&stage) {
            continue;
        }
        let seen: bool = tx
            .query_row(
                "SELECT 1 FROM stage_runs WHERE task_id = ?1 AND stage = ?2 LIMIT 1",
                params![task_id, stage.as_str()],
                |_| Ok(()),
            )
            .optional()
            .map_err(map_sqlite_err)?
            .is_some();
        if !seen {
            upsert_stage(
                tx,
                task_id,
                None,
                stage,
                StageState::Skipped,
                Some(&reason),
                true,
            )?;
        }
    }
    upsert_stage(
        tx,
        task_id,
        Some(run_id),
        Stage::Implement,
        StageState::Running,
        None,
        false,
    )
}

/// A run ended: its `implement` stage ends too (completed or failed).
pub(super) fn on_run_finished(
    tx: &Transaction<'_>,
    run_id: &str,
    completed: bool,
) -> Result<(), AppError> {
    tx.execute(
        "UPDATE stage_runs SET state = ?2, ended_ms = ?3
         WHERE run_id = ?1 AND stage = 'implement' AND state = 'running'",
        params![
            run_id,
            if completed { "completed" } else { "failed" },
            now_ms() as i64
        ],
    )
    .map_err(map_sqlite_err)?;
    Ok(())
}

/// Startup: no `implement` stage can still be running in a new process.
pub(super) fn fail_running_stages(tx: &Transaction<'_>) -> Result<(), AppError> {
    tx.execute(
        "UPDATE stage_runs SET state = 'failed', ended_ms = ?1
         WHERE stage = 'implement' AND state = 'running'",
        params![now_ms() as i64],
    )
    .map_err(map_sqlite_err)?;
    Ok(())
}

/// A review run linked to a task run (SC-03) records / updates `review`.
pub(super) fn on_review_saved(
    tx: &Transaction<'_>,
    task_run_id: &str,
    review_state: &str,
) -> Result<(), AppError> {
    let task: Option<(String, String)> = tx
        .query_row(
            "SELECT t.id, t.workflow_mode FROM task_runs r JOIN tasks t ON t.id = r.task_id
             WHERE r.id = ?1",
            params![task_run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    let Some((task_id, mode)) = task else {
        return Ok(());
    };
    let mode = WorkflowMode::parse(&mode);
    // Never record a stage outside the task's mode (direct records none).
    if mode == WorkflowMode::Direct || !mode.stages().contains(&Stage::Review) {
        return Ok(());
    }
    let (state, ended) = match review_state {
        "done" => (StageState::Completed, true),
        "cancelled" => (StageState::Failed, true),
        _ => (StageState::Running, false),
    };
    upsert_stage(
        tx,
        &task_id,
        Some(task_run_id),
        Stage::Review,
        state,
        None,
        ended,
    )
}

/// Startup cleanup: approvals whose spec or plan no longer exists.
pub(super) fn delete_orphan_approvals(conn: &rusqlite::Connection) -> Result<usize, AppError> {
    conn.execute(
        "DELETE FROM approvals WHERE
            (target_kind = 'spec' AND target_id NOT IN (SELECT id FROM specifications))
            OR (target_kind = 'plan' AND target_id NOT IN (SELECT id FROM plans))",
        [],
    )
    .map_err(map_sqlite_err)
}

fn spec_in_workspace(
    conn: &rusqlite::Connection,
    workspace_id: &str,
    spec_id: &str,
) -> Result<(String, String), AppError> {
    conn.query_row(
        "SELECT state, rel_dir FROM specifications WHERE id = ?1 AND workspace_id = ?2",
        params![spec_id, workspace_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
    .map_err(map_sqlite_err)?
    .ok_or_else(|| AppError::NotFound(format!("Specification {spec_id}")))
}

fn blocking_keys(conn: &rusqlite::Connection, spec_id: &str) -> Result<Vec<String>, AppError> {
    let mut stmt = conn
        .prepare(
            "SELECT key FROM spec_clarifications WHERE spec_id = ?1 AND status = 'blocking'
             ORDER BY key",
        )
        .map_err(map_sqlite_err)?;
    let rows = stmt
        .query_map(params![spec_id], |r| r.get::<_, String>(0))
        .map_err(map_sqlite_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_sqlite_err)?;
    Ok(rows)
}

/// Indexed hash of one of the spec's files (`spec.md` / `plan.md`).
fn bound_hash(
    conn: &rusqlite::Connection,
    spec_id: &str,
    rel_dir: &str,
    file: &str,
) -> Result<Option<String>, AppError> {
    conn.query_row(
        "SELECT content_hash FROM artifact_bindings WHERE spec_id = ?1 AND rel_path = ?2",
        params![spec_id, format!("{rel_dir}/{file}")],
        |r| r.get(0),
    )
    .optional()
    .map_err(map_sqlite_err)
}

impl StorageService {
    /// [`reconcile_artifacts`] in its own transaction (Spec Kit gets).
    pub fn reconcile_spec_artifacts(
        &self,
        spec_id: &str,
        spec_hash: Option<&str>,
        plan_hash: Option<&str>,
    ) -> Result<(), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        reconcile_artifacts(&tx, spec_id, spec_hash, plan_hash)?;
        tx.commit().map_err(map_sqlite_err)
    }

    /// Approves a spec bound to `disk_hash`, the spec.md hash just re-read
    /// from disk. `expected_hash` is what the UI loaded; any difference (or
    /// an index that does not match the disk) is a conflict. Native specs
    /// must be `awaiting_approval`; Spec Kit imports (read-only, no manual
    /// transitions) may be approved from draft, clarifying or
    /// awaiting_approval.
    pub fn approve_spec(
        &self,
        workspace_id: &str,
        spec_id: &str,
        expected_hash: &str,
        disk_hash: Option<&str>,
        note: Option<&str>,
    ) -> Result<ApprovalRecord, AppError> {
        validate_id("specification", spec_id)?;
        validate_hash(expected_hash)?;
        let note = validate_note(note)?;
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let (state, rel_dir) = spec_in_workspace(&tx, workspace_id, spec_id)?;
        let (kind, archived): (String, i64) = tx
            .query_row(
                "SELECT source_kind, archived FROM specifications WHERE id = ?1",
                params![spec_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(map_sqlite_err)?;
        if archived != 0 {
            return Err(AppError::InvalidInput(
                "Restore the specification before approving it".into(),
            ));
        }
        let allowed = if kind == "speckit" {
            matches!(state.as_str(), "draft" | "clarifying" | "awaiting_approval")
        } else {
            state == "awaiting_approval"
        };
        if !allowed {
            return Err(AppError::InvalidInput(format!(
                "A specification in state {} cannot be approved{}",
                state.replace('_', " "),
                if kind == "speckit" {
                    ""
                } else {
                    "; request approval first"
                }
            )));
        }
        let Some(disk) = disk_hash else {
            return Err(AppError::NotFound("spec.md".into()));
        };
        if disk != expected_hash {
            return Err(AppError::Conflict(
                "spec.md changed on disk since it was loaded; reload and review it again".into(),
            ));
        }
        if bound_hash(&tx, spec_id, &rel_dir, "spec.md")?.as_deref() != Some(disk) {
            return Err(AppError::Conflict(if kind == "speckit" {
                "spec.md differs from the imported revision; re-import it first".into()
            } else {
                "spec.md differs from the indexed revision; reload and retry".into()
            }));
        }
        let blocking = blocking_keys(&tx, spec_id)?;
        if !blocking.is_empty() {
            return Err(AppError::InvalidInput(format!(
                "Resolve blocking questions first: {}",
                blocking.join(", ")
            )));
        }
        let now = now_ms() as i64;
        supersede(
            &tx,
            ApprovalTargetKind::Spec,
            spec_id,
            REASON_REAPPROVED,
            now,
        )?;
        let id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO approvals (id, target_kind, target_id, fingerprint, spec_fingerprint,
                decision, note, decided_ms)
             VALUES (?1, 'spec', ?2, ?3, NULL, 'approved', ?4, ?5)",
            params![id, spec_id, disk, note, now],
        )
        .map_err(map_sqlite_err)?;
        tx.execute(
            "UPDATE specifications SET state = 'approved', updated_ms = ?2 WHERE id = ?1",
            params![spec_id, now],
        )
        .map_err(map_sqlite_err)?;
        complete_stage_for(
            &tx,
            "SELECT id, workflow_mode FROM tasks WHERE spec_id = ?1",
            spec_id,
            Stage::Specify,
        )?;
        let rec = tx
            .query_row(
                &format!("SELECT {APPROVAL_COLUMNS} FROM approvals WHERE id = ?1"),
                params![id],
                row_to_approval,
            )
            .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok(rec)
    }

    /// Approves the spec's current plan revision. Requires the spec to be
    /// approved for the spec.md now on disk, the plan to have been written
    /// against that hash, and plan.md on disk to equal `expected_hash`.
    pub fn approve_plan(
        &self,
        workspace_id: &str,
        spec_id: &str,
        expected_hash: &str,
        disk_spec_hash: Option<&str>,
        disk_plan_hash: Option<&str>,
        note: Option<&str>,
    ) -> Result<ApprovalRecord, AppError> {
        validate_id("specification", spec_id)?;
        validate_hash(expected_hash)?;
        let note = validate_note(note)?;
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let (state, _) = spec_in_workspace(&tx, workspace_id, spec_id)?;
        let Some(disk_plan) = disk_plan_hash else {
            return Err(AppError::NotFound("plan.md".into()));
        };
        if disk_plan != expected_hash {
            return Err(AppError::Conflict(
                "plan.md changed on disk since it was loaded; reload and review it again".into(),
            ));
        }
        let spec_approval = active_approval(&tx, ApprovalTargetKind::Spec, spec_id)?;
        let approved_spec = match (&spec_approval, disk_spec_hash) {
            (Some((_, fp, _)), Some(disk)) if state == "approved" && fp == disk => fp.clone(),
            _ => {
                return Err(AppError::InvalidInput(
                    "Approve the specification (for the spec.md now on disk) before its plan"
                        .into(),
                ))
            }
        };
        let plan = latest_plan(&tx, spec_id)?
            .ok_or_else(|| AppError::NotFound("No plan revision is indexed".into()))?;
        if plan.content_hash != disk_plan {
            return Err(AppError::Conflict(
                "plan.md differs from the indexed revision; reload and retry".into(),
            ));
        }
        if !plan.state.approvable() {
            return Err(AppError::InvalidInput(match plan.state {
                PlanState::Approved => "This plan revision is already approved".to_string(),
                _ => format!(
                    "This plan revision is {}{}; edit and save plan.md to revise it",
                    plan.state.as_str(),
                    plan.state_reason
                        .as_deref()
                        .map(|r| format!(" ({r})"))
                        .unwrap_or_default()
                ),
            }));
        }
        if plan.spec_revision_hash != approved_spec {
            return Err(AppError::InvalidInput(
                "The plan was written against another spec.md revision; edit and save plan.md to revise it"
                    .into(),
            ));
        }
        let now = now_ms() as i64;
        supersede(
            &tx,
            ApprovalTargetKind::Plan,
            &plan.id,
            REASON_REAPPROVED,
            now,
        )?;
        let id = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO approvals (id, target_kind, target_id, fingerprint, spec_fingerprint,
                decision, note, decided_ms)
             VALUES (?1, 'plan', ?2, ?3, ?4, 'approved', ?5, ?6)",
            params![id, plan.id, plan.content_hash, approved_spec, note, now],
        )
        .map_err(map_sqlite_err)?;
        tx.execute(
            "UPDATE plans SET state = 'approved', state_reason = NULL WHERE id = ?1",
            params![plan.id],
        )
        .map_err(map_sqlite_err)?;
        complete_stage_for(
            &tx,
            "SELECT id, workflow_mode FROM tasks WHERE (spec_id = ?1
                OR plan_id IN (SELECT id FROM plans WHERE spec_id = ?1))",
            spec_id,
            Stage::Plan,
        )?;
        let rec = tx
            .query_row(
                &format!("SELECT {APPROVAL_COLUMNS} FROM approvals WHERE id = ?1"),
                params![id],
                row_to_approval,
            )
            .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok(rec)
    }

    /// Current plan revision of a spec, if any.
    pub fn current_plan(&self, spec_id: &str) -> Result<Option<Plan>, AppError> {
        let conn = self.lock_conn()?;
        latest_plan(&conn, spec_id)
    }

    /// Plan revisions of a spec, newest first.
    pub fn plan_revisions(&self, spec_id: &str) -> Result<Vec<Plan>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PLAN_COLUMNS} FROM plans WHERE spec_id = ?1 ORDER BY revision DESC
                 LIMIT ?2"
            ))
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id, MAX_PLANS_RETURNED], row_to_plan)
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    /// Approval history of a spec and all its plan revisions, newest first.
    pub fn spec_approvals(&self, spec_id: &str) -> Result<Vec<ApprovalRecord>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {APPROVAL_COLUMNS} FROM approvals
                 WHERE (target_kind = 'spec' AND target_id = ?1)
                    OR (target_kind = 'plan' AND target_id IN
                        (SELECT id FROM plans WHERE spec_id = ?1))
                 ORDER BY decided_ms DESC, rowid DESC LIMIT ?2"
            ))
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id, MAX_APPROVALS_RETURNED], row_to_approval)
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    /// Approvals of one target of a workspace (others are not found).
    pub fn list_approvals(
        &self,
        workspace_id: &str,
        kind: ApprovalTargetKind,
        target_id: &str,
    ) -> Result<Vec<ApprovalRecord>, AppError> {
        validate_id("target", target_id)?;
        let conn = self.lock_conn()?;
        let found: bool = match kind {
            ApprovalTargetKind::Spec => conn.query_row(
                "SELECT 1 FROM specifications WHERE id = ?1 AND workspace_id = ?2",
                params![target_id, workspace_id],
                |_| Ok(()),
            ),
            ApprovalTargetKind::Plan => conn.query_row(
                "SELECT 1 FROM plans p JOIN specifications s ON s.id = p.spec_id
                 WHERE p.id = ?1 AND s.workspace_id = ?2",
                params![target_id, workspace_id],
                |_| Ok(()),
            ),
        }
        .optional()
        .map_err(map_sqlite_err)?
        .is_some();
        if !found {
            return Err(AppError::NotFound(format!("Approval target {target_id}")));
        }
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {APPROVAL_COLUMNS} FROM approvals WHERE target_kind = ?1 AND target_id = ?2
                 ORDER BY decided_ms DESC, rowid DESC LIMIT ?3"
            ))
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(
                params![kind.as_str(), target_id, MAX_APPROVALS_RETURNED],
                row_to_approval,
            )
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    /// Spec id of a plan revision of this workspace.
    pub fn plan_spec_id(&self, workspace_id: &str, plan_id: &str) -> Result<String, AppError> {
        validate_id("plan", plan_id)?;
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT p.spec_id FROM plans p JOIN specifications s ON s.id = p.spec_id
             WHERE p.id = ?1 AND s.workspace_id = ?2",
            params![plan_id, workspace_id],
            |r| r.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?
        .ok_or_else(|| AppError::NotFound(format!("Plan {plan_id}")))
    }

    /// Gate facts of one spec, given hashes just read from its files.
    pub fn spec_gate_facts(
        &self,
        spec_id: &str,
        disk_spec_hash: Option<String>,
        disk_plan_hash: Option<String>,
    ) -> Result<SpecGateFacts, AppError> {
        let conn = self.lock_conn()?;
        let (spec_key, spec_state): (String, String) = conn
            .query_row(
                "SELECT spec_key, state FROM specifications WHERE id = ?1",
                params![spec_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?
            .ok_or_else(|| AppError::NotFound(format!("Specification {spec_id}")))?;
        let plan = latest_plan(&conn, spec_id)?;
        let plan_approval = match &plan {
            Some(p) => active_approval(&conn, ApprovalTargetKind::Plan, &p.id)?.map(|a| (a.1, a.2)),
            None => None,
        };
        Ok(SpecGateFacts {
            spec_key,
            spec_state,
            disk_spec_hash,
            disk_plan_hash,
            spec_approval: active_approval(&conn, ApprovalTargetKind::Spec, spec_id)?.map(|a| a.1),
            plan,
            plan_approval,
            blocking_questions: blocking_keys(&conn, spec_id)?,
        })
    }

    /// Sets a task's workflow mode. Refused while the task has active runs
    /// (a running session is never altered retroactively).
    pub fn set_task_workflow_mode(
        &self,
        workspace_id: &str,
        task_id: &str,
        mode: WorkflowMode,
        expected_revision: i64,
    ) -> Result<TaskDetail, AppError> {
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, workspace_id, task_id)?;
            check_revision(head.revision, expected_revision)?;
            if active_run_count(&tx, task_id)? > 0 {
                return Err(AppError::InvalidInput(
                    "Finish or cancel the task's active runs before changing its workflow mode"
                        .into(),
                ));
            }
            tx.execute(
                "UPDATE tasks SET workflow_mode = ?2 WHERE id = ?1",
                params![task_id, mode.as_str()],
            )
            .map_err(map_sqlite_err)?;
            bump(&tx, task_id, expected_revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }

    /// Links a plan revision of the same workspace to a task (or unlinks).
    pub fn set_task_plan(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
        plan_id: Option<&str>,
    ) -> Result<TaskDetail, AppError> {
        if let Some(p) = plan_id {
            self.plan_spec_id(workspace_id, p)?;
        }
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, workspace_id, task_id)?;
            check_revision(head.revision, expected_revision)?;
            tx.execute(
                "UPDATE tasks SET plan_id = ?2 WHERE id = ?1",
                params![task_id, plan_id],
            )
            .map_err(map_sqlite_err)?;
            bump(&tx, task_id, expected_revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }

    /// Recorded stages of a task, in order.
    pub fn task_stages(
        &self,
        workspace_id: &str,
        task_id: &str,
    ) -> Result<Vec<StageRun>, AppError> {
        let conn = self.lock_conn()?;
        let exists: bool = conn
            .query_row(
                "SELECT 1 FROM tasks WHERE id = ?1 AND workspace_id = ?2",
                params![task_id, workspace_id],
                |_| Ok(()),
            )
            .optional()
            .map_err(map_sqlite_err)?
            .is_some();
        if !exists {
            return Err(AppError::NotFound(format!("Task {task_id}")));
        }
        let mut stmt = conn
            .prepare(
                "SELECT id, task_id, run_id, stage, state, skipped_reason, sequence, started_ms,
                    ended_ms
                 FROM stage_runs WHERE task_id = ?1 ORDER BY sequence LIMIT ?2",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![task_id, MAX_STAGES_RETURNED], |r| {
                let stage: String = r.get(3)?;
                let state: String = r.get(4)?;
                Ok(StageRun {
                    id: r.get(0)?,
                    task_id: r.get(1)?,
                    run_id: r.get(2)?,
                    stage: Stage::parse(&stage).unwrap_or(Stage::Implement),
                    state: StageState::parse(&state),
                    skipped_reason: r.get(5)?,
                    sequence: r.get(6)?,
                    started_ms: r.get::<_, i64>(7)?.max(0) as u64,
                    ended_ms: r.get::<_, Option<i64>>(8)?.map(|v| v.max(0) as u64),
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    /// The most recent task run of an agent session: (workspace id, task
    /// id, run id).
    pub fn task_run_for_session(
        &self,
        session_id: &str,
    ) -> Result<Option<(String, String, String)>, AppError> {
        validate_id("session", session_id)?;
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT t.workspace_id, t.id, r.id FROM task_runs r JOIN tasks t ON t.id = r.task_id
             WHERE r.session_id = ?1 ORDER BY r.started_ms DESC, r.rowid DESC LIMIT 1",
            params![session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    /// (workspace id, task id) of a task run.
    pub fn task_of_run(&self, run_id: &str) -> Result<Option<(String, String)>, AppError> {
        validate_id("run", run_id)?;
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT t.workspace_id, t.id FROM task_runs r JOIN tasks t ON t.id = r.task_id
             WHERE r.id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    /// The most recent task run linked to an agent session, if any:
    /// (workspace id, task id).
    pub fn task_for_session(&self, session_id: &str) -> Result<Option<(String, String)>, AppError> {
        validate_id("session", session_id)?;
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT t.workspace_id, t.id FROM task_runs r JOIN tasks t ON t.id = r.task_id
             WHERE r.session_id = ?1 ORDER BY r.started_ms DESC, r.rowid DESC LIMIT 1",
            params![session_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(map_sqlite_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed(svc: &StorageService, mode: &str) {
        let conn = svc.lock_conn().unwrap();
        conn.execute_batch(&format!(
            "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                 VALUES ('g1', 'W', NULL, 1, 1);
             INSERT INTO tasks (id, workspace_id, seq, stable_key, title, state, workflow_mode,
                 created_ms, updated_ms) VALUES ('t1', 'g1', 1, 'TASK-0001', 'T', 'running',
                 '{mode}', 1, 1);
             INSERT INTO task_runs (id, task_id, session_id, repo_id, state, started_ms)
                 VALUES ('r1', 't1', 'sess-1', 'repo', 'running', 1);"
        ))
        .unwrap();
    }

    fn review(svc: &StorageService, state: &str) {
        let mut conn = svc.lock_conn().unwrap();
        let tx = conn.transaction().unwrap();
        on_review_saved(&tx, "r1", state).unwrap();
        tx.commit().unwrap();
    }

    #[test]
    fn a_linked_review_records_and_updates_the_review_stage() {
        let svc = StorageService::open_in_memory().unwrap();
        seed(&svc, "plan_first");
        review(&svc, "running");
        let st = svc.task_stages("g1", "t1").unwrap();
        assert_eq!(st.len(), 1);
        assert_eq!(
            (st[0].stage, st[0].state),
            (Stage::Review, StageState::Running)
        );
        review(&svc, "done");
        let st = svc.task_stages("g1", "t1").unwrap();
        assert_eq!(st.len(), 1);
        assert_eq!(st[0].state, StageState::Completed);
        assert!(st[0].ended_ms.is_some());
        assert_eq!(
            svc.task_for_session("sess-1").unwrap(),
            Some(("g1".into(), "t1".into()))
        );
        assert_eq!(svc.task_for_session("other").unwrap(), None);
    }

    #[test]
    fn stages_outside_the_mode_are_never_recorded_and_rows_are_upserted() {
        let svc = StorageService::open_in_memory().unwrap();
        seed(&svc, "spec_lean");
        // Review is not part of spec_lean.
        review(&svc, "done");
        assert!(svc.task_stages("g1", "t1").unwrap().is_empty());
        let mut conn = svc.lock_conn().unwrap();
        let tx = conn.transaction().unwrap();
        tx.execute_batch("UPDATE tasks SET spec_id = 's1' WHERE id = 't1';")
            .unwrap();
        let sql = "SELECT id, workflow_mode FROM tasks WHERE spec_id = ?1";
        complete_stage_for(&tx, sql, "s1", Stage::Specify).unwrap();
        complete_stage_for(&tx, sql, "s1", Stage::Specify).unwrap();
        // Analyze is outside spec_lean: nothing recorded.
        complete_stage_for(&tx, sql, "s1", Stage::Analyze).unwrap();
        tx.commit().unwrap();
        drop(conn);
        let st = svc.task_stages("g1", "t1").unwrap();
        assert_eq!(st.len(), 1);
        assert_eq!(
            (st[0].stage, st[0].state),
            (Stage::Specify, StageState::Completed)
        );
    }

    #[test]
    fn approvals_go_with_their_spec_and_orphans_are_removed() {
        let svc = StorageService::open_in_memory().unwrap();
        let conn = svc.lock_conn().unwrap();
        conn.execute_batch(
            "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                 VALUES ('g1', 'W', NULL, 1, 1);
             INSERT INTO specifications (id, workspace_id, home_repo_id, spec_key, seq, title,
                 state, rel_dir, created_ms, updated_ms)
                 VALUES ('s1', 'g1', 'r', 'SPEC-001', 1, 'T', 'approved', 'd', 1, 1);
             INSERT INTO plans (id, spec_id, revision, content_hash, state, created_ms)
                 VALUES ('p1', 's1', 1, 'h', 'approved', 1);
             INSERT INTO approvals (id, target_kind, target_id, fingerprint, decision, decided_ms)
                 VALUES ('a1', 'spec', 's1', 'h', 'approved', 1),
                        ('a2', 'plan', 'p1', 'h', 'approved', 1),
                        ('a3', 'spec', 'gone', 'h', 'approved', 1);",
        )
        .unwrap();
        assert_eq!(delete_orphan_approvals(&conn).unwrap(), 1);
        conn.execute_batch("DELETE FROM specifications WHERE id = 's1';")
            .unwrap();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM approvals", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    #[test]
    fn direct_tasks_record_no_review_stage() {
        let svc = StorageService::open_in_memory().unwrap();
        seed(&svc, "direct");
        review(&svc, "done");
        assert!(svc.task_stages("g1", "t1").unwrap().is_empty());
    }

    #[test]
    fn notes_are_bounded_and_redacted() {
        assert_eq!(validate_note(Some("  ")).unwrap(), None);
        assert!(validate_note(Some(&"x".repeat(MAX_NOTE_CHARS + 1))).is_err());
        let secret = ["hun", "ter2"].concat();
        let key = ["pass", "word"].concat();
        let n = validate_note(Some(&format!("{key}={secret}")))
            .unwrap()
            .unwrap();
        assert!(!n.contains(&secret));
    }

    #[test]
    fn workflow_mode_round_trips_and_unknown_is_direct() {
        for m in [
            WorkflowMode::Direct,
            WorkflowMode::PlanFirst,
            WorkflowMode::SpecLean,
            WorkflowMode::SpecFull,
        ] {
            assert_eq!(WorkflowMode::parse(m.as_str()), m);
        }
        assert_eq!(WorkflowMode::parse("custom"), WorkflowMode::Direct);
        assert_eq!(WorkflowMode::SpecFull.stages().len(), Stage::ALL.len());
    }
}
