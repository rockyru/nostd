//! Stage context packages for tasks (SC-09) on real temp folders.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use tempfile::TempDir;

use super::files::SpecFileKind;
use super::stage_context::{plan_task_context, set_task_requirements, TaskStage};
use super::workflow::approve_spec;
use super::{create_spec, get_spec, save_spec_file, transition_spec, SpecDetail};
use crate::context::db::ContextDb;
use crate::context::package::ContextManifest;
use crate::context::package::PreviewStatus;
use crate::context::retrieve::{
    reason, ContextPurpose, ContextStrategy, EvidenceKind, RetrievalRoot,
};
use crate::context::service::ContextService;
use crate::error::AppError;
use crate::storage::{SpecState, StorageService, TaskDetail, WorkflowMode};
use crate::workspace::scope::{resolve_scope, RepoScope};

struct Fx {
    svc: StorageService,
    ctx: ContextService,
    _tmp: TempDir,
    base: PathBuf,
    ws: String,
    api: String,
    web: String,
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir(base.join("api")).unwrap();
    fs::create_dir(base.join("web")).unwrap();
    fs::write(base.join("api/AGENTS.md"), "# Rules\nUse typed IPC.\n").unwrap();
    fs::write(
        base.join("web/login.ts"),
        "export function loginPage() { return 'login'; }\n",
    )
    .unwrap();
    let svc = StorageService::open_in_memory().unwrap();
    let g = svc.create_workspace_group("W").unwrap();
    svc.add_repo_to_workspace_group(&g.id, base.join("api").to_str().unwrap(), "api")
        .unwrap();
    let g = svc
        .add_repo_to_workspace_group(&g.id, base.join("web").to_str().unwrap(), "web")
        .unwrap();
    let id = |name: &str| {
        g.repos
            .iter()
            .find(|r| r.name == name)
            .unwrap()
            .workspace_id
            .clone()
    };
    Fx {
        api: id("api"),
        web: id("web"),
        ws: g.id.clone(),
        svc,
        ctx: ContextService::new(ContextDb::open_in_memory().unwrap(), Arc::new(|_| {})),
        base,
        _tmp: tmp,
    }
}

const SPEC: &str = "# Login

## Functional requirements

- REQ-001: Users can log in with a password.
- REQ-002: Users can reset the password.

## Acceptance criteria

- AC-001 (REQ-001): Given a user, when they log in, then they see the home page.
- AC-002 (REQ-002): Given a user, when they reset, then they get a mail.
";

fn hash_of(d: &SpecDetail) -> String {
    d.files
        .iter()
        .find(|f| f.file == SpecFileKind::Spec)
        .unwrap()
        .hash
        .clone()
}

fn spec(f: &Fx, approved: bool) -> SpecDetail {
    let d = create_spec(&f.svc, &f.ws, &f.api, "Login").unwrap();
    let d = save_spec_file(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecFileKind::Spec,
        SPEC,
        Some(&hash_of(&d)),
        None,
    )
    .unwrap();
    if !approved {
        return d;
    }
    let d = transition_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecState::AwaitingApproval,
        d.summary.current_revision,
    )
    .unwrap();
    approve_spec(&f.svc, &f.ws, &d.summary.id, &hash_of(&d), None).unwrap()
}

fn task(f: &Fx, spec_id: &str, mode: WorkflowMode) -> TaskDetail {
    let scope = resolve_scope(
        &f.svc,
        &RepoScope {
            workspace_id: f.ws.clone(),
            repo_ids: vec![f.api.clone()],
            ..Default::default()
        },
    )
    .unwrap();
    let t = f
        .svc
        .create_task(&scope, "Login page", "Build the login page")
        .unwrap();
    let t = f
        .svc
        .set_task_spec(&f.ws, &t.summary.id, t.summary.revision, Some(spec_id))
        .unwrap();
    f.svc
        .set_task_workflow_mode(&f.ws, &t.summary.id, mode, t.summary.revision)
        .unwrap()
}

fn build(
    f: &Fx,
    t: &TaskDetail,
    stage: TaskStage,
    budget: Option<usize>,
) -> Result<ContextManifest, AppError> {
    let t = f.svc.get_task(&f.ws, &t.summary.id).unwrap();
    let plan = plan_task_context(&f.svc, &t, stage, budget, ContextStrategy::Balanced, None)?;
    let resolved = crate::commands::context::resolve_request_roots(&f.svc, &plan.request)?;
    let roots: Vec<RetrievalRoot> = resolved
        .into_iter()
        .map(|r| RetrievalRoot {
            diff_root: None,
            repo_id: r.repo_id,
            canonical_root: r.canonical_root,
            diagnostics: None,
            ..Default::default()
        })
        .collect();
    f.ctx.retrieve_task(
        &roots,
        &plan.request,
        &plan.spec_items,
        &plan.spec_heads,
        plan.meta,
        plan.warnings,
    )
}

fn spec_reasons(m: &ContextManifest) -> Vec<String> {
    m.body
        .evidence
        .iter()
        .filter(|e| e.kind == EvidenceKind::Spec)
        .flat_map(|e| e.reason_codes.clone())
        .collect()
}

#[test]
fn stages_map_to_purposes() {
    assert_eq!(TaskStage::Specify.purpose(), ContextPurpose::Research);
    assert_eq!(TaskStage::Plan.purpose(), ContextPurpose::Research);
    assert_eq!(TaskStage::Implement.purpose(), ContextPurpose::Implement);
    assert_eq!(TaskStage::Validate.purpose(), ContextPurpose::Validate);
    assert_eq!(TaskStage::Review.purpose(), ContextPurpose::Review);
    assert_eq!(TaskStage::Converge.purpose(), ContextPurpose::Handoff);
}

#[test]
fn linked_requirement_texts_are_mandatory_and_ordered() {
    let f = fx();
    let d = spec(&f, true);
    let t = task(&f, &d.summary.id, WorkflowMode::SpecLean);
    let t = set_task_requirements(
        &f.svc,
        &f.ws,
        &t.summary.id,
        t.summary.revision,
        &["REQ-001".into()],
    )
    .unwrap();
    assert_eq!(t.requirement_keys, vec!["REQ-001".to_string()]);
    let m = build(&f, &t, TaskStage::Implement, None).unwrap();
    // Selection order: requirements, instructions, acceptance criteria.
    let kinds: Vec<EvidenceKind> = m.body.evidence.iter().take(3).map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        vec![
            EvidenceKind::Spec,
            EvidenceKind::Instruction,
            EvidenceKind::Spec
        ]
    );
    assert_eq!(
        spec_reasons(&m),
        vec![
            reason::REQUIRED_REQUIREMENT.to_string(),
            reason::REQUIRED_ACCEPTANCE.to_string()
        ]
    );
    let meta = m.body.task_context.as_ref().unwrap();
    assert_eq!(meta.task_id, t.summary.id);
    assert_eq!(meta.stage, "implement");
    assert_eq!(meta.requirement_ids, vec!["REQ-001".to_string()]);
    assert_eq!(
        meta.spec_revision_hash.as_deref(),
        Some(hash_of(&d).as_str())
    );
    assert!(meta.spec_approved);
    assert!(m.body.allocation.contains_key("spec"));
    // Bodies re-validate against disk and carry the requirement text.
    let roots: HashMap<String, PathBuf> = [(f.api.clone(), f.base.join("api"))].into();
    let p = f.ctx.package_preview(&f.ws, &m.package_id, &roots).unwrap();
    let first = &p.items[0];
    assert_eq!(first.status, PreviewStatus::Ok);
    assert!(first
        .body
        .as_deref()
        .unwrap()
        .contains("log in with a password"));
    assert!(!p.items.iter().any(|i| i
        .body
        .as_deref()
        .unwrap_or("")
        .contains("reset the password")));
}

#[test]
fn unlinked_task_uses_all_requirements_and_rejects_unknown_keys() {
    let f = fx();
    let d = spec(&f, true);
    let t = task(&f, &d.summary.id, WorkflowMode::SpecLean);
    let err = set_task_requirements(
        &f.svc,
        &f.ws,
        &t.summary.id,
        t.summary.revision,
        &["REQ-009".into()],
    )
    .unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)));
    let m = build(&f, &t, TaskStage::Plan, None).unwrap();
    assert_eq!(
        m.body.task_context.as_ref().unwrap().requirement_ids,
        vec!["REQ-001".to_string(), "REQ-002".to_string()]
    );
    assert_eq!(spec_reasons(&m).len(), 4);
    assert!(m
        .body
        .warnings
        .iter()
        .any(|w| w.starts_with("requirements_unlinked")));
}

#[test]
fn insufficient_budget_is_reported() {
    let f = fx();
    let d = spec(&f, true);
    let t = task(&f, &d.summary.id, WorkflowMode::SpecLean);
    // The minimum budget leaves no room after the render header.
    let err = build(&f, &t, TaskStage::Implement, Some(500)).unwrap_err();
    match err {
        AppError::InvalidInput(m) => assert!(m.starts_with("insufficient_budget"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn repositories_outside_the_task_are_excluded() {
    let f = fx();
    let d = spec(&f, true);
    let t = task(&f, &d.summary.id, WorkflowMode::SpecLean);
    let m = build(&f, &t, TaskStage::Implement, None).unwrap();
    assert_eq!(m.body.repo_ids, vec![f.api.clone()]);
    assert!(m.body.evidence.iter().all(|e| e.repo_id != f.web));
    // A request naming the other repository is refused by resolve_scope
    // when the workspace does not hold it.
    let mut plan = plan_task_context(
        &f.svc,
        &f.svc.get_task(&f.ws, &t.summary.id).unwrap(),
        TaskStage::Implement,
        None,
        ContextStrategy::Balanced,
        None,
    )
    .unwrap();
    plan.request.repo_ids = vec!["not-a-repo".into()];
    assert!(crate::commands::context::resolve_request_roots(&f.svc, &plan.request).is_err());
}

#[test]
fn digest_changes_with_the_spec_revision() {
    let f = fx();
    let d = spec(&f, true);
    let t = task(&f, &d.summary.id, WorkflowMode::SpecLean);
    let a = build(&f, &t, TaskStage::Review, None).unwrap();
    let b = build(&f, &t, TaskStage::Review, None).unwrap();
    assert_eq!(a.digest, b.digest, "deterministic for the same inputs");
    let edited = SPEC.replace("with a password", "with a passkey");
    fs::write(
        f.base.join("api").join(&d.summary.rel_dir).join("spec.md"),
        edited,
    )
    .unwrap();
    let c = build(&f, &t, TaskStage::Review, None).unwrap();
    assert_ne!(a.digest, c.digest);
    assert_ne!(
        a.body.task_context.as_ref().unwrap().spec_revision_hash,
        c.body.task_context.as_ref().unwrap().spec_revision_hash
    );
    // The edit supersedes the approval: the package says so.
    assert!(c
        .body
        .warnings
        .iter()
        .any(|w| w.starts_with("spec_not_approved")));
}

#[test]
fn draft_spec_is_warned_not_silently_used() {
    let f = fx();
    let d = spec(&f, false);
    let t = task(&f, &d.summary.id, WorkflowMode::SpecLean);
    let m = build(&f, &t, TaskStage::Implement, None).unwrap();
    let meta = m.body.task_context.as_ref().unwrap();
    assert!(!meta.spec_approved);
    assert!(m
        .body
        .warnings
        .iter()
        .any(|w| w.starts_with("spec_not_approved")));
    assert!(m
        .body
        .warnings
        .iter()
        .any(|w| w.starts_with("no_active_run")));
    let d = get_spec(&f.svc, &f.ws, &d.summary.id).unwrap();
    assert_eq!(d.summary.state, SpecState::Draft);
}

#[test]
fn changing_the_spec_link_clears_requirement_links() {
    let f = fx();
    let d = spec(&f, true);
    let t = task(&f, &d.summary.id, WorkflowMode::SpecLean);
    let t = set_task_requirements(
        &f.svc,
        &f.ws,
        &t.summary.id,
        t.summary.revision,
        &["REQ-002".into()],
    )
    .unwrap();
    let t = f
        .svc
        .set_task_spec(&f.ws, &t.summary.id, t.summary.revision, None)
        .unwrap();
    assert!(t.requirement_keys.is_empty());
}
