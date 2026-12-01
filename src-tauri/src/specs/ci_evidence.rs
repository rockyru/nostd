//! "Record CI result" for a task's linked pull request (SC-16, SDD-016).
//!
//! Only on the user's click: reads the GitHub Actions runs of the task's
//! approved commit through the read-only `gh` transport and stores one
//! SC-10 evidence row of kind `ci`. Nothing is recorded automatically.

use std::path::Path;
use std::process::{Command, Stdio};

use serde::Serialize;

use crate::error::AppError;
use crate::github::{GitHubClient, GitHubTransport, GitHubWorkflowRun};
use crate::storage::{
    pull_slug, EvidenceInput, EvidenceKind, EvidenceResult, EvidenceRow, StorageService,
    TaskLinkKind,
};
use crate::workspace::scope::{self, RepoScope};

const MAX_RUNS_IN_OUTPUT: usize = 30;
/// At most this many pages of 100 runs for one commit.
const MAX_CI_PAGES: u32 = 3;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CiRecordResult {
    pub result: EvidenceResult,
    pub commit_sha: String,
    pub run_count: usize,
    pub evidence: Vec<EvidenceRow>,
}

/// pass: every run completed with success / skipped / neutral; fail:
/// any other conclusion. Runs still queued or in progress refuse.
pub fn ci_verdict(runs: &[&GitHubWorkflowRun]) -> Result<EvidenceResult, AppError> {
    if runs.is_empty() {
        return Err(AppError::InvalidInput(
            "No CI runs found for the approved commit yet".into(),
        ));
    }
    if runs.iter().any(|r| r.status != "completed") {
        return Err(AppError::Conflict(
            "CI is still running for this commit; record the result when it finishes".into(),
        ));
    }
    let ok = runs.iter().all(|r| {
        matches!(
            r.conclusion.as_deref(),
            Some("success") | Some("skipped") | Some("neutral")
        )
    });
    Ok(if ok {
        EvidenceResult::Pass
    } else {
        EvidenceResult::Fail
    })
}

fn tree_of(root: &Path, sha: &str) -> Option<String> {
    let out = Command::new(crate::platform::resolve_git_binary())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{sha}^{{tree}}"),
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let t = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && t.len() >= 40 && t.bytes().all(|b| b.is_ascii_hexdigit())).then_some(t)
}

/// Records the CI result of `pull_url` (a pull request link of the task)
/// as evidence of the task's spec.
pub fn record_ci_result<T: GitHubTransport>(
    storage: &StorageService,
    client: &GitHubClient<T>,
    workspace_id: &str,
    task_id: &str,
    pull_url: &str,
) -> Result<CiRecordResult, AppError> {
    // Workspace-scoped: a foreign task id is not found.
    let task = storage.get_task(workspace_id, task_id)?;
    let links = storage.task_links(workspace_id, task_id)?;
    let pr = links
        .iter()
        .find(|l| l.kind == TaskLinkKind::PullRequest && l.url == pull_url)
        .ok_or_else(|| AppError::NotFound("Pull request link of this task".into()))?;
    let spec_id = task.spec_id.clone().ok_or_else(|| {
        AppError::InvalidInput("CI evidence belongs to a spec; link one to the task".into())
    })?;
    let commit = links
        .iter()
        .find(|l| {
            l.kind == TaskLinkKind::Commit
                && l.repo_id == pr.repo_id
                && l.review_run_id.is_some()
                && l.review_run_id == pr.review_run_id
        })
        .ok_or_else(|| AppError::NotFound("Approved commit of this pull request".into()))?;
    let sha = commit.url.clone();
    let (slug, number) = pull_slug(pull_url)?;
    let all = client.list_workflow_runs_for_sha(&slug, &sha, MAX_CI_PAGES)?;
    let runs: Vec<&GitHubWorkflowRun> = all.iter().filter(|r| r.head_sha == sha).collect();
    let result = ci_verdict(&runs)?;
    // CI ran on the approved commit, so it is evidence for the spec revision
    // that approval was bound to; a spec edited since must not inherit it.
    // Approvals without a bound spec revision fall back to the current one.
    let approved_spec = match commit.review_run_id.as_deref() {
        Some(run) => storage
            .list_review_approvals(run)?
            .into_iter()
            .filter(|a| a.consumed_ms.is_some() && a.target_ref.as_deref() == Some(sha.as_str()))
            .find_map(|a| a.spec_revision_hash),
        None => None,
    };
    let spec_hash = match approved_spec {
        Some(h) => h,
        None => crate::specs::workflow::fresh_hashes(storage, workspace_id, &spec_id)?
            .0
            .ok_or_else(|| AppError::Conflict("The spec file of this task is missing".into()))?,
    };
    let root = scope::resolve_scope(
        storage,
        &RepoScope {
            workspace_id: workspace_id.to_string(),
            repo_ids: vec![pr.repo_id.clone()],
            ..Default::default()
        },
    )
    .ok()
    .and_then(|s| s.repos.into_iter().next())
    .map(|r| r.canonical_root);
    let tree_id = root.as_deref().and_then(|r| tree_of(r, &sha));
    let mut output = String::new();
    for r in runs.iter().take(MAX_RUNS_IN_OUTPUT) {
        output.push_str(&format!(
            "{} #{}: {} {}\n",
            r.name,
            r.run_number,
            r.conclusion.as_deref().unwrap_or("none"),
            r.html_url
        ));
    }
    let short = &sha[..sha.len().min(12)];
    let evidence = storage.insert_evidence(&EvidenceInput {
        spec_id,
        task_id: Some(task_id.to_string()),
        criterion_keys: Vec::new(),
        requirement_key: None,
        repo_id: pr.repo_id.clone(),
        run_id: None,
        kind: EvidenceKind::Ci,
        command_id: None,
        result,
        tree_id,
        spec_revision_hash: spec_hash,
        output: Some(output),
        note: Some(format!("GitHub Actions for {slug}#{number} at {short}")),
        recorded_by: "user".into(),
        location: None,
    })?;
    for r in &runs {
        if let Err(e) = storage.record_ci_task_link(task_id, &pr.repo_id, &r.html_url) {
            eprintln!("nostd: CI run link not recorded: {}", e.code());
        }
    }
    Ok(CiRecordResult {
        result,
        commit_sha: sha,
        run_count: runs.len(),
        evidence,
    })
}

#[cfg(test)]
#[path = "ci_evidence_tests.rs"]
mod tests;
