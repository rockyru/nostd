//! Plans, approvals, workflow gates and stages (SC-06).

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use super::*;
use crate::specs::{create_spec, get_spec, save_spec_file, transition_spec};
use crate::storage::{
    ClarificationStatus, PlanState, RunState, SpecGateFacts, Stage, StageState, TaskRunFinishInput,
    TaskRunStartInput,
};
use crate::workspace::scope::{resolve_scope, RepoScope};

struct Fx {
    svc: StorageService,
    _tmp: TempDir,
    base: PathBuf,
    ws: String,
    repo: String,
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    fs::create_dir(base.join("api")).unwrap();
    let svc = StorageService::open_in_memory().unwrap();
    let g = svc.create_workspace_group("W").unwrap();
    let g = svc
        .add_repo_to_workspace_group(&g.id, base.join("api").to_str().unwrap(), "api")
        .unwrap();
    Fx {
        repo: g.repos[0].workspace_id.clone(),
        ws: g.id,
        svc,
        base,
        _tmp: tmp,
    }
}

const SPEC_WITH_QUESTION: &str = "# Login

## Functional requirements

- REQ-001: Users can log in.

## Assumptions and open questions

- Q-001: Which identity provider?

## Acceptance criteria

- AC-001 (REQ-001): Given a user, when they log in, then they see the home page.
";

fn hash_of(d: &SpecDetail, k: SpecFileKind) -> Option<String> {
    d.files.iter().find(|f| f.file == k).map(|f| f.hash.clone())
}

fn save(f: &Fx, d: &SpecDetail, k: SpecFileKind, content: &str) -> SpecDetail {
    save_spec_file(
        &f.svc,
        &f.ws,
        &d.summary.id,
        k,
        content,
        hash_of(d, k).as_deref(),
        None,
    )
    .unwrap()
}

fn dir(f: &Fx, d: &SpecDetail) -> PathBuf {
    f.base.join("api").join(&d.summary.rel_dir)
}

/// A spec moved to awaiting_approval (with a question when `question`).
fn ready_spec(f: &Fx, question: bool) -> SpecDetail {
    let d = create_spec(&f.svc, &f.ws, &f.repo, "Login").unwrap();
    let d = if question {
        save(f, &d, SpecFileKind::Spec, SPEC_WITH_QUESTION)
    } else {
        d
    };
    transition_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecState::AwaitingApproval,
        d.summary.current_revision,
    )
    .unwrap()
}

fn approve(f: &Fx, d: &SpecDetail) -> SpecDetail {
    approve_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        &hash_of(d, SpecFileKind::Spec).unwrap(),
        Some("ok"),
    )
    .unwrap()
}

fn with_plan(f: &Fx, d: &SpecDetail) -> SpecDetail {
    save_spec_file(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecFileKind::Plan,
        "# Plan\n\n## Architecture\n\nOne service.\n",
        None,
        None,
    )
    .unwrap()
}

fn approve_p(f: &Fx, d: &SpecDetail) -> Result<SpecDetail, AppError> {
    approve_plan(
        &f.svc,
        &f.ws,
        &d.summary.id,
        &hash_of(d, SpecFileKind::Plan).unwrap(),
        None,
    )
}

/// Spec approved and its plan approved.
fn approved_all(f: &Fx, question: bool) -> SpecDetail {
    let d = approve(f, &ready_spec(f, question));
    let d = with_plan(f, &d);
    approve_p(f, &d).unwrap()
}

fn task(f: &Fx, spec: Option<&str>, mode: WorkflowMode) -> TaskDetail {
    let scope = resolve_scope(
        &f.svc,
        &RepoScope {
            workspace_id: f.ws.clone(),
            repo_ids: vec![f.repo.clone()],
            primary_repo_id: Some(f.repo.clone()),
            base_refs: Default::default(),
        },
    )
    .unwrap();
    let t = f.svc.create_task(&scope, "Do it", "").unwrap();
    let t = f
        .svc
        .set_task_spec(&f.ws, &t.summary.id, t.summary.revision, spec)
        .unwrap();
    let t = f
        .svc
        .set_task_workflow_mode(&f.ws, &t.summary.id, mode, t.summary.revision)
        .unwrap();
    f.svc
        .transition_task(
            &f.ws,
            &t.summary.id,
            t.summary.revision,
            crate::storage::TaskState::Ready,
            None,
        )
        .unwrap()
}

fn start(f: &Fx, t: &TaskDetail) -> Result<TaskDetail, AppError> {
    require_gates(&f.svc, t)?;
    f.svc.start_task_run(
        &TaskRunStartInput {
            workspace_id: f.ws.clone(),
            task_id: t.summary.id.clone(),
            expected_revision: t.summary.revision,
            repo_id: f.repo.clone(),
            session_id: None,
            provider: None,
            profile_id: None,
        },
        None,
    )
}

fn reload(f: &Fx, t: &TaskDetail) -> TaskDetail {
    f.svc.get_task(&f.ws, &t.summary.id).unwrap()
}

fn unmet(f: &Fx, t: &TaskDetail) -> Vec<String> {
    task_gates(&f.svc, &reload(f, t))
        .unwrap()
        .gates
        .into_iter()
        .filter(|g| !g.met)
        .map(|g| g.key)
        .collect()
}

#[test]
fn direct_mode_has_no_gates_and_records_no_stages() {
    let f = fx();
    let t = task(&f, None, WorkflowMode::Direct);
    let g = task_gates(&f.svc, &t).unwrap();
    assert_eq!(g.mode, WorkflowMode::Direct);
    assert!(g.gates.is_empty());
    let t = start(&f, &t).unwrap();
    assert_eq!(t.runs.len(), 1);
    assert!(f.svc.task_stages(&f.ws, &t.summary.id).unwrap().is_empty());
    // A direct task linked to an unapproved spec still starts.
    let d = create_spec(&f.svc, &f.ws, &f.repo, "Other").unwrap();
    let t2 = task(&f, Some(&d.summary.id), WorkflowMode::Direct);
    assert!(start(&f, &t2).is_ok());
}

#[test]
fn spec_lean_gates_negative_then_positive() {
    let f = fx();
    let t = task(&f, None, WorkflowMode::SpecLean);
    let err = start(&f, &t).unwrap_err();
    match &err {
        AppError::GatesUnmet { gates } => {
            assert!(gates.iter().any(|g| g.starts_with("Spec linked")));
        }
        other => panic!("unexpected {other:?}"),
    }
    let s = serde_json::to_value(&err).unwrap();
    assert_eq!(s["code"], "GATES_UNMET");
    assert!(s["gates"].as_array().is_some_and(|a| !a.is_empty()));

    let d = ready_spec(&f, false);
    let t = task(&f, Some(&d.summary.id), WorkflowMode::SpecLean);
    assert_eq!(unmet(&f, &t), vec!["spec_approved", "plan_approved"]);
    let d = approve(&f, &d);
    assert_eq!(unmet(&f, &t), vec!["plan_approved"]);
    let d = with_plan(&f, &d);
    assert_eq!(unmet(&f, &t), vec!["plan_approved"]);
    approve_p(&f, &d).unwrap();
    assert!(unmet(&f, &t).is_empty());
    assert!(start(&f, &reload(&f, &t)).is_ok());
}

#[test]
fn plan_first_needs_an_approved_linked_plan() {
    let f = fx();
    let t = task(&f, None, WorkflowMode::PlanFirst);
    assert_eq!(unmet(&f, &t), vec!["plan_linked", "plan_approved"]);
    let d = approve(&f, &ready_spec(&f, false));
    let d = with_plan(&f, &d);
    let plan = d.plan.clone().unwrap();
    let t = f
        .svc
        .set_task_plan(&f.ws, &t.summary.id, t.summary.revision, Some(&plan.id))
        .unwrap();
    assert_eq!(unmet(&f, &t), vec!["plan_approved"]);
    assert!(matches!(start(&f, &t), Err(AppError::GatesUnmet { .. })));
    approve_p(&f, &d).unwrap();
    assert!(unmet(&f, &t).is_empty());
    assert!(start(&f, &reload(&f, &t)).is_ok());
}

#[test]
fn plan_of_another_workspace_cannot_be_linked() {
    let f = fx();
    let d = with_plan(&f, &create_spec(&f.svc, &f.ws, &f.repo, "A").unwrap());
    let other = f.svc.create_workspace_group("Other").unwrap();
    let err = f
        .svc
        .set_task_plan(&other.id, "nope", 1, Some(&d.plan.unwrap().id))
        .unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)));
}

#[test]
fn blocking_question_blocks_spec_full_only() {
    let f = fx();
    let d = approved_all(&f, true);
    let lean = task(&f, Some(&d.summary.id), WorkflowMode::SpecLean);
    let full = task(&f, Some(&d.summary.id), WorkflowMode::SpecFull);
    assert!(unmet(&f, &full).is_empty());
    f.svc
        .set_spec_clarification(
            &f.ws,
            &d.summary.id,
            "Q-001",
            None,
            ClarificationStatus::Blocking,
        )
        .unwrap();
    assert!(unmet(&f, &lean).is_empty());
    assert_eq!(unmet(&f, &full), vec!["no_blocking_questions"]);
    assert!(start(&f, &reload(&f, &lean)).is_ok());
    assert!(matches!(
        start(&f, &reload(&f, &full)),
        Err(AppError::GatesUnmet { .. })
    ));
}

#[test]
fn editing_the_spec_after_approval_makes_everything_stale_and_refuses_runs() {
    let f = fx();
    let d = approved_all(&f, false);
    let t = task(&f, Some(&d.summary.id), WorkflowMode::SpecLean);
    assert!(unmet(&f, &t).is_empty());
    let text = fs::read_to_string(dir(&f, &d).join("spec.md")).unwrap();
    let d2 = save(
        &f,
        &d,
        SpecFileKind::Spec,
        &text.replace("Describe the first requirement.", "Changed."),
    );
    assert_eq!(d2.summary.state, SpecState::Clarifying);
    assert_eq!(d2.stale_reason.as_deref(), Some(plans_reason_spec()));
    let plan = d2.plan.clone().unwrap();
    assert_eq!(plan.state, PlanState::Stale);
    assert!(d2
        .approvals
        .iter()
        .all(|a| a.superseded_ms.is_some() && a.superseded_reason.is_some()));
    let err = start(&f, &reload(&f, &t)).unwrap_err();
    assert!(err.to_string().contains("clarifying"), "{err}");
    // Re-approving the spec does not revive the stale plan.
    let d3 = transition_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecState::AwaitingApproval,
        d2.summary.current_revision,
    )
    .unwrap();
    let d3 = approve(&f, &d3);
    let err = approve_p(&f, &d3).unwrap_err();
    assert!(err.to_string().contains("stale"), "{err}");
    // Editing plan.md starts a new draft revision bound to the new spec.
    let d4 = save(&f, &d3, SpecFileKind::Plan, "# Plan\n\nRevised.\n");
    assert_eq!(d4.plan.as_ref().unwrap().revision, 2);
    assert_eq!(d4.plan.as_ref().unwrap().state, PlanState::Draft);
    approve_p(&f, &d4).unwrap();
    assert!(start(&f, &reload(&f, &t)).is_ok());
}

fn plans_reason_spec() -> &'static str {
    "spec.md changed after approval"
}

#[test]
fn editing_the_plan_after_approval_supersedes_its_approval() {
    let f = fx();
    let d = approved_all(&f, false);
    let d2 = save(&f, &d, SpecFileKind::Plan, "# Plan\n\nOther.\n");
    assert_eq!(d2.summary.state, SpecState::Approved);
    let p = d2.plan.clone().unwrap();
    assert_eq!(p.state, PlanState::Draft);
    assert_eq!(
        p.state_reason.as_deref(),
        Some("plan.md changed after approval")
    );
    let revs = f.svc.plan_revisions(&d.summary.id).unwrap();
    assert_eq!(revs[1].state, PlanState::Superseded);
    let plan_approvals: Vec<_> = d2
        .approvals
        .iter()
        .filter(|a| a.target_kind == ApprovalTargetKind::Plan)
        .collect();
    assert_eq!(plan_approvals.len(), 1);
    assert!(plan_approvals[0].superseded_ms.is_some());
}

#[test]
fn on_disk_edits_are_detected_on_next_get() {
    let f = fx();
    let d = approved_all(&f, false);
    let t = task(&f, Some(&d.summary.id), WorkflowMode::SpecLean);
    let p = dir(&f, &d).join("spec.md");
    let text = fs::read_to_string(&p).unwrap();
    fs::write(&p, format!("{text}\nEdited outside.\n")).unwrap();
    // The gate re-reads the files before the index would notice.
    assert!(matches!(
        start(&f, &reload(&f, &t)),
        Err(AppError::GatesUnmet { .. })
    ));
    let g = get_spec(&f.svc, &f.ws, &d.summary.id).unwrap();
    assert_eq!(g.summary.state, SpecState::Clarifying);
    assert_eq!(g.plan.unwrap().state, PlanState::Stale);
    // The file itself is untouched.
    assert!(fs::read_to_string(&p)
        .unwrap()
        .ends_with("Edited outside.\n"));
}

#[test]
fn plan_approval_requires_an_approved_spec_with_a_matching_hash() {
    let f = fx();
    let d = with_plan(&f, &ready_spec(&f, false));
    let err = approve_p(&f, &d).unwrap_err();
    assert!(
        err.to_string().contains("Approve the specification"),
        "{err}"
    );
    // A plan written before the spec changed is bound to the old hash.
    let f = fx();
    let d = create_spec(&f.svc, &f.ws, &f.repo, "B").unwrap();
    let d = with_plan(&f, &d);
    let text = fs::read_to_string(dir(&f, &d).join("spec.md")).unwrap();
    let d = save(&f, &d, SpecFileKind::Spec, &format!("{text}\nMore.\n"));
    assert_eq!(d.plan.as_ref().unwrap().state, PlanState::Stale);
    let d = transition_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecState::AwaitingApproval,
        d.summary.current_revision,
    )
    .unwrap();
    let d = approve(&f, &d);
    assert!(approve_p(&f, &d).is_err());
}

#[test]
fn approvals_conflict_on_expected_hash_mismatch() {
    let f = fx();
    let d = ready_spec(&f, false);
    let wrong = "0".repeat(64);
    let err = approve_spec(&f.svc, &f.ws, &d.summary.id, &wrong, None).unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");
    // The file changed on disk after the UI loaded it.
    let p = dir(&f, &d).join("spec.md");
    let loaded = hash_of(&d, SpecFileKind::Spec).unwrap();
    fs::write(&p, "# Changed\n").unwrap();
    let err = approve_spec(&f.svc, &f.ws, &d.summary.id, &loaded, None).unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");
    let err = approve_spec(&f.svc, &f.ws, &d.summary.id, "short", None).unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)));
    // Plans too.
    let f = fx();
    let d = with_plan(&f, &approve(&f, &ready_spec(&f, false)));
    let err = approve_plan(&f.svc, &f.ws, &d.summary.id, &wrong, None).unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");
}

#[test]
fn approval_needs_awaiting_approval_and_is_not_a_manual_transition() {
    let f = fx();
    let d = create_spec(&f.svc, &f.ws, &f.repo, "C").unwrap();
    let err = approve_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        &hash_of(&d, SpecFileKind::Spec).unwrap(),
        None,
    )
    .unwrap_err();
    assert!(err.to_string().contains("request approval first"), "{err}");
    let d = approve(&f, &ready_spec(&f, false));
    assert_eq!(d.summary.state, SpecState::Approved);
    let a = &d.approvals[0];
    assert_eq!(a.fingerprint, hash_of(&d, SpecFileKind::Spec).unwrap());
    assert_eq!(a.note.as_deref(), Some("ok"));
    let listed = f
        .svc
        .list_approvals(&f.ws, ApprovalTargetKind::Spec, &d.summary.id)
        .unwrap();
    assert_eq!(listed.len(), 1);
    let other = f.svc.create_workspace_group("Other").unwrap();
    assert!(f
        .svc
        .list_approvals(&other.id, ApprovalTargetKind::Spec, &d.summary.id)
        .is_err());
}

#[test]
fn mode_change_is_refused_with_active_runs() {
    let f = fx();
    let t = task(&f, None, WorkflowMode::Direct);
    let t = start(&f, &t).unwrap();
    let err = f
        .svc
        .set_task_workflow_mode(
            &f.ws,
            &t.summary.id,
            WorkflowMode::SpecLean,
            t.summary.revision,
        )
        .unwrap_err();
    assert!(err.to_string().contains("active runs"), "{err}");
    assert_eq!(reload(&f, &t).summary.workflow_mode, "direct");
    // Stale revision is a conflict.
    let err = f
        .svc
        .set_task_workflow_mode(&f.ws, &t.summary.id, WorkflowMode::SpecLean, 1)
        .unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)));
}

#[test]
fn stages_are_recorded_from_real_events_and_skips_have_reasons() {
    let f = fx();
    let d = ready_spec(&f, false);
    let t = task(&f, Some(&d.summary.id), WorkflowMode::SpecLean);
    let d = approve(&f, &d);
    let d = with_plan(&f, &d);
    approve_p(&f, &d).unwrap();
    let t = start(&f, &reload(&f, &t)).unwrap();
    let st = f.svc.task_stages(&f.ws, &t.summary.id).unwrap();
    let pairs: Vec<(Stage, StageState)> = st.iter().map(|s| (s.stage, s.state)).collect();
    assert_eq!(pairs[0], (Stage::Specify, StageState::Completed));
    assert_eq!(pairs[1], (Stage::Plan, StageState::Completed));
    let skipped: Vec<Stage> = st
        .iter()
        .filter(|s| s.state == StageState::Skipped)
        .map(|s| s.stage)
        .collect();
    assert_eq!(
        skipped,
        vec![
            Stage::Clarify,
            Stage::Analyze,
            Stage::Review,
            Stage::Converge
        ]
    );
    assert!(st
        .iter()
        .filter(|s| s.state == StageState::Skipped)
        .all(|s| s.skipped_reason.as_deref() == Some("Not part of Spec-driven (lean) mode")));
    let last = st.last().unwrap();
    assert_eq!(
        (last.stage, last.state),
        (Stage::Implement, StageState::Running)
    );
    let run_id = t.runs[0].id.clone();
    assert_eq!(last.run_id.as_deref(), Some(run_id.as_str()));
    let seqs: Vec<i64> = st.iter().map(|s| s.sequence).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]));

    let t = f
        .svc
        .finish_task_run(&TaskRunFinishInput {
            workspace_id: f.ws.clone(),
            task_id: t.summary.id.clone(),
            run_id,
            expected_revision: t.summary.revision,
            state: RunState::Completed,
            checkpoint_head: None,
            error: None,
        })
        .unwrap();
    let st = f.svc.task_stages(&f.ws, &t.summary.id).unwrap();
    assert_eq!(st.last().unwrap().state, StageState::Completed);
    assert!(st.last().unwrap().ended_ms.is_some());
    // A second run does not record the skips again.
    let n = st.len();
    let t = f.svc.transition_task(
        &f.ws,
        &t.summary.id,
        t.summary.revision,
        crate::storage::TaskState::Ready,
        None,
    );
    if let Ok(t) = t {
        start(&f, &t).unwrap();
        assert_eq!(
            f.svc.task_stages(&f.ws, &t.summary.id).unwrap().len(),
            n + 1
        );
    }
}

#[test]
fn gate_evaluation_is_pure_and_never_passes_without_facts() {
    for mode in [
        WorkflowMode::PlanFirst,
        WorkflowMode::SpecLean,
        WorkflowMode::SpecFull,
    ] {
        let g = evaluate_gates(mode, false, false, None);
        assert!(!g.is_empty());
        assert!(g.iter().all(|g| !g.met), "{mode:?}");
    }
    // Approved state but the disk hash differs from the approval.
    let facts = SpecGateFacts {
        spec_key: "SPEC-001".into(),
        spec_state: "approved".into(),
        disk_spec_hash: Some("b".into()),
        disk_plan_hash: None,
        spec_approval: Some("a".into()),
        ..Default::default()
    };
    let g = evaluate_gates(WorkflowMode::SpecLean, false, true, Some(&facts));
    assert!(g
        .iter()
        .find(|g| g.key == "spec_approved")
        .is_some_and(|g| !g.met));
    assert!(evaluate_gates(WorkflowMode::Direct, true, true, Some(&facts)).is_empty());
}
