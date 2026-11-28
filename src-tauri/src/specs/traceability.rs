//! Requirement coverage from evidence (SC-10, spec-driven §11).
//!
//! [`compute_coverage`] is pure: requirements and acceptance criteria of the
//! current spec.md, evidence rows, waivers, the current spec.md hash and the
//! current tree id of each repository in, states out. Rules:
//!
//! - an AC is `verified` only with passing evidence whose fingerprint (tree
//!   id of its repository and spec.md hash) matches now; `failed` when the
//!   newest matching evidence failed; `stale` when evidence exists but none
//!   matches any more; `unverified` without evidence linked to it;
//! - `waived` / `not_applicable` come from waivers made for the current
//!   spec.md only; a waiver is never a pass;
//! - a requirement is `verified` only when every mandatory AC is verified
//!   (no mandatory AC = unverified);
//! - the metric is verified / applicable requirements; zero applicable is
//!   reported as N/A by the UI (never 100%).
//!
//! Evidence without a criterion key (a generic test pass) verifies nothing.

use std::collections::HashMap;

use serde::Serialize;

use super::files::SpecFileKind;
use super::get_spec;
use super::parser::{AcceptanceCriterion, Requirement};
use crate::error::AppError;
use crate::storage::{
    EvidenceInput, EvidenceKind, EvidenceResult, EvidenceRow, StorageService, WaiverKind, WaiverRow,
};
use crate::workspace::scope::{self, RepoScope};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CoverageState {
    Unverified,
    Verified,
    Failed,
    Stale,
    Waived,
    NotApplicable,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CriterionCoverage {
    pub key: String,
    pub requirement_key: Option<String>,
    pub text: String,
    pub mandatory: bool,
    pub state: CoverageState,
    /// Why the state is unverified or stale, when known.
    pub reason: Option<String>,
    /// Evidence rows linked to this criterion (newest first).
    pub evidence_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RequirementCoverage {
    pub key: String,
    pub text: String,
    pub state: CoverageState,
    pub criteria: Vec<CriterionCoverage>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CoverageSummary {
    /// Requirements not marked not-applicable.
    pub applicable: usize,
    pub verified: usize,
    pub failed: usize,
    pub stale: usize,
    pub waived: usize,
    pub unverified: usize,
    pub not_applicable: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Coverage {
    pub requirements: Vec<RequirementCoverage>,
    /// ACs that name no requirement (shown, never counted).
    pub unlinked_criteria: Vec<CriterionCoverage>,
    pub summary: CoverageSummary,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TraceabilityView {
    pub spec_id: String,
    pub spec_key: String,
    /// spec.md hash coverage was computed against (`None` without spec.md).
    pub spec_revision_hash: Option<String>,
    pub coverage: Coverage,
    pub evidence: Vec<EvidenceRow>,
    pub waivers: Vec<WaiverRow>,
    /// Current tree id per repository with evidence (`None`: not Git or gone).
    pub current_trees: HashMap<String, Option<String>>,
}

/// Key of the place an observation ran: the repository root, or one of its
/// linked worktrees.
pub fn location_key(repo_id: &str, location: Option<&str>) -> String {
    match location {
        None => repo_id.to_string(),
        Some(p) => format!("{repo_id}@{p}"),
    }
}

/// Current tree id of each location (`None`: not computable, or gone).
pub type Trees = HashMap<String, Option<String>>;

/// A `None` tree id on either side is never fresh.
fn fresh(e: &EvidenceRow, spec_hash: &str, trees: &Trees) -> bool {
    let Some(tree) = &e.tree_id else {
        return false;
    };
    e.spec_revision_hash == spec_hash
        && matches!(
            trees.get(&location_key(&e.repo_id, e.location.as_deref())),
            Some(Some(now)) if now == tree
        )
}

fn waiver_for<'a>(
    waivers: &'a [WaiverRow],
    spec_hash: &str,
    req: Option<&str>,
    ac: Option<&str>,
) -> Option<WaiverKind> {
    let hits: Vec<&'a WaiverRow> = waivers
        .iter()
        .filter(|w| w.spec_revision_hash == spec_hash)
        .filter(|w| {
            (req.is_some() && w.requirement_key.as_deref() == req)
                || (ac.is_some() && w.criterion_key.as_deref() == ac)
        })
        .collect();
    if hits.iter().any(|w| w.kind == WaiverKind::NotApplicable) {
        Some(WaiverKind::NotApplicable)
    } else if hits.is_empty() {
        None
    } else {
        Some(WaiverKind::Waived)
    }
}

fn criterion_state(
    ac: &AcceptanceCriterion,
    evidence: &[EvidenceRow],
    waivers: &[WaiverRow],
    spec_hash: &str,
    trees: &Trees,
) -> CriterionCoverage {
    // Newest first (as stored); stable on ties.
    let mut linked: Vec<&EvidenceRow> = evidence
        .iter()
        .filter(|e| e.criterion_key.as_deref() == Some(ac.key.as_str()))
        .collect();
    linked.sort_by_key(|e| std::cmp::Reverse(e.observed_ms));
    let waived = waiver_for(
        waivers,
        spec_hash,
        ac.requirement_key.as_deref(),
        Some(ac.key.as_str()),
    );
    let mut reason = None;
    // Rows that could never be fingerprinted only explain an unverified state.
    let usable: Vec<&&EvidenceRow> = linked.iter().filter(|e| e.tree_id.is_some()).collect();
    let state = match waived {
        Some(WaiverKind::NotApplicable) => CoverageState::NotApplicable,
        Some(WaiverKind::Waived) => CoverageState::Waived,
        None => match usable.iter().find(|e| fresh(e, spec_hash, trees)) {
            Some(e) if e.result == EvidenceResult::Pass => CoverageState::Verified,
            Some(_) => CoverageState::Failed,
            None if usable.is_empty() => {
                reason = linked.iter().find_map(|e| e.unverified_reason.clone());
                CoverageState::Unverified
            }
            None => {
                let newest = usable[0];
                let key = location_key(&newest.repo_id, newest.location.as_deref());
                reason = Some(
                    if newest.location.is_some() && trees.get(&key) == Some(&None) {
                        "worktree removed".to_string()
                    } else if newest.spec_revision_hash != spec_hash {
                        "spec.md changed since the evidence was recorded".to_string()
                    } else {
                        "files changed since the evidence was recorded".to_string()
                    },
                );
                CoverageState::Stale
            }
        },
    };
    CriterionCoverage {
        key: ac.key.clone(),
        requirement_key: ac.requirement_key.clone(),
        text: ac.text.clone(),
        mandatory: ac.mandatory,
        state,
        reason,
        evidence_ids: linked.iter().map(|e| e.id.clone()).collect(),
    }
}

/// Coverage of the current spec revision (see the module rules).
pub fn compute_coverage(
    requirements: &[Requirement],
    criteria: &[AcceptanceCriterion],
    evidence: &[EvidenceRow],
    waivers: &[WaiverRow],
    spec_hash: &str,
    trees: &Trees,
) -> Coverage {
    let mut summary = CoverageSummary::default();
    let mut out = Vec::with_capacity(requirements.len());
    for r in requirements {
        let acs: Vec<CriterionCoverage> = criteria
            .iter()
            .filter(|a| a.requirement_key.as_deref() == Some(r.key.as_str()))
            .map(|a| criterion_state(a, evidence, waivers, spec_hash, trees))
            .collect();
        let mandatory: Vec<&CriterionCoverage> = acs
            .iter()
            .filter(|a| a.mandatory && a.state != CoverageState::NotApplicable)
            .collect();
        let has = |s: CoverageState| mandatory.iter().any(|a| a.state == s);
        let state = match waiver_for(waivers, spec_hash, Some(r.key.as_str()), None) {
            Some(WaiverKind::NotApplicable) => CoverageState::NotApplicable,
            Some(WaiverKind::Waived) => CoverageState::Waived,
            None if mandatory.is_empty() => CoverageState::Unverified,
            None if mandatory.iter().all(|a| a.state == CoverageState::Verified) => {
                CoverageState::Verified
            }
            None if has(CoverageState::Failed) => CoverageState::Failed,
            None if has(CoverageState::Stale) => CoverageState::Stale,
            None if has(CoverageState::Unverified) => CoverageState::Unverified,
            // Only verified and waived ACs left: waived, not a pass.
            None => CoverageState::Waived,
        };
        match state {
            CoverageState::NotApplicable => summary.not_applicable += 1,
            CoverageState::Verified => summary.verified += 1,
            CoverageState::Failed => summary.failed += 1,
            CoverageState::Stale => summary.stale += 1,
            CoverageState::Waived => summary.waived += 1,
            CoverageState::Unverified => summary.unverified += 1,
        }
        out.push(RequirementCoverage {
            key: r.key.clone(),
            text: r.text.clone(),
            state,
            criteria: acs,
        });
    }
    summary.applicable = requirements.len() - summary.not_applicable;
    let unlinked_criteria = criteria
        .iter()
        .filter(|a| {
            a.requirement_key
                .as_deref()
                .is_none_or(|k| !requirements.iter().any(|r| r.key == k))
        })
        .map(|a| criterion_state(a, evidence, waivers, spec_hash, trees))
        .collect();
    Coverage {
        requirements: out,
        unlinked_criteria,
        summary,
    }
}

/// Current tree id of a workspace repository (`None`: not Git, or gone).
pub fn current_tree(storage: &StorageService, workspace_id: &str, repo_id: &str) -> Option<String> {
    let resolved = scope::resolve_scope(
        storage,
        &RepoScope {
            workspace_id: workspace_id.into(),
            repo_ids: vec![repo_id.into()],
            ..Default::default()
        },
    )
    .ok()?;
    let root = &resolved.repos.first()?.canonical_root;
    crate::git::review_tree_id(root, crate::git::ReviewDiffScope::WorkingTree).ok()
}

/// Current tree id of a location: the root, or a linked worktree that must
/// still exist and still belong to the repository (`repo_for_dir`).
pub fn current_location_tree(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    location: Option<&str>,
) -> Option<String> {
    current_location_tree_scoped(
        storage,
        workspace_id,
        repo_id,
        location,
        crate::git::ReviewDiffScope::WorkingTree,
    )
}

/// [`current_location_tree`] for a review scope (staged or working tree).
/// An empty location means the repository root.
pub fn current_location_tree_scoped(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    location: Option<&str>,
    review_scope: crate::git::ReviewDiffScope,
) -> Option<String> {
    let Some(path) = location.map(str::trim).filter(|p| !p.is_empty()) else {
        let resolved = scope::resolve_scope(
            storage,
            &RepoScope {
                workspace_id: workspace_id.into(),
                repo_ids: vec![repo_id.into()],
                ..Default::default()
            },
        )
        .ok()?;
        let root = &resolved.repos.first()?.canonical_root;
        return crate::git::review_tree_id(root, review_scope).ok();
    };
    let resolved = scope::resolve_scope(
        storage,
        &RepoScope {
            workspace_id: workspace_id.into(),
            repo_ids: vec![repo_id.into()],
            ..Default::default()
        },
    )
    .ok()?;
    let dir = std::path::Path::new(path);
    if !dir.is_dir() {
        return None;
    }
    let (repo, found) = resolved.repo_for_dir(dir).ok()??;
    if repo.id != repo_id {
        return None;
    }
    crate::git::review_tree_id(&found, review_scope).ok()
}

/// The current spec.md parse and hash of a spec of this workspace.
pub(crate) struct SpecNow {
    pub key: String,
    pub hash: Option<String>,
    pub requirements: Vec<Requirement>,
    pub criteria: Vec<AcceptanceCriterion>,
}

pub(crate) fn spec_now(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
) -> Result<SpecNow, AppError> {
    let d = get_spec(storage, workspace_id, spec_id)?;
    Ok(SpecNow {
        key: d.summary.spec_key.clone(),
        hash: d
            .files
            .iter()
            .find(|f| f.file == SpecFileKind::Spec)
            .map(|f| f.hash.clone()),
        requirements: d.requirements,
        criteria: d.acceptance_criteria,
    })
}

impl SpecNow {
    pub fn require_hash(&self) -> Result<&str, AppError> {
        self.hash
            .as_deref()
            .ok_or_else(|| AppError::InvalidInput(format!("{} has no spec.md", self.key)))
    }

    pub fn check_criteria(&self, keys: &[String]) -> Result<(), AppError> {
        for k in keys {
            if !self.criteria.iter().any(|a| &a.key == k) {
                return Err(AppError::InvalidInput(format!(
                    "{} is not an acceptance criterion of {} (current spec.md)",
                    k.chars().take(32).collect::<String>(),
                    self.key
                )));
            }
        }
        Ok(())
    }
}

/// Coverage, evidence and waivers of a spec, against disk now.
pub fn traceability_get(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
) -> Result<TraceabilityView, AppError> {
    let now = spec_now(storage, workspace_id, spec_id)?;
    let all = storage.list_all_evidence(spec_id)?;
    let waivers = storage.list_waivers(spec_id)?;
    let mut trees: Trees = HashMap::new();
    for e in &all {
        let key = location_key(&e.repo_id, e.location.as_deref());
        trees.entry(key).or_insert_with(|| {
            current_location_tree(storage, workspace_id, &e.repo_id, e.location.as_deref())
        });
    }
    let evidence = all.clone();
    let hash = now.hash.clone().unwrap_or_default();
    let coverage = compute_coverage(
        &now.requirements,
        &now.criteria,
        &all,
        &waivers,
        &hash,
        &trees,
    );
    let mut evidence = evidence;
    evidence.truncate(1_000);
    Ok(TraceabilityView {
        spec_id: spec_id.into(),
        spec_key: now.key,
        spec_revision_hash: now.hash,
        coverage,
        evidence,
        waivers,
        current_trees: trees,
    })
}

fn member_repo(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
) -> Result<(), AppError> {
    scope::resolve_scope(
        storage,
        &RepoScope {
            workspace_id: workspace_id.into(),
            repo_ids: vec![repo_id.into()],
            ..Default::default()
        },
    )
    .map(|_| ())
}

/// Manual evidence: a note is required; labelled `manual`, recorded by the
/// local user, fingerprinted with the repository's tree now.
pub fn add_manual_evidence(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    repo_id: &str,
    criterion_keys: &[String],
    result: EvidenceResult,
    note: &str,
) -> Result<Vec<EvidenceRow>, AppError> {
    let now = spec_now(storage, workspace_id, spec_id)?;
    now.check_criteria(criterion_keys)?;
    member_repo(storage, workspace_id, repo_id)?;
    if note.trim().is_empty() {
        return Err(AppError::InvalidInput(
            "Manual evidence needs a note saying what was checked".into(),
        ));
    }
    storage.insert_evidence(&EvidenceInput {
        spec_id: spec_id.into(),
        task_id: None,
        criterion_keys: criterion_keys.to_vec(),
        requirement_key: None,
        repo_id: repo_id.into(),
        run_id: None,
        kind: EvidenceKind::Manual,
        command_id: None,
        result,
        tree_id: current_tree(storage, workspace_id, repo_id),
        spec_revision_hash: now.require_hash()?.to_string(),
        output: None,
        note: Some(note.to_string()),
        recorded_by: "local_user".into(),
        location: None,
    })
}

pub fn link_evidence(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    evidence_id: &str,
    criterion_keys: &[String],
) -> Result<Vec<EvidenceRow>, AppError> {
    let now = spec_now(storage, workspace_id, spec_id)?;
    now.check_criteria(criterion_keys)?;
    storage.link_evidence(spec_id, evidence_id, criterion_keys)
}

pub fn waive(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    requirement_key: Option<&str>,
    criterion_key: Option<&str>,
    kind: WaiverKind,
    reason: &str,
) -> Result<WaiverRow, AppError> {
    let now = spec_now(storage, workspace_id, spec_id)?;
    if let Some(r) = requirement_key {
        if !now.requirements.iter().any(|x| x.key == r) {
            return Err(AppError::InvalidInput(format!(
                "{} is not a requirement of {}",
                r.chars().take(32).collect::<String>(),
                now.key
            )));
        }
    }
    if let Some(c) = criterion_key {
        now.check_criteria(&[c.to_string()])?;
    }
    storage.add_waiver(
        spec_id,
        requirement_key,
        criterion_key,
        kind,
        reason,
        now.require_hash()?,
    )
}
