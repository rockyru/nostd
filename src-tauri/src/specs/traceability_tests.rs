//! Evidence and coverage (SC-10).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;

use tempfile::TempDir;

use super::files::SpecFileKind;
use super::parser::{AcceptanceCriterion, Requirement};
use super::traceability::{
    add_manual_evidence, compute_coverage, link_evidence, traceability_get, waive, CoverageState,
};
use super::validation::{run_validation, ValidationRunRequest};
use super::{create_spec, save_spec_file, SpecDetail};
use crate::error::AppError;
use crate::storage::{
    EvidenceKind, EvidenceResult, EvidenceRow, StorageService, WaiverKind, WaiverRow,
};

fn req(key: &str) -> Requirement {
    Requirement {
        key: key.into(),
        text: format!("{key} text"),
        line: 1,
    }
}

fn ac(key: &str, r: &str, mandatory: bool) -> AcceptanceCriterion {
    AcceptanceCriterion {
        key: key.into(),
        requirement_key: Some(r.into()),
        text: format!("{key} text"),
        mandatory,
        line: 1,
    }
}

fn ev(
    id: &str,
    ac: Option<&str>,
    result: EvidenceResult,
    tree: &str,
    spec: &str,
    at: i64,
) -> EvidenceRow {
    EvidenceRow {
        id: id.into(),
        spec_id: "s".into(),
        task_id: None,
        criterion_key: ac.map(str::to_string),
        requirement_key: None,
        repo_id: "r".into(),
        run_id: None,
        kind: EvidenceKind::ValidationCommand,
        command_id: Some("unit".into()),
        result,
        tree_id: Some(tree.into()),
        spec_revision_hash: spec.into(),
        observed_ms: at,
        output_ref: None,
        note: None,
        recorded_by: "local_user".into(),
        location: None,
        unverified_reason: None,
    }
}

fn waiver(req: Option<&str>, ac: Option<&str>, kind: WaiverKind, spec: &str) -> WaiverRow {
    WaiverRow {
        id: "w".into(),
        spec_id: "s".into(),
        requirement_key: req.map(str::to_string),
        criterion_key: ac.map(str::to_string),
        kind,
        reason: "because".into(),
        spec_revision_hash: spec.into(),
        created_ms: 1,
    }
}

fn trees(t: &str) -> HashMap<String, Option<String>> {
    [("r".to_string(), Some(t.to_string()))].into()
}

#[test]
fn coverage_states() {
    let reqs = [
        req("REQ-001"),
        req("REQ-002"),
        req("REQ-003"),
        req("REQ-004"),
    ];
    let acs = [
        ac("AC-001", "REQ-001", true),
        ac("AC-002", "REQ-002", true),
        ac("AC-003", "REQ-003", true),
        ac("AC-004", "REQ-004", true),
        ac("AC-005", "REQ-001", false),
    ];
    let evidence = [
        // REQ-001: fresh pass -> verified (the optional AC-005 is not needed).
        ev("e1", Some("AC-001"), EvidenceResult::Pass, "t1", "h1", 10),
        // REQ-002: newest fresh failed -> failed.
        ev("e2", Some("AC-002"), EvidenceResult::Pass, "t1", "h1", 10),
        ev("e3", Some("AC-002"), EvidenceResult::Fail, "t1", "h1", 20),
        // REQ-003: only an old tree -> stale.
        ev("e4", Some("AC-003"), EvidenceResult::Pass, "t0", "h1", 10),
        // A generic pass verifies nothing.
        ev("e5", None, EvidenceResult::Pass, "t1", "h1", 30),
    ];
    let c = compute_coverage(&reqs, &acs, &evidence, &[], "h1", &trees("t1"));
    let states: Vec<CoverageState> = c.requirements.iter().map(|r| r.state).collect();
    assert_eq!(
        states,
        vec![
            CoverageState::Verified,
            CoverageState::Failed,
            CoverageState::Stale,
            CoverageState::Unverified
        ]
    );
    assert_eq!(
        c.requirements[0].criteria[1].state,
        CoverageState::Unverified
    );
    assert_eq!(c.summary.applicable, 4);
    assert_eq!(c.summary.verified, 1);
    assert_eq!(c.summary.failed, 1);
    assert_eq!(c.summary.stale, 1);
    assert_eq!(c.summary.unverified, 1);

    // A spec edit makes every fingerprint outdated.
    let c = compute_coverage(&reqs, &acs, &evidence, &[], "h2", &trees("t1"));
    assert_eq!(c.requirements[0].state, CoverageState::Stale);
    assert_eq!(c.summary.verified, 0);
}

#[test]
fn waivers_are_not_passes_and_not_applicable_leaves_the_total() {
    let reqs = [req("REQ-001"), req("REQ-002")];
    let acs = [ac("AC-001", "REQ-001", true), ac("AC-002", "REQ-002", true)];
    let w = [
        waiver(Some("REQ-001"), None, WaiverKind::Waived, "h1"),
        waiver(Some("REQ-002"), None, WaiverKind::NotApplicable, "h1"),
    ];
    let c = compute_coverage(&reqs, &acs, &[], &w, "h1", &trees("t1"));
    assert_eq!(c.requirements[0].state, CoverageState::Waived);
    assert_eq!(c.requirements[1].state, CoverageState::NotApplicable);
    assert_eq!(c.summary.verified, 0);
    assert_eq!(c.summary.waived, 1);
    assert_eq!(c.summary.applicable, 1);
    // Waivers for another spec revision do not apply.
    let c = compute_coverage(&reqs, &acs, &[], &w, "h2", &trees("t1"));
    assert_eq!(c.summary.waived, 0);
    assert_eq!(c.summary.unverified, 2);
    // A verified + waived mandatory AC pair is waived, not verified.
    let acs2 = [ac("AC-001", "REQ-001", true), ac("AC-009", "REQ-001", true)];
    let e = [ev(
        "e1",
        Some("AC-001"),
        EvidenceResult::Pass,
        "t1",
        "h1",
        1,
    )];
    let w2 = [waiver(None, Some("AC-009"), WaiverKind::Waived, "h1")];
    let c = compute_coverage(&reqs[..1], &acs2, &e, &w2, "h1", &trees("t1"));
    assert_eq!(c.requirements[0].state, CoverageState::Waived);
}

#[test]
fn zero_applicable_requirements() {
    let c = compute_coverage(&[], &[], &[], &[], "h1", &HashMap::new());
    assert_eq!(c.summary.applicable, 0);
    assert_eq!(c.summary.verified, 0);
    // A requirement without any mandatory AC can never be verified.
    let c = compute_coverage(&[req("REQ-001")], &[], &[], &[], "h1", &HashMap::new());
    assert_eq!(c.requirements[0].state, CoverageState::Unverified);
}

// ---------------------------------------------------------------------------
// Against a real Git repository.

const SPEC: &str = "# Login

## Functional requirements

- REQ-001: Users can log in.

## Acceptance criteria

- AC-001 (REQ-001): Given a user, when they log in, then they see the home page.
";

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=nostd-test",
            "-c",
            "user.email=test@nostd.local",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Fx {
    svc: StorageService,
    _tmp: TempDir,
    root: PathBuf,
    ws: String,
    repo: String,
    spec: SpecDetail,
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap().join("api");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("main.rs"), "fn main() {}\n").unwrap();
    git(&root, &["init", "-q"]);
    let svc = StorageService::open_in_memory().unwrap();
    let g = svc.create_workspace_group("W").unwrap();
    let g = svc
        .add_repo_to_workspace_group(&g.id, root.to_str().unwrap(), "api")
        .unwrap();
    let ws = g.id.clone();
    let repo = g.repos[0].workspace_id.clone();
    let d = create_spec(&svc, &ws, &repo, "Login").unwrap();
    let hash = d
        .files
        .iter()
        .find(|f| f.file == SpecFileKind::Spec)
        .unwrap()
        .hash
        .clone();
    let spec = save_spec_file(
        &svc,
        &ws,
        &d.summary.id,
        SpecFileKind::Spec,
        SPEC,
        Some(&hash),
        None,
    )
    .unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    Fx {
        svc,
        _tmp: tmp,
        root,
        ws,
        repo,
        spec,
    }
}

fn state(f: &Fx) -> CoverageState {
    traceability_get(&f.svc, &f.ws, &f.spec.summary.id)
        .unwrap()
        .coverage
        .requirements[0]
        .state
}

#[test]
fn manual_evidence_needs_a_note_and_goes_stale_after_a_file_change() {
    let f = fx();
    let id = &f.spec.summary.id;
    let err = add_manual_evidence(
        &f.svc,
        &f.ws,
        id,
        &f.repo,
        &["AC-001".into()],
        EvidenceResult::Pass,
        "  ",
    )
    .unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)));
    let err = add_manual_evidence(
        &f.svc,
        &f.ws,
        id,
        &f.repo,
        &["AC-009".into()],
        EvidenceResult::Pass,
        "x",
    )
    .unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)));
    assert_eq!(state(&f), CoverageState::Unverified);
    let rows = add_manual_evidence(
        &f.svc,
        &f.ws,
        id,
        &f.repo,
        &["AC-001".into()],
        EvidenceResult::Pass,
        "Logged in by hand",
    )
    .unwrap();
    assert_eq!(rows[0].kind, EvidenceKind::Manual);
    assert_eq!(rows[0].recorded_by, "local_user");
    assert!(rows[0].tree_id.is_some());
    assert_eq!(state(&f), CoverageState::Verified);
    fs::write(f.root.join("main.rs"), "fn main() { println!(); }\n").unwrap();
    assert_eq!(state(&f), CoverageState::Stale);
}

#[test]
fn spec_edit_makes_evidence_stale_and_waivers_need_reasons() {
    let f = fx();
    let id = &f.spec.summary.id;
    add_manual_evidence(
        &f.svc,
        &f.ws,
        id,
        &f.repo,
        &["AC-001".into()],
        EvidenceResult::Pass,
        "ok",
    )
    .unwrap();
    assert_eq!(state(&f), CoverageState::Verified);
    let cur = traceability_get(&f.svc, &f.ws, id).unwrap();
    save_spec_file(
        &f.svc,
        &f.ws,
        id,
        SpecFileKind::Spec,
        &SPEC.replace("log in.", "log in with a passkey."),
        cur.spec_revision_hash.as_deref(),
        None,
    )
    .unwrap();
    // The tree changed too; the fingerprint is outdated either way.
    assert_eq!(state(&f), CoverageState::Stale);
    assert!(waive(
        &f.svc,
        &f.ws,
        id,
        Some("REQ-001"),
        None,
        WaiverKind::Waived,
        " "
    )
    .is_err());
    assert!(waive(
        &f.svc,
        &f.ws,
        id,
        Some("REQ-404"),
        None,
        WaiverKind::Waived,
        "x"
    )
    .is_err());
    waive(
        &f.svc,
        &f.ws,
        id,
        Some("REQ-001"),
        None,
        WaiverKind::Waived,
        "Covered by QA",
    )
    .unwrap();
    let v = traceability_get(&f.svc, &f.ws, id).unwrap();
    assert_eq!(v.coverage.requirements[0].state, CoverageState::Waived);
    assert_eq!(v.coverage.summary.verified, 0);
    assert_eq!(v.coverage.summary.waived, 1);
}

#[test]
fn linking_after_a_pass_and_running_a_declared_command() {
    let f = fx();
    let id = &f.spec.summary.id;
    let Some(_) = super::validation::resolve_program("python3") else {
        eprintln!("python3 not installed in a known location; skipping the run part");
        return;
    };
    fs::write(
        f.root.join("nostd.yaml"),
        "schema_version: 1\nvalidation:\n  - id: unit\n    run: [\"python3\", \"-c\", \"print('ok')\"]\n    timeout_s: 60\n",
    )
    .unwrap();
    git(&f.root, &["add", "-A"]);
    git(&f.root, &["commit", "-q", "-m", "cfg"]);
    let mut request = ValidationRunRequest {
        workspace_id: f.ws.clone(),
        spec_id: id.clone(),
        repo_id: f.repo.clone(),
        command_id: "unit".into(),
        expected_argv: vec!["python3".into(), "-c".into(), "print('other')".into()],
        criterion_keys: Vec::new(),
        task_id: None,
        run_id: None,
    };
    // The argv shown must equal the file's.
    let err = run_validation(&f.svc, &request, None, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)));
    request.expected_argv = vec!["python3".into(), "-c".into(), "print('ok')".into()];
    let res = run_validation(&f.svc, &request, None, &AtomicBool::new(false)).unwrap();
    assert_eq!(res.result, EvidenceResult::Pass, "{}", res.output);
    assert_eq!(res.location, "repo_root");
    assert!(res.output.contains("ok"));
    // Unlinked: verifies nothing.
    assert_eq!(state(&f), CoverageState::Unverified);
    link_evidence(&f.svc, &f.ws, id, &res.evidence[0].id, &["AC-001".into()]).unwrap();
    assert_eq!(state(&f), CoverageState::Verified);
    assert!(link_evidence(&f.svc, &f.ws, id, &res.evidence[0].id, &["AC-001".into()]).is_err());
}

#[test]
fn missing_tree_ids_are_never_fresh() {
    let reqs = [req("REQ-001")];
    let acs = [ac("AC-001", "REQ-001", true)];
    let mut e = ev("e1", Some("AC-001"), EvidenceResult::Pass, "t1", "h1", 1);
    e.tree_id = None;
    e.unverified_reason = Some("No Git tree id".into());
    // Neither a missing recorded tree nor a missing current tree matches.
    let none: HashMap<String, Option<String>> = [("r".to_string(), None)].into();
    for t in [trees("t1"), none] {
        let c = compute_coverage(&reqs, &acs, std::slice::from_ref(&e), &[], "h1", &t);
        assert_eq!(
            c.requirements[0].criteria[0].state,
            CoverageState::Unverified
        );
        assert_eq!(
            c.requirements[0].criteria[0].reason.as_deref(),
            Some("No Git tree id")
        );
    }
    let ok = ev("e2", Some("AC-001"), EvidenceResult::Pass, "t1", "h1", 1);
    let none: HashMap<String, Option<String>> = [("r".to_string(), None)].into();
    let c = compute_coverage(&reqs, &acs, &[ok], &[], "h1", &none);
    assert_eq!(c.requirements[0].state, CoverageState::Stale);
}

#[test]
fn non_git_repository_and_git_failure_record_unverified_evidence() {
    // Non-Git folder.
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap().join("plain");
    fs::create_dir(&root).unwrap();
    let svc = StorageService::open_in_memory().unwrap();
    let g = svc.create_workspace_group("W").unwrap();
    let g = svc
        .add_repo_to_workspace_group(&g.id, root.to_str().unwrap(), "plain")
        .unwrap();
    let (ws, repo) = (g.id.clone(), g.repos[0].workspace_id.clone());
    let d = create_spec(&svc, &ws, &repo, "Login").unwrap();
    let hash = d
        .files
        .iter()
        .find(|f| f.file == SpecFileKind::Spec)
        .unwrap()
        .hash
        .clone();
    let d = save_spec_file(
        &svc,
        &ws,
        &d.summary.id,
        SpecFileKind::Spec,
        SPEC,
        Some(&hash),
        None,
    )
    .unwrap();
    let rows = add_manual_evidence(
        &svc,
        &ws,
        &d.summary.id,
        &repo,
        &["AC-001".into()],
        EvidenceResult::Pass,
        "ok",
    )
    .unwrap();
    assert!(rows[0].tree_id.is_none());
    assert!(rows[0].unverified_reason.is_some());
    let v = traceability_get(&svc, &ws, &d.summary.id).unwrap();
    let c = &v.coverage.requirements[0].criteria[0];
    assert_eq!(c.state, CoverageState::Unverified);
    assert!(c.reason.is_some());

    // Git that fails (corrupt HEAD).
    let f = fx();
    fs::write(f.root.join(".git/HEAD"), "garbage\n").unwrap();
    let rows = add_manual_evidence(
        &f.svc,
        &f.ws,
        &f.spec.summary.id,
        &f.repo,
        &["AC-001".into()],
        EvidenceResult::Pass,
        "ok",
    )
    .unwrap();
    assert!(rows[0].tree_id.is_none());
    assert_eq!(state(&f), CoverageState::Unverified);
}

#[test]
fn evidence_from_a_removed_worktree_is_stale() {
    let f = fx();
    let wt = f.root.parent().unwrap().join("api-wt");
    git(
        &f.root,
        &["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()],
    );
    let wt = fs::canonicalize(&wt).unwrap();
    let id = &f.spec.summary.id;
    let hash = traceability_get(&f.svc, &f.ws, id)
        .unwrap()
        .spec_revision_hash
        .unwrap();
    let tree = crate::git::review_tree_id(&wt, crate::git::ReviewDiffScope::WorkingTree).unwrap();
    f.svc
        .insert_evidence(&crate::storage::EvidenceInput {
            spec_id: id.clone(),
            task_id: None,
            criterion_keys: vec!["AC-001".into()],
            requirement_key: None,
            repo_id: f.repo.clone(),
            run_id: None,
            kind: EvidenceKind::ValidationCommand,
            command_id: Some("unit".into()),
            result: EvidenceResult::Pass,
            tree_id: Some(tree),
            spec_revision_hash: hash,
            output: None,
            note: None,
            recorded_by: "local_user".into(),
            location: Some(wt.to_string_lossy().into_owned()),
        })
        .unwrap();
    assert_eq!(state(&f), CoverageState::Verified);
    git(
        &f.root,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    let v = traceability_get(&f.svc, &f.ws, id).unwrap();
    let c = &v.coverage.requirements[0].criteria[0];
    assert_eq!(c.state, CoverageState::Stale);
    assert_eq!(c.reason.as_deref(), Some("worktree removed"));
}
