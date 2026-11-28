//! Stage context packages for tasks (SC-09; spec-driven §9, CE §9).
//!
//! [`plan_task_context`] turns a task and a stage into a retrieval request
//! plus mandatory spec evidence: the linked spec's requirement lines (the
//! task's linked keys, or every requirement when none are linked) and the
//! acceptance-criterion lines of those requirements. The lines are sliced
//! from spec.md as read now, secret-checked, and carried as ordinary
//! evidence (`kind: spec`) so preview and render re-validate them against
//! disk like any other item. The retrieval scope is the task's repositories
//! only; the spec's home repository is added to the package for its spec
//! lines alone (never searched) when it is not one of them.
//!
//! Items are single lines: the SC-04 parser has no continuation lines, so
//! the item line is the requirement / AC text in full.

use serde::{Deserialize, Serialize};

use super::files::SpecFileKind;
use super::{get_spec, parser, resolve_home};
use crate::context::indexer::{head_oid, read_text_checked};
use crate::context::retrieve::{
    contains_secret, reason, slice_lines, spec_line_evidence, ContextEvidence, ContextPurpose,
    ContextRequest, ContextStrategy, TaskContextMeta, MAX_REQUEST_QUERY_CHARS,
};
use crate::error::AppError;
use crate::storage::{SpecState, StorageService, TaskDetail, WorkflowMode};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskStage {
    Specify,
    Plan,
    Implement,
    Validate,
    Review,
    Converge,
}

impl TaskStage {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Specify => "specify",
            Self::Plan => "plan",
            Self::Implement => "implement",
            Self::Validate => "validate",
            Self::Review => "review",
            Self::Converge => "converge",
        }
    }

    /// The CE purpose each stage retrieves for (CE §9).
    pub fn purpose(self) -> ContextPurpose {
        match self {
            Self::Specify | Self::Plan => ContextPurpose::Research,
            Self::Implement => ContextPurpose::Implement,
            Self::Validate => ContextPurpose::Validate,
            Self::Review => ContextPurpose::Review,
            Self::Converge => ContextPurpose::Handoff,
        }
    }

    /// Stages that add the working-tree diff of the task's active run.
    pub fn wants_diff(self) -> bool {
        matches!(self, Self::Implement | Self::Review)
    }
}

/// Everything the command layer needs to run the retrieval.
#[derive(Debug, Clone)]
pub struct TaskContextPlan {
    pub request: ContextRequest,
    pub spec_items: Vec<ContextEvidence>,
    /// Repositories that hold spec items only (not searched).
    pub spec_heads: Vec<(String, Option<String>)>,
    pub meta: TaskContextMeta,
    pub warnings: Vec<String>,
}

fn push_query(q: &mut String, text: &str) {
    if q.chars().count() >= MAX_REQUEST_QUERY_CHARS {
        return;
    }
    if !q.is_empty() {
        q.push('\n');
    }
    q.push_str(text);
    if q.chars().count() > MAX_REQUEST_QUERY_CHARS {
        *q = q.chars().take(MAX_REQUEST_QUERY_CHARS).collect();
    }
}

/// Builds the request and the mandatory spec items for `stage` of a task.
pub fn plan_task_context(
    storage: &StorageService,
    task: &TaskDetail,
    stage: TaskStage,
    budget_tokens: Option<usize>,
    strategy: ContextStrategy,
    op_id: Option<String>,
) -> Result<TaskContextPlan, AppError> {
    let ws = &task.summary.workspace_id;
    let mut warnings = Vec::new();
    let mut query = String::new();
    push_query(&mut query, &task.summary.title);
    if !task.description.trim().is_empty() {
        push_query(&mut query, &task.description);
    }
    let mut meta = TaskContextMeta {
        task_id: task.summary.id.clone(),
        stage: stage.as_str().into(),
        spec_id: task.spec_id.clone(),
        spec_revision_hash: None,
        plan_revision_hash: None,
        requirement_ids: Vec::new(),
        spec_approved: false,
    };
    let mut spec_items = Vec::new();
    let mut spec_heads = Vec::new();
    let spec_mode = WorkflowMode::parse(&task.summary.workflow_mode) != WorkflowMode::Direct;

    if let Some(spec_id) = &task.spec_id {
        let d = get_spec(storage, ws, spec_id)?;
        let key = d.summary.spec_key.clone();
        meta.plan_revision_hash = storage.current_plan(spec_id)?.map(|p| p.content_hash);
        let home = resolve_home(storage, ws, &d.summary.home_repo_id)?;
        let rel = format!("{}/{}", d.summary.rel_dir, SpecFileKind::Spec.as_str());
        match read_text_checked(&home.root, &rel) {
            Err(_) => warnings.push(format!(
                "spec_unreadable: spec.md of {key} could not be read as text; no requirements were included"
            )),
            Ok(text) => {
                let hash = super::files::sha256_hex(text.as_bytes());
                let approved = d.summary.state == SpecState::Approved
                    && d.files
                        .iter()
                        .any(|f| f.file == SpecFileKind::Spec && f.hash == hash);
                meta.spec_approved = approved;
                if !approved {
                    warnings.push(format!(
                        "spec_not_approved: {key} is {} (not approved for this spec.md); \
                         its requirements are a draft",
                        d.summary.state.as_str()
                    ));
                }
                meta.spec_revision_hash = Some(hash);
                let parsed = parser::parse_spec(&text);
                let linked: Vec<&String> = task.requirement_keys.iter().collect();
                for k in &linked {
                    if !parsed.requirements.iter().any(|r| &&r.key == k) {
                        warnings.push(format!(
                            "requirement_missing: {k} is no longer in spec.md of {key}"
                        ));
                    }
                }
                let reqs: Vec<&parser::Requirement> = parsed
                    .requirements
                    .iter()
                    .filter(|r| linked.is_empty() || linked.contains(&&r.key))
                    .collect();
                if linked.is_empty() && !reqs.is_empty() {
                    warnings.push(format!(
                        "requirements_unlinked: the task links no requirement; all {} \
                         requirements of {key} are included",
                        reqs.len()
                    ));
                }
                let home_id = d.summary.home_repo_id.clone();
                let mut add = |line: u32, item_key: &str, item_text: &str, why: &str| {
                    let Some(body) = slice_lines(&text, line as i64, line as i64) else {
                        return;
                    };
                    if contains_secret(&body) {
                        warnings.push(format!(
                            "spec_item_excluded: {item_key} looks like it contains a secret"
                        ));
                        return;
                    }
                    push_query(&mut query, item_text);
                    spec_items.push(spec_line_evidence(
                        &home_id, &rel, line as i64, &body, why,
                    ));
                };
                for r in &reqs {
                    add(r.line, &r.key, &r.text, reason::REQUIRED_REQUIREMENT);
                    meta.requirement_ids.push(r.key.clone());
                }
                for ac in &parsed.acceptance {
                    let applies = match &ac.requirement_key {
                        Some(rk) => reqs.iter().any(|r| &r.key == rk),
                        None => linked.is_empty(),
                    };
                    if applies {
                        add(ac.line, &ac.key, &ac.text, reason::REQUIRED_ACCEPTANCE);
                    }
                }
                if !task.summary.repo_ids.contains(&home_id) && !spec_items.is_empty() {
                    spec_heads.push((home_id, head_oid(&home.root)));
                }
            }
        }
    } else if spec_mode {
        warnings.push(
            "spec_missing: the task is in a spec mode but links no spec; no requirements were included"
                .into(),
        );
    }

    let include_diff = stage.wants_diff() && task.runs.iter().any(|r| r.state.is_active());
    if stage.wants_diff() && !include_diff {
        warnings.push("no_active_run: no active run, so no working-tree diff was added".into());
    }
    Ok(TaskContextPlan {
        request: ContextRequest {
            workspace_id: ws.clone(),
            // Repositories marked out of scope (SC-12) are not searched, and
            // so take no part in declared-edge expansion either.
            repo_ids: task
                .summary
                .repo_ids
                .iter()
                .filter(|id| {
                    !task
                        .repos
                        .iter()
                        .any(|r| &r.repo_id == *id && r.out_of_scope_reason.is_some())
                })
                .cloned()
                .collect(),
            task_id: Some(task.summary.id.clone()),
            purpose: stage.purpose(),
            query,
            budget_tokens,
            strategy,
            explicit_paths: Vec::new(),
            include_diff,
            op_id,
        },
        spec_items,
        spec_heads,
        meta,
        warnings,
    })
}

/// Replaces the task's requirement links after checking every key against
/// the linked spec's current spec.md (re-read from disk).
pub fn set_task_requirements(
    storage: &StorageService,
    workspace_id: &str,
    task_id: &str,
    expected_revision: i64,
    keys: &[String],
) -> Result<TaskDetail, AppError> {
    let task = storage.get_task(workspace_id, task_id)?;
    if !keys.is_empty() {
        let spec_id = task.spec_id.as_deref().ok_or_else(|| {
            AppError::InvalidInput("Link a spec to the task before choosing requirements".into())
        })?;
        let d = get_spec(storage, workspace_id, spec_id)?;
        for k in keys {
            if !d.requirements.iter().any(|r| &r.key == k) {
                return Err(AppError::InvalidInput(format!(
                    "{} is not a requirement of {} (current spec.md)",
                    k.chars().take(32).collect::<String>(),
                    d.summary.spec_key
                )));
            }
        }
    }
    storage.set_task_requirements(workspace_id, task_id, expected_revision, keys)
}

/// The linked worktree of `repo_id` that `dir` is in (`None` for the root
/// itself, a foreign directory, or a repository outside the workspace).
pub fn run_worktree(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    dir: &std::path::Path,
) -> Option<std::path::PathBuf> {
    let resolved = crate::workspace::scope::resolve_scope(
        storage,
        &crate::workspace::scope::RepoScope {
            workspace_id: workspace_id.into(),
            repo_ids: vec![repo_id.into()],
            ..Default::default()
        },
    )
    .ok()?;
    let (repo, found) = resolved.repo_for_dir(dir).ok()??;
    (repo.id == repo_id && found != repo.canonical_root).then_some(found)
}
