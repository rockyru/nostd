//! SC-16: task links from approved reviews and the CI evidence path.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use tempfile::TempDir;

use super::*;
use crate::specs::create_spec;
use crate::storage::{TaskLinkKind, TaskSummary};
use crate::workspace::scope::{resolve_scope, RepoScope};

fn git(dir: &Path, args: &[&str]) -> String {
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
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

thread_local! {
    static ENDPOINTS: std::sync::Arc<Mutex<Vec<String>>> = Default::default();
}

fn endpoints() -> Vec<String> {
    ENDPOINTS.with(|e| e.lock().unwrap().clone())
}

struct FakeGh {
    body: String,
    endpoints: std::sync::Arc<Mutex<Vec<String>>>,
}

impl GitHubTransport for FakeGh {
    fn get_with_headers(
        &self,
        endpoint: &str,
        _if_none_match: Option<&str>,
        _request_id: Option<&str>,
    ) -> Result<String, AppError> {
        self.endpoints.lock().unwrap().push(endpoint.to_string());
        Ok(format!("HTTP/2.0 200 OK\r\n\r\n{}", self.body))
    }
    fn post_json(
        &self,
        _endpoint: &str,
        _body_json: Option<&str>,
        _request_id: Option<&str>,
    ) -> Result<String, AppError> {
        panic!("CI recording must never POST");
    }
}

fn gh(runs: &[(&str, &str, Option<&str>)]) -> GitHubClient<FakeGh> {
    let items: Vec<String> = runs
        .iter()
        .enumerate()
        .map(|(i, (sha, status, conclusion))| {
            format!(
                r#"{{"id":{i},"name":"ci","display_title":null,"status":"{status}","conclusion":{},"event":"pull_request","head_branch":"b","head_sha":"{sha}","run_number":{i},"html_url":"https://github.com/o/r/actions/runs/{i}","created_at":"x","updated_at":"x"}}"#,
                conclusion.map(|c| format!("\"{c}\"")).unwrap_or("null".into())
            )
        })
        .collect();
    GitHubClient::new(FakeGh {
        body: format!(r#"{{"workflow_runs":[{}]}}"#, items.join(",")),
        endpoints: ENDPOINTS.with(|e| e.clone()),
    })
}

struct Fx {
    svc: StorageService,
    _tmp: TempDir,
    ws: String,
    repo: String,
    task: TaskSummary,
    sha: String,
    _root: PathBuf,
}

const PR: &str = "https://github.com/o/r/pull/7";

/// Workspace with a git repo, a spec, a task linked to it, a task run and
/// a review run of it.
fn fx(link_spec: bool) -> Fx {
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
    let spec = create_spec(&svc, &ws, &repo, "Login").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "init"]);
    let sha = git(&root, &["rev-parse", "HEAD"]);
    let scope = resolve_scope(
        &svc,
        &RepoScope {
            workspace_id: ws.clone(),
            repo_ids: vec![repo.clone()],
            ..Default::default()
        },
    )
    .unwrap();
    let mut task = svc.create_task(&scope, "Login", "").unwrap();
    if link_spec {
        task = svc
            .set_task_spec(
                &ws,
                &task.summary.id,
                task.summary.revision,
                Some(&spec.summary.id),
            )
            .unwrap();
    }
    svc.exec_batch_for_tests(&format!(
        "INSERT INTO task_runs (id, task_id, repo_id, state, started_ms)
             VALUES ('run-1', '{}', '{repo}', 'completed', 1);
         INSERT INTO review_runs (id, source_session_id, chain_id, round, scope, provider,
             state, created_ms, updated_ms, task_run_id, run_json)
             VALUES ('rev-1', 's', 'c', 1, 'workingTree', 'claude', 'done', 1, 1, 'run-1', '{{}}');
         INSERT INTO review_runs (id, source_session_id, chain_id, round, scope, provider,
             state, created_ms, updated_ms, run_json)
             VALUES ('rev-free', 's', 'c2', 1, 'workingTree', 'claude', 'done', 1, 1, '{{}}');",
        task.summary.id
    ));
    let fx = Fx {
        svc,
        _tmp: tmp,
        ws,
        repo,
        task: task.summary,
        sha,
        _root: root,
    };
    approve(&fx, "rev-1", &fx.sha);
    approve(&fx, "rev-free", &fx.sha);
    fx
}

fn publish(f: &Fx) {
    f.svc
        .record_review_task_link("rev-1", &f.sha, TaskLinkKind::Commit, &f.sha)
        .unwrap()
        .unwrap();
    f.svc
        .record_review_task_link("rev-1", &f.sha, TaskLinkKind::PullRequest, PR)
        .unwrap()
        .unwrap();
}

/// The review's approval, consumed by the commit `sha`.
fn approve(f: &Fx, run: &str, sha: &str) {
    f.svc.exec_batch_for_tests(&format!(
        "INSERT INTO review_approvals (id, run_id, tree_id, decision, decided_ms, consumed_ms, target_ref)
             VALUES ('ap-{run}-{sha}', '{run}', 't', 'approved', 1, 2, '{sha}');"
    ));
}

#[test]
fn publish_records_links_once_and_the_chip_lookup_is_workspace_scoped() {
    let f = fx(true);
    publish(&f);
    publish(&f); // idempotent
    let links = f.svc.task_links(&f.ws, &f.task.id).unwrap();
    assert_eq!(links.len(), 2);
    let chips = f.svc.task_links_for_urls(&f.ws, &[PR.to_string()]).unwrap();
    assert_eq!(chips.len(), 1);
    assert_eq!(chips[0].task_key, f.task.stable_key);
    assert!(chips[0].spec_key.as_deref().unwrap().starts_with("SPEC-"));
    assert_eq!(chips[0].repo_id, f.repo);
    // Another workspace sees nothing.
    let other = f.svc.create_workspace_group("Other").unwrap();
    assert!(f
        .svc
        .task_links_for_urls(&other.id, &[PR.to_string()])
        .unwrap()
        .is_empty());
    assert!(f.svc.task_links(&other.id, &f.task.id).unwrap().is_empty());
    // A review without a task run records nothing; bad values are refused.
    assert!(f
        .svc
        .record_review_task_link("rev-free", &f.sha, TaskLinkKind::PullRequest, PR)
        .unwrap()
        .is_none());
    assert!(f
        .svc
        .record_review_task_link(
            "rev-1",
            &f.sha,
            TaskLinkKind::PullRequest,
            "javascript:alert(1)"
        )
        .is_err());
    assert!(f
        .svc
        .record_review_task_link("rev-1", "not-a-sha", TaskLinkKind::Commit, "not-a-sha")
        .is_err());
}

#[test]
fn links_need_a_consumed_approval_of_that_commit() {
    let f = fx(true);
    let other = "1234567890abcdef1234567890abcdef12345678";
    // Approved for another commit, or a commit link that is not the sha.
    assert!(f
        .svc
        .record_review_task_link("rev-1", other, TaskLinkKind::PullRequest, PR)
        .is_err());
    assert!(f
        .svc
        .record_review_task_link("rev-1", &f.sha, TaskLinkKind::Commit, other)
        .is_err());
    // Unconsumed or rejected approvals do not count.
    f.svc.exec_batch_for_tests(&format!(
        "INSERT INTO task_runs (id, task_id, repo_id, state, started_ms)
             VALUES ('run-2', '{}', '{}', 'completed', 1);
         INSERT INTO review_runs (id, source_session_id, chain_id, round, scope, provider,
             state, created_ms, updated_ms, task_run_id, run_json)
             VALUES ('rev-2', 's', 'c3', 1, 'workingTree', 'claude', 'done', 1, 1, 'run-2', '{{}}');
         INSERT INTO review_approvals (id, run_id, tree_id, decision, decided_ms, consumed_ms, target_ref)
             VALUES ('x1', 'rev-2', 't', 'approved', 1, NULL, '{other}'),
                    ('x2', 'rev-2', 't', 'rejected', 1, 2, '{other}');",
        f.task.id, f.repo
    ));
    assert!(f
        .svc
        .record_review_task_link("rev-2", other, TaskLinkKind::PullRequest, PR)
        .is_err());
    assert!(f.svc.task_links(&f.ws, &f.task.id).unwrap().is_empty());
}

#[test]
fn ci_uses_the_commit_of_the_same_review_and_filters_by_head_sha() {
    let f = fx(true);
    let other = "1234567890abcdef1234567890abcdef12345678";
    // Another review of the task committed `other` (no PR from it).
    f.svc.exec_batch_for_tests(
        "INSERT INTO review_runs (id, source_session_id, chain_id, round, scope, provider,
             state, created_ms, updated_ms, task_run_id, run_json)
             VALUES ('rev-3', 's', 'c4', 1, 'workingTree', 'claude', 'done', 1, 1, 'run-1', '{}');",
    );
    approve(&f, "rev-3", other);
    publish(&f);
    f.svc
        .record_review_task_link("rev-3", other, TaskLinkKind::Commit, other)
        .unwrap();
    let client = gh(&[
        (other, "completed", Some("failure")),
        (&f.sha, "completed", Some("success")),
    ]);
    let res = record_ci_result(&f.svc, &client, &f.ws, &f.task.id, PR).unwrap();
    assert_eq!(res.commit_sha, f.sha);
    assert_eq!(res.result, EvidenceResult::Pass);
    assert!(endpoints()
        .iter()
        .any(|e| e.contains(&format!("head_sha={}", f.sha))));
}

#[test]
fn record_ci_stores_one_ci_evidence_row_and_run_links() {
    let f = fx(true);
    publish(&f);
    let client = gh(&[
        (&f.sha, "completed", Some("success")),
        (&f.sha, "completed", Some("skipped")),
        (
            "0000000000000000000000000000000000000000",
            "completed",
            Some("failure"),
        ),
    ]);
    let res = record_ci_result(&f.svc, &client, &f.ws, &f.task.id, PR).unwrap();
    assert_eq!(res.result, EvidenceResult::Pass);
    assert_eq!(res.run_count, 2);
    assert_eq!(res.evidence.len(), 1);
    let ev = &res.evidence[0];
    assert_eq!(ev.kind, EvidenceKind::Ci);
    assert_eq!(ev.task_id.as_deref(), Some(f.task.id.as_str()));
    assert!(ev.tree_id.is_some(), "tree of the approved commit");
    assert_eq!(ev.recorded_by, "user");
    let ci_links = f
        .svc
        .task_links(&f.ws, &f.task.id)
        .unwrap()
        .into_iter()
        .filter(|l| l.kind == TaskLinkKind::CiRun)
        .count();
    assert_eq!(ci_links, 2);

    let failing = gh(&[(&f.sha, "completed", Some("failure"))]);
    let res = record_ci_result(&f.svc, &failing, &f.ws, &f.task.id, PR).unwrap();
    assert_eq!(res.result, EvidenceResult::Fail);
}

#[test]
fn record_ci_refuses_without_links_spec_finished_runs_or_scope() {
    let f = fx(true);
    let ok = || gh(&[(&f.sha, "completed", Some("success"))]);
    // No PR link yet.
    assert!(matches!(
        record_ci_result(&f.svc, &ok(), &f.ws, &f.task.id, PR),
        Err(AppError::NotFound(_))
    ));
    publish(&f);
    // Still running, or no run for the commit.
    let running = gh(&[(&f.sha, "in_progress", None)]);
    assert!(matches!(
        record_ci_result(&f.svc, &running, &f.ws, &f.task.id, PR),
        Err(AppError::Conflict(_))
    ));
    assert!(matches!(
        record_ci_result(&f.svc, &gh(&[]), &f.ws, &f.task.id, PR),
        Err(AppError::InvalidInput(_))
    ));
    // Another PR URL, a foreign workspace.
    assert!(record_ci_result(
        &f.svc,
        &ok(),
        &f.ws,
        &f.task.id,
        "https://github.com/o/r/pull/8"
    )
    .is_err());
    let other = f.svc.create_workspace_group("Other").unwrap();
    assert!(record_ci_result(&f.svc, &ok(), &other.id, &f.task.id, PR).is_err());
    // No evidence was written by any refusal.
    assert!(f.svc.list_all_evidence(&f.task_spec()).unwrap().is_empty());

    // A task without a spec.
    let g = fx(false);
    publish(&g);
    let ok2 = gh(&[(&g.sha, "completed", Some("success"))]);
    assert!(matches!(
        record_ci_result(&g.svc, &ok2, &g.ws, &g.task.id, PR),
        Err(AppError::InvalidInput(_))
    ));
}

#[test]
fn ci_evidence_is_bound_to_the_spec_revision_the_commit_was_approved_against() {
    let f = fx(true);
    publish(&f);
    let client = || gh(&[(&f.sha, "completed", Some("success"))]);
    // No spec revision on the approval: the current one is used.
    let res = record_ci_result(&f.svc, &client(), &f.ws, &f.task.id, PR).unwrap();
    let current = res.evidence[0].spec_revision_hash.clone();
    // A task-bound approval: the evidence carries its revision, not today's.
    let approved = "ab".repeat(32);
    assert_ne!(current, approved);
    f.svc.exec_batch_for_tests(&format!(
        "UPDATE review_approvals SET spec_revision_hash = '{approved}' WHERE run_id = 'rev-1';"
    ));
    let res = record_ci_result(&f.svc, &client(), &f.ws, &f.task.id, PR).unwrap();
    assert_eq!(res.evidence[0].spec_revision_hash, approved);
}

impl Fx {
    fn task_spec(&self) -> String {
        self.svc
            .get_task(&self.ws, &self.task.id)
            .unwrap()
            .spec_id
            .unwrap()
    }
}
