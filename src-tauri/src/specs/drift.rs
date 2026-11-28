//! Drift propagation (SC-11; spec-driven §12, CE §9).
//!
//! Drift is computed from hashes on every call, never from file watchers:
//! the spec.md / plan.md hashes read now against their approvals, the
//! working tree id of each location against the tree an evidence row or a
//! review recorded, and the task repository's base ref resolved now against
//! the run's checkpoint base. [`compute_drift`] is pure; [`drift_get`]
//! gathers the facts. A dependency whose current value cannot be read is
//! reported stale (conservative). Nothing here changes requirements or
//! approvals: approvals are superseded by SC-06 as before, and the items
//! only name the remediation (re-approve, re-run validation, re-review).

use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use super::traceability::current_location_tree;
use super::workflow::fresh_hashes;
use crate::error::AppError;
use crate::storage::{ApprovalTargetKind, StorageService, TaskDetail, WorkflowMode};
use crate::workspace::scope::{self, RepoScope};

pub mod reason {
    pub const REQUIREMENTS_CHANGED: &str = "requirements_changed";
    pub const SPEC_MISSING: &str = "spec_missing";
    pub const PLAN_CHANGED: &str = "plan_changed";
    pub const PLAN_MISSING: &str = "plan_missing";
    pub const SOURCE_CHANGED: &str = "source_changed";
    pub const SOURCE_UNKNOWN: &str = "source_unknown";
    pub const BASE_CHANGED: &str = "base_changed";
    pub const BASE_UNKNOWN: &str = "base_unknown";
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Remediation {
    ReApprove,
    ReRunValidation,
    ReReview,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DriftEntity {
    Spec,
    Plan,
    Task,
    Evidence,
    Review,
    Run,
}

/// One stale dependency.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DriftItem {
    pub entity: DriftEntity,
    pub id: String,
    /// Short human label (`SPEC-001`, `plan r3`, `T-4`, ...).
    pub label: String,
    /// One of [`reason`].
    pub reason: String,
    pub detail: String,
    pub remediation: Remediation,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", tag = "kind", content = "id")]
pub enum DriftTarget {
    Spec(String),
    Task(String),
}

#[derive(Debug, Clone, Default)]
pub struct PlanFacts {
    pub plan_id: String,
    pub revision: i64,
    pub disk_hash: Option<String>,
    /// Any plan approval of this spec was ever recorded.
    pub ever_approved: bool,
    /// Active approval: (plan.md fingerprint, spec.md fingerprint).
    pub approved: Option<(String, Option<String>)>,
}

#[derive(Debug, Clone, Default)]
pub struct SpecFacts {
    pub spec_id: String,
    pub spec_key: String,
    pub disk_hash: Option<String>,
    pub ever_approved: bool,
    /// Active spec approval fingerprint.
    pub approved_hash: Option<String>,
    pub plan: Option<PlanFacts>,
}

#[derive(Debug, Clone, Default)]
pub struct TaskFacts {
    pub task_id: String,
    pub key: String,
    pub spec_mode: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TreeFact {
    pub id: String,
    pub label: String,
    pub recorded_tree: Option<String>,
    /// `None`: could not be computed now (location gone, not Git).
    pub current_tree: Option<String>,
    /// Evidence only: bound to the spec.md hash read now.
    pub spec_current: bool,
}

#[derive(Debug, Clone, Default)]
pub struct BaseFact {
    pub run_id: String,
    pub label: String,
    pub base_ref: String,
    pub checkpoint_base: Option<String>,
    /// The base ref resolved now (`None`: not resolvable).
    pub resolved: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DriftFacts {
    pub spec: Option<SpecFacts>,
    pub tasks: Vec<TaskFacts>,
    pub evidence: Vec<TreeFact>,
    pub reviews: Vec<TreeFact>,
    pub bases: Vec<BaseFact>,
}

fn item(
    entity: DriftEntity,
    id: &str,
    label: &str,
    reason: &str,
    detail: String,
    remediation: Remediation,
) -> DriftItem {
    DriftItem {
        entity,
        id: id.into(),
        label: label.into(),
        reason: reason.into(),
        detail,
        remediation,
    }
}

/// The stale dependencies implied by `facts` (pure).
pub fn compute_drift(facts: &DriftFacts) -> Vec<DriftItem> {
    let mut out = Vec::new();
    let mut spec_changed = false;
    let mut plan_stale = false;
    if let Some(s) = &facts.spec {
        if s.ever_approved {
            let valid = s.disk_hash.is_some() && s.approved_hash == s.disk_hash;
            if !valid {
                spec_changed = true;
                let (why, detail) = if s.disk_hash.is_none() {
                    (
                        reason::SPEC_MISSING,
                        format!("{}: spec.md is missing or unreadable", s.spec_key),
                    )
                } else {
                    (
                        reason::REQUIREMENTS_CHANGED,
                        format!("{}: spec.md differs from the approved revision", s.spec_key),
                    )
                };
                out.push(item(
                    DriftEntity::Spec,
                    &s.spec_id,
                    &s.spec_key,
                    why,
                    detail,
                    Remediation::ReApprove,
                ));
            }
        }
        if let Some(p) = s.plan.as_ref().filter(|p| p.ever_approved) {
            let valid = match &p.approved {
                Some((fp, spec_fp)) => {
                    p.disk_hash.as_deref() == Some(fp.as_str())
                        && spec_fp.is_some()
                        && spec_fp.as_deref() == s.disk_hash.as_deref()
                        && !spec_changed
                }
                None => false,
            };
            if !valid {
                plan_stale = true;
                let label = format!("{} plan r{}", s.spec_key, p.revision);
                let approved_fp = p.approved.as_ref().map(|a| a.0.as_str());
                let (why, detail) = if spec_changed {
                    (
                        reason::REQUIREMENTS_CHANGED,
                        "the requirements it was approved against changed",
                    )
                } else if p.disk_hash.is_none() {
                    (reason::PLAN_MISSING, "plan.md is missing")
                } else if approved_fp.is_some() && approved_fp == p.disk_hash.as_deref() {
                    (
                        reason::REQUIREMENTS_CHANGED,
                        "spec.md differs from the revision it was approved against",
                    )
                } else {
                    (
                        reason::PLAN_CHANGED,
                        "plan.md differs from the approved revision",
                    )
                };
                out.push(item(
                    DriftEntity::Plan,
                    &p.plan_id,
                    &label,
                    why,
                    format!("{label}: {detail}"),
                    Remediation::ReApprove,
                ));
            }
        }
    }
    for t in facts.tasks.iter().filter(|t| t.spec_mode) {
        let key = facts
            .spec
            .as_ref()
            .map(|s| s.spec_key.as_str())
            .unwrap_or("spec");
        if spec_changed {
            out.push(item(
                DriftEntity::Task,
                &t.task_id,
                &t.key,
                reason::REQUIREMENTS_CHANGED,
                format!("{}: gates need {key} approved again", t.key),
                Remediation::ReApprove,
            ));
        } else if plan_stale {
            out.push(item(
                DriftEntity::Task,
                &t.task_id,
                &t.key,
                reason::PLAN_CHANGED,
                format!("{}: gates need the plan of {key} approved again", t.key),
                Remediation::ReApprove,
            ));
        }
    }
    for e in &facts.evidence {
        let (why, detail) = if !e.spec_current {
            (
                reason::REQUIREMENTS_CHANGED,
                "recorded for an earlier spec.md",
            )
        } else {
            match (&e.recorded_tree, &e.current_tree) {
                (Some(a), Some(b)) if a == b => continue,
                (Some(_), Some(_)) => (
                    reason::SOURCE_CHANGED,
                    "the files changed since it was observed",
                ),
                _ => (
                    reason::SOURCE_UNKNOWN,
                    "the observed files can no longer be compared",
                ),
            }
        };
        out.push(item(
            DriftEntity::Evidence,
            &e.id,
            &e.label,
            why,
            format!("{}: {detail}", e.label),
            Remediation::ReRunValidation,
        ));
    }
    for r in &facts.reviews {
        let (why, detail) = match (&r.recorded_tree, &r.current_tree) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(_), Some(_)) => (
                reason::SOURCE_CHANGED,
                "outdated: the files changed since the review",
            ),
            _ => (
                reason::SOURCE_UNKNOWN,
                "the reviewed files can no longer be compared",
            ),
        };
        out.push(item(
            DriftEntity::Review,
            &r.id,
            &r.label,
            why,
            format!("{}: {detail}", r.label),
            Remediation::ReReview,
        ));
    }
    for b in &facts.bases {
        let (why, detail) = match (&b.checkpoint_base, &b.resolved) {
            (Some(a), Some(now)) if now.starts_with(a.as_str()) || a.starts_with(now.as_str()) => {
                continue
            }
            (Some(_), Some(now)) => (
                reason::BASE_CHANGED,
                format!(
                    "{} now resolves to {}; diff reviews are stale",
                    b.base_ref,
                    &now[..now.len().min(12)]
                ),
            ),
            _ => (
                reason::BASE_UNKNOWN,
                format!("{} could not be compared with the run's base", b.base_ref),
            ),
        };
        out.push(item(
            DriftEntity::Run,
            &b.run_id,
            &b.label,
            why,
            format!("{}: {detail}", b.label),
            Remediation::ReReview,
        ));
    }
    out
}

/// Spec facts from the files on disk now (native specs are re-indexed,
/// which applies SC-06's supersede rules first).
fn spec_facts(storage: &StorageService, ws: &str, spec_id: &str) -> Result<SpecFacts, AppError> {
    let summary = storage.spec_summary(ws, spec_id)?;
    let (spec_hash, plan_hash) = fresh_hashes(storage, ws, spec_id)?;
    let gate = storage.spec_gate_facts(spec_id, spec_hash.clone(), plan_hash.clone())?;
    let history = storage.spec_approvals(spec_id)?;
    let approved = |k: ApprovalTargetKind| {
        history
            .iter()
            .any(|a| a.target_kind == k && a.decision == "approved")
    };
    let plan = gate.plan.as_ref().map(|p| PlanFacts {
        plan_id: p.id.clone(),
        revision: p.revision,
        disk_hash: plan_hash.clone(),
        ever_approved: approved(ApprovalTargetKind::Plan),
        approved: gate.plan_approval.clone(),
    });
    Ok(SpecFacts {
        spec_id: spec_id.into(),
        spec_key: summary.spec_key,
        disk_hash: spec_hash,
        ever_approved: approved(ApprovalTargetKind::Spec),
        approved_hash: gate.spec_approval,
        plan,
    })
}

/// Newest evidence per (location, criterion / requirement, command) of the
/// spec, optionally only that of one task.
fn evidence_facts(
    storage: &StorageService,
    ws: &str,
    spec_id: &str,
    spec_hash: Option<&str>,
    task: Option<&TaskDetail>,
) -> Result<Vec<TreeFact>, AppError> {
    let rows = storage.list_all_evidence(spec_id)?;
    let runs: BTreeSet<&str> = task
        .map(|t| t.runs.iter().map(|r| r.id.as_str()).collect())
        .unwrap_or_default();
    let mut seen = BTreeSet::new();
    let mut trees: HashMap<String, Option<String>> = HashMap::new();
    let mut out = Vec::new();
    for e in rows {
        if let Some(t) = task {
            let mine = e.task_id.as_deref() == Some(t.summary.id.as_str())
                || e.run_id.as_deref().is_some_and(|r| runs.contains(r));
            if !mine {
                continue;
            }
        }
        let key = (
            e.repo_id.clone(),
            e.location.clone(),
            e.criterion_key.clone().or(e.requirement_key.clone()),
            e.command_id.clone(),
        );
        if !seen.insert(key) {
            continue;
        }
        let loc = super::traceability::location_key(&e.repo_id, e.location.as_deref());
        let current = trees
            .entry(loc)
            .or_insert_with(|| {
                current_location_tree(storage, ws, &e.repo_id, e.location.as_deref())
            })
            .clone();
        let target = e
            .criterion_key
            .clone()
            .or(e.requirement_key.clone())
            .unwrap_or_else(|| "unlinked".into());
        out.push(TreeFact {
            id: e.id.clone(),
            label: format!(
                "Evidence {target} ({})",
                e.command_id.as_deref().unwrap_or(e.kind.as_str())
            ),
            recorded_tree: e.tree_id.clone(),
            current_tree: current,
            spec_current: spec_hash == Some(e.spec_revision_hash.as_str()),
        });
        if out.len() >= 200 {
            break;
        }
    }
    Ok(out)
}

/// The newest uncommitted review of each of the task's runs.
fn review_facts(storage: &StorageService, task: &TaskDetail) -> Result<Vec<TreeFact>, AppError> {
    let ws = &task.summary.workspace_id;
    let mut out = Vec::new();
    for run in &task.runs {
        let Some(rec) = storage.latest_review_for_task_run(&run.id)? else {
            continue;
        };
        if rec.run.approval.is_some() || rec.run.pull.is_some() || rec.run.status != "done" {
            continue;
        }
        // The reviewed scope (staged / working tree) in the run's session
        // worktree; the root only when no workdir was recorded.
        let current = super::traceability::current_location_tree_scoped(
            storage,
            ws,
            &run.repo_id,
            rec.run.workdir.as_deref(),
            rec.run.scope,
        );
        out.push(TreeFact {
            id: rec.run.review_session_id.clone(),
            label: format!("Review of {} (round {})", run.repo_id, rec.run.round),
            recorded_tree: rec.run.tree_id.clone(),
            current_tree: current,
            spec_current: true,
        });
    }
    Ok(out)
}

/// The base of the newest run per repository against the task's base ref.
fn base_facts(storage: &StorageService, task: &TaskDetail) -> Vec<BaseFact> {
    let ws = &task.summary.workspace_id;
    let mut done = BTreeSet::new();
    let mut out = Vec::new();
    for run in &task.runs {
        if !done.insert(run.repo_id.clone()) {
            continue;
        }
        let Some(base_ref) = task
            .repos
            .iter()
            .find(|r| r.repo_id == run.repo_id)
            .and_then(|r| r.base_ref.clone())
        else {
            continue;
        };
        let resolved = scope::resolve_scope(
            storage,
            &RepoScope {
                workspace_id: ws.clone(),
                repo_ids: vec![run.repo_id.clone()],
                ..Default::default()
            },
        )
        .ok()
        .and_then(|r| r.repos.into_iter().next())
        .and_then(|r| crate::git::resolve_commit(&r.canonical_root, &base_ref));
        out.push(BaseFact {
            run_id: run.id.clone(),
            label: format!("Run in {}", run.repo_id),
            base_ref,
            checkpoint_base: run.checkpoint_base.clone(),
            resolved,
        });
    }
    out
}

/// Drift of a spec (its approvals, plan, linked tasks and evidence) or of a
/// task (its spec and plan, its evidence, its runs' reviews and bases).
pub fn drift_get(
    storage: &StorageService,
    workspace_id: &str,
    target: &DriftTarget,
) -> Result<Vec<DriftItem>, AppError> {
    let mut facts = DriftFacts::default();
    match target {
        DriftTarget::Spec(spec_id) => {
            let s = spec_facts(storage, workspace_id, spec_id)?;
            for t in storage.spec_linked_tasks(spec_id)? {
                let d = storage.get_task(workspace_id, &t.id)?;
                facts.tasks.push(TaskFacts {
                    task_id: d.summary.id.clone(),
                    key: d.summary.stable_key.clone(),
                    spec_mode: WorkflowMode::parse(&d.summary.workflow_mode)
                        != WorkflowMode::Direct,
                });
            }
            facts.evidence =
                evidence_facts(storage, workspace_id, spec_id, s.disk_hash.as_deref(), None)?;
            facts.spec = Some(s);
        }
        DriftTarget::Task(task_id) => {
            let task = storage.get_task(workspace_id, task_id)?;
            if let Some(spec_id) = &task.spec_id {
                match spec_facts(storage, workspace_id, spec_id) {
                    Ok(s) => {
                        facts.evidence = evidence_facts(
                            storage,
                            workspace_id,
                            spec_id,
                            s.disk_hash.as_deref(),
                            Some(&task),
                        )?;
                        facts.spec = Some(s);
                    }
                    Err(AppError::NotFound(_)) => {}
                    Err(e) => return Err(e),
                }
                facts.tasks.push(TaskFacts {
                    task_id: task.summary.id.clone(),
                    key: task.summary.stable_key.clone(),
                    spec_mode: WorkflowMode::parse(&task.summary.workflow_mode)
                        != WorkflowMode::Direct,
                });
            }
            facts.reviews = review_facts(storage, &task)?;
            facts.bases = base_facts(storage, &task);
        }
    }
    Ok(compute_drift(&facts))
}

#[cfg(test)]
#[path = "drift_tests.rs"]
mod tests;
