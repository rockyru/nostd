//! Persisted code review evidence (SC-03, ADR 0003 decision 3).
//!
//! Review runs, their findings and approvals live in SQLite instead of the
//! webview's localStorage. The frontend still renders the full run document
//! (`run_json`, which embeds the reviewer's report); the indexed columns and
//! the `review_findings` / `review_approvals` tables are derived from it on
//! save so Rust (commit gate, later SDD-010 / CE-08 consumers) can query them.
//!
//! Every field is validated and bounded; free text is redacted before it is
//! stored. Finding status in `review_findings` is authoritative: a list
//! rebuilds the run's dismissed ids from it. An approval is single use: the
//! approved commit claims it, and a failed commit releases it again.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{map_sqlite_err, now_ms, StorageService};
use crate::agents::redaction::redact_secrets;
use crate::error::AppError;
use crate::git::{self, ReviewCommitResult, ReviewDiffScope};

/// Largest serialized run document (run fields plus the full report).
pub const MAX_REVIEW_RUN_JSON_BYTES: usize = 256 * 1024;
/// Most runs kept; the oldest beyond this are pruned on save.
const MAX_REVIEW_RUNS: i64 = 1_000;
pub const DEFAULT_REVIEW_LIST_LIMIT: u32 = 100;
pub const MAX_REVIEW_LIST_LIMIT: u32 = 100;
/// Most rows one legacy import accepts.
pub const MAX_LEGACY_IMPORT_ROWS: usize = 500;

const MAX_KEY_LEN: usize = 200;
const MAX_FINDINGS: usize = 200;
const MAX_FILES: usize = 2_000;
const MAX_PARSE_ERROR_CHARS: usize = 4_000;
const MAX_PATH_LEN: usize = 4_096;
const MAX_SUMMARY_CHARS: usize = 10_000;
const MAX_FINDING_TEXT_CHARS: usize = 10_000;
const MAX_TITLE_CHARS: usize = 4_000;
const MAX_REQUIREMENTS_CHARS: usize = 20_000;
const MAX_SHORT_TEXT_CHARS: usize = 500;
const MAX_REASON_CHARS: usize = 1_000;
const MAX_COMMIT_MESSAGE_CHARS: usize = 5_000;
const MAX_POLICY_BYTES: usize = 16 * 1024;
/// Length of the summary column (the full summary stays in the report).
const SUMMARY_COLUMN_CHARS: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoredReviewFinding {
    pub id: String,
    pub severity: String,
    pub category: String,
    pub title: String,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub suggestion: Option<String>,
    /// Requirement ids of a task-linked review (SC-11).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requirement_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoredReviewCategory {
    pub category: String,
    pub status: String,
    #[serde(default)]
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StoredReviewReport {
    pub verdict: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub findings: Vec<StoredReviewFinding>,
    #[serde(default)]
    pub categories: Vec<StoredReviewCategory>,
    #[serde(default)]
    pub parse_error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewPullRef {
    pub number: u64,
    pub title: String,
    pub base_ref: String,
    pub head_ref: String,
}

/// The commit made from an approved review (frontend `ReviewApproval`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewCommitInfo {
    pub approved_at: u64,
    pub sha: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewDismissal {
    pub reason: String,
    pub at: u64,
}

/// One review run as the frontend store holds it (`ReviewRun` in
/// `src/stores/review.ts`). Unknown fields are dropped.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRunDoc {
    pub review_session_id: String,
    pub source_session_id: String,
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    pub billing_mode: String,
    #[serde(default)]
    pub reviewer_billing_mode: Option<String>,
    pub depth: String,
    pub scope: ReviewDiffScope,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub truncated: bool,
    /// Changed files the reviewer was not shown; a commit still includes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreviewed_files: Vec<String>,
    pub status: String,
    pub started_at: u64,
    #[serde(default)]
    pub finished_at: Option<u64>,
    #[serde(default)]
    pub report: Option<StoredReviewReport>,
    #[serde(default)]
    pub dismissed_ids: Vec<String>,
    #[serde(default)]
    pub policy: Option<serde_json::Value>,
    #[serde(default)]
    pub requirements: Option<String>,
    pub source_title: String,
    pub chain_id: String,
    pub round: u32,
    #[serde(default)]
    pub auto_fix_rounds: u32,
    #[serde(default)]
    pub loop_ended: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<ReviewPullRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    #[serde(default)]
    pub tree_id: Option<String>,
    #[serde(default)]
    pub approval: Option<ReviewCommitInfo>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismissals: Option<BTreeMap<String, ReviewDismissal>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_schema: Option<u8>,
    /// Set when content was dropped to fit the storage bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage_truncated: Option<bool>,
    /// Task-linked review (SC-11): the spec and plan revisions it reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_link: Option<ReviewTaskLink>,
    /// Integration review of a workspace task (SC-12): its findings are
    /// recorded against this SC-02 task. Advisory; never committed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub integration_task_id: Option<String>,
}

/// The task / spec / plan revisions of a task-linked review (SC-11). Set by
/// `agent_build_review`; it never changes once saved.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewTaskLink {
    pub task_id: String,
    pub task_run_id: String,
    pub spec_id: String,
    pub spec_revision_hash: String,
    #[serde(default)]
    pub plan_revision_hash: Option<String>,
    #[serde(default)]
    pub requirement_ids: Vec<String>,
    #[serde(default)]
    pub package_id: Option<String>,
}

/// The extended fingerprint of a task-linked approval (SC-11): besides the
/// tree id, the spec.md and plan.md hashes and the branch the commit goes to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskFingerprint {
    pub spec_revision_hash: Option<String>,
    pub plan_revision_hash: Option<String>,
    pub target_ref: Option<String>,
}

impl TaskFingerprint {
    /// The first part that differs from `now`, as a refusal reason.
    pub fn mismatch(&self, now: &TaskFingerprint) -> Option<&'static str> {
        if self.spec_revision_hash != now.spec_revision_hash {
            Some("spec.md changed since the approval. Review the change again.")
        } else if self.plan_revision_hash != now.plan_revision_hash {
            Some("plan.md changed since the approval. Review the change again.")
        } else if self.target_ref != now.target_ref {
            Some("The target branch changed since the approval. Approve it again on this branch.")
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FindingStatus {
    Open,
    Resolved,
    Dismissed,
}

impl FindingStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Resolved => "resolved",
            Self::Dismissed => "dismissed",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "resolved" => Self::Resolved,
            "dismissed" => Self::Dismissed,
            _ => Self::Open,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approved,
    Rejected,
}

impl ApprovalDecision {
    fn as_str(self) -> &'static str {
        match self {
            Self::Approved => "approved",
            Self::Rejected => "rejected",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewFindingRow {
    pub run_id: String,
    pub finding_id: String,
    pub severity: String,
    pub category: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    pub title: String,
    pub status: FindingStatus,
    pub dismissal_reason: Option<String>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewApprovalRow {
    pub id: String,
    pub run_id: String,
    pub tree_id: String,
    pub decision: ApprovalDecision,
    pub decided_ms: u64,
    pub consumed_ms: Option<u64>,
    pub target_ref: Option<String>,
    /// SC-11: set for task-linked approvals (extended fingerprint).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_revision_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_revision_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_branch: Option<String>,
    pub task_bound: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRunRecord {
    pub run: ReviewRunDoc,
    pub task_run_id: Option<String>,
    pub findings: Vec<ReviewFindingRow>,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LegacyImportCounts {
    pub imported: u32,
    /// Already stored (matched by run id); left untouched.
    pub skipped: u32,
    /// Malformed rows that were not imported.
    pub rejected: u32,
    /// Positions of the rejected rows in the input.
    pub rejected_indexes: Vec<u32>,
}

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::InvalidInput(msg.into())
}

fn validate_key(kind: &str, v: &str) -> Result<(), AppError> {
    let ok = !v.is_empty()
        && v.len() <= MAX_KEY_LEN
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'));
    if ok {
        Ok(())
    } else {
        Err(invalid(format!("Invalid {kind}")))
    }
}

fn validate_text(kind: &str, v: &str, max_chars: usize, multiline: bool) -> Result<(), AppError> {
    if v.chars().count() > max_chars {
        return Err(invalid(format!("{kind} is too long")));
    }
    let bad = v
        .chars()
        .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')));
    if bad {
        return Err(invalid(format!("{kind} contains control characters")));
    }
    Ok(())
}

fn validate_opt_text(
    kind: &str,
    v: Option<&str>,
    max_chars: usize,
    multiline: bool,
) -> Result<(), AppError> {
    v.map_or(Ok(()), |v| validate_text(kind, v, max_chars, multiline))
}

fn validate_one_of(kind: &str, v: &str, allowed: &[&str]) -> Result<(), AppError> {
    if allowed.contains(&v) {
        Ok(())
    } else {
        Err(invalid(format!("Invalid {kind}: {v}")))
    }
}

fn validate_hex(kind: &str, v: &str) -> Result<(), AppError> {
    if !v.is_empty() && v.len() <= 64 && v.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(invalid(format!("Invalid {kind}")))
    }
}

fn validate_simple_token(kind: &str, v: &str, max: usize) -> Result<(), AppError> {
    let ok = !v.is_empty()
        && v.len() <= max
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(invalid(format!("Invalid {kind}")))
    }
}

const SEVERITIES: &[&str] = &["critical", "high", "medium", "low", "info"];

fn severity_rank(s: &str) -> usize {
    SEVERITIES
        .iter()
        .position(|x| *x == s)
        .unwrap_or(SEVERITIES.len())
}

fn scope_str(scope: ReviewDiffScope) -> &'static str {
    match scope {
        ReviewDiffScope::WorkingTree => "workingTree",
        ReviewDiffScope::Staged => "staged",
        ReviewDiffScope::Branch => "branch",
    }
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// One line: newlines and tabs become spaces, other control characters
/// are dropped; redacted and at most `max` characters.
fn clean_line(s: &str, max: usize) -> String {
    let flat: String = s
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    truncate_chars(&redact_secrets(&flat), max)
}

/// Redacted, without control characters (newlines kept when `multiline`),
/// at most `max` characters.
fn clean_text(s: &str, max: usize, multiline: bool) -> String {
    let kept: String = s
        .chars()
        .filter(|c| !c.is_control() || (multiline && matches!(c, '\n' | '\t')))
        .collect();
    truncate_chars(&redact_secrets(&kept), max)
}

impl ReviewRunDoc {
    /// Checks the structure (ids, enums, hashes, numbers) and rejects only
    /// those. Text produced by the reviewer, git or the user is cleaned
    /// instead: control characters stripped, secrets redacted, lengths and
    /// lists bounded (`truncated` set when files are dropped). Category
    /// passes that predate the "listed as checked" rule are hidden.
    pub fn validated(mut self) -> Result<Self, AppError> {
        validate_key("review id", &self.review_session_id)?;
        validate_key("source session id", &self.source_session_id)?;
        validate_key("chain id", &self.chain_id)?;
        validate_simple_token("provider", &self.provider, 64)?;
        validate_simple_token("billing mode", &self.billing_mode, 32)?;
        if let Some(m) = self.reviewer_billing_mode.as_deref() {
            validate_simple_token("reviewer billing mode", m, 32)?;
        }
        validate_one_of(
            "depth",
            &self.depth,
            &["light", "standard", "focused", "deep"],
        )?;
        validate_one_of("status", &self.status, &["running", "done"])?;
        if self.round == 0 || self.round > 1_000 || self.auto_fix_rounds > 100 {
            return Err(invalid("Invalid review round"));
        }
        if let Some(t) = self.tree_id.as_deref() {
            validate_hex("tree id", t)?;
        }
        if let Some(o) = self.outcome.as_deref() {
            validate_one_of("outcome", o, &["cancelled"])?;
        }
        validate_opt_text(
            "Working folder",
            self.workdir.as_deref(),
            MAX_PATH_LEN,
            false,
        )?;
        if let Some(policy) = &self.policy {
            if policy.is_null() {
                self.policy = None;
            } else if !policy.is_object() || policy.to_string().len() > MAX_POLICY_BYTES {
                return Err(invalid("Invalid review policy"));
            }
        }
        match self.report_schema {
            None | Some(2) => {}
            Some(_) => return Err(invalid("Unknown report schema")),
        }

        self.model = self
            .model
            .as_deref()
            .map(|m| clean_line(m, MAX_KEY_LEN))
            .filter(|m| !m.is_empty());
        self.branch = self.branch.as_deref().map(|b| clean_line(b, 300));
        if self.files.len() > MAX_FILES {
            self.files.truncate(MAX_FILES);
            self.truncated = true;
        }
        for f in &mut self.files {
            *f = clean_line(f, MAX_PATH_LEN);
        }
        self.unreviewed_files.truncate(MAX_FILES);
        for f in &mut self.unreviewed_files {
            *f = clean_line(f, MAX_PATH_LEN);
        }
        if let Some(report) = self.report.as_mut() {
            validate_report(report)?;
        }
        self.dismissed_ids.truncate(MAX_FINDINGS * 2);
        for id in &self.dismissed_ids {
            validate_key("finding id", id)?;
        }
        if let Some(r) = self.requirements.as_mut() {
            *r = clean_text(r, MAX_REQUIREMENTS_CHARS, true);
        }
        self.source_title = clean_line(&self.source_title, MAX_SHORT_TEXT_CHARS);
        self.loop_ended = self
            .loop_ended
            .as_deref()
            .map(|l| clean_line(l, MAX_SHORT_TEXT_CHARS));
        if let Some(p) = self.pull.as_mut() {
            if p.number == 0 || p.number > u32::MAX as u64 {
                return Err(invalid("Invalid pull request number"));
            }
            p.title = clean_line(&p.title, MAX_SHORT_TEXT_CHARS);
            p.base_ref = clean_line(&p.base_ref, 300);
            p.head_ref = clean_line(&p.head_ref, 300);
        }
        if let Some(a) = self.approval.as_mut() {
            validate_hex("commit sha", &a.sha)?;
            a.branch = a.branch.as_deref().map(|b| clean_line(b, 300));
            a.message = clean_text(&a.message, MAX_COMMIT_MESSAGE_CHARS, true);
            a.pull_url = a.pull_url.as_deref().map(|u| clean_line(u, 2_000));
        }
        if let Some(t) = self.integration_task_id.as_deref() {
            validate_key("task id", t)?;
        }
        if let Some(l) = self.task_link.as_mut() {
            validate_key("task id", &l.task_id)?;
            validate_key("task run id", &l.task_run_id)?;
            validate_key("spec id", &l.spec_id)?;
            validate_hex("spec revision hash", &l.spec_revision_hash)?;
            if let Some(h) = l.plan_revision_hash.as_deref() {
                validate_hex("plan revision hash", h)?;
            }
            if let Some(p) = l.package_id.as_deref() {
                validate_key("context package id", p)?;
            }
            l.requirement_ids.truncate(MAX_FINDINGS);
            for id in &l.requirement_ids {
                validate_key("requirement id", id)?;
            }
        }
        if let Some(d) = self.dismissals.as_mut() {
            for id in d.keys() {
                validate_key("finding id", id)?;
            }
            while d.len() > MAX_FINDINGS * 2 {
                d.pop_last();
            }
            for v in d.values_mut() {
                v.reason = clean_text(&v.reason, MAX_REASON_CHARS, true);
            }
        }
        if self.report_schema.is_none() {
            // Reports saved before the reviewer had to list what it checked
            // treated silence as "passed": never show those as passed.
            if let Some(report) = self.report.as_mut() {
                for c in &mut report.categories {
                    if c.status == "passed" {
                        c.status = "notChecked".into();
                    }
                }
            }
        }
        Ok(self)
    }

    fn state(&self) -> &'static str {
        if self.outcome.is_some() {
            "cancelled"
        } else if self.status == "running" {
            "running"
        } else {
            "done"
        }
    }

    fn dismissal_reason(&self, id: &str) -> Option<String> {
        self.dismissals
            .as_ref()
            .and_then(|d| d.get(id))
            .map(|d| d.reason.clone())
            .filter(|r| !r.trim().is_empty())
    }

    /// Drops the least important content, step by step, until the document
    /// fits: the file list, then finding details and suggestions, then the
    /// requirements, then a long summary. Marks the run `storageTruncated`.
    fn shrink_step(&mut self, step: usize) -> bool {
        let changed = match step {
            0 if !self.files.is_empty() || !self.unreviewed_files.is_empty() => {
                self.files.clear();
                self.unreviewed_files.clear();
                self.truncated = true;
                true
            }
            1 => self.report.as_mut().is_some_and(|r| {
                let mut any = false;
                for f in &mut r.findings {
                    if !f.detail.is_empty() || f.suggestion.is_some() {
                        f.detail.clear();
                        f.suggestion = None;
                        any = true;
                    }
                }
                any
            }),
            2 => self.requirements.take().is_some(),
            3 => self.report.as_mut().is_some_and(|r| {
                let short = truncate_chars(&r.summary, 2_000);
                let any = short != r.summary;
                r.summary = short;
                any
            }),
            _ => false,
        };
        if changed {
            self.storage_truncated = Some(true);
        }
        changed
    }
}

fn validate_report(r: &mut StoredReviewReport) -> Result<(), AppError> {
    validate_one_of(
        "verdict",
        &r.verdict,
        &["approve", "changesRequested", "unknown"],
    )?;
    r.summary = clean_text(&r.summary, MAX_SUMMARY_CHARS, true);
    r.findings.truncate(MAX_FINDINGS);
    for f in &mut r.findings {
        validate_key("finding id", &f.id)?;
        validate_one_of("severity", &f.severity, SEVERITIES)?;
        validate_simple_token("category", &f.category, 64)?;
        f.title = clean_line(&f.title, MAX_TITLE_CHARS);
        f.file = f.file.as_deref().map(|p| clean_line(p, MAX_PATH_LEN));
        f.detail = clean_text(&f.detail, MAX_FINDING_TEXT_CHARS, true);
        f.suggestion = f
            .suggestion
            .as_deref()
            .map(|v| clean_text(v, MAX_FINDING_TEXT_CHARS, true));
        f.requirement_ids.truncate(32);
        for id in &f.requirement_ids {
            validate_key("requirement id", id)?;
        }
    }
    r.diagnostics.truncate(MAX_FINDINGS);
    for d in &mut r.diagnostics {
        *d = clean_line(d, MAX_SHORT_TEXT_CHARS);
    }
    if r.categories.len() > 32 {
        return Err(invalid("Too many categories"));
    }
    for c in &r.categories {
        validate_simple_token("category", &c.category, 64)?;
        validate_one_of(
            "category status",
            &c.status,
            &["passed", "findings", "notChecked", "notApplicable"],
        )?;
    }
    r.parse_error = r
        .parse_error
        .as_deref()
        .map(|e| clean_text(e, MAX_PARSE_ERROR_CHARS, true));
    Ok(())
}

fn encode(doc: &ReviewRunDoc) -> Result<String, AppError> {
    serde_json::to_string(doc)
        .map_err(|e| AppError::StorageError(format!("Could not encode review run: {e}")))
}

/// Parses and validates one run document. An oversized document is shrunk
/// (see [`ReviewRunDoc::shrink_step`]) before it is ever refused.
pub fn parse_review_run(value: serde_json::Value) -> Result<(ReviewRunDoc, String), AppError> {
    let doc: ReviewRunDoc =
        serde_json::from_value(value).map_err(|e| invalid(format!("Malformed review run: {e}")))?;
    let mut doc = doc.validated()?;
    let mut json = encode(&doc)?;
    let mut step = 0;
    while json.len() > MAX_REVIEW_RUN_JSON_BYTES && step < 4 {
        if doc.shrink_step(step) {
            json = encode(&doc)?;
        }
        step += 1;
    }
    if json.len() > MAX_REVIEW_RUN_JSON_BYTES {
        return Err(invalid(format!(
            "Review run is too large to save (over {} KB)",
            MAX_REVIEW_RUN_JSON_BYTES / 1024
        )));
    }
    Ok((doc, json))
}

fn validate_task_run_id(id: Option<&str>) -> Result<(), AppError> {
    id.map_or(Ok(()), |id| validate_key("task run id", id))
}

fn upsert_run(
    tx: &Transaction<'_>,
    doc: &ReviewRunDoc,
    json: &str,
    task_run_id: Option<&str>,
) -> Result<(), AppError> {
    let existing: Option<(String, String, String, i64, Option<String>, String)> = tx
        .query_row(
            "SELECT source_session_id, scope, chain_id, round, tree_id, run_json
             FROM review_runs WHERE id = ?1",
            params![doc.review_session_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()
        .map_err(map_sqlite_err)?;
    if let Some((source, scope, chain, round, tree, old_json)) = existing {
        // The spec / plan revisions a task-linked review was built from are
        // part of what it reviewed (SC-11).
        let old_link = serde_json::from_str::<ReviewRunDoc>(&old_json)
            .ok()
            .and_then(|d| d.task_link);
        if old_link.is_some() && old_link != doc.task_link {
            return Err(AppError::Conflict(
                "A saved review cannot change what it reviewed".into(),
            ));
        }
        // The identity of what was reviewed never changes after the fact; an
        // approval recorded against it must keep meaning the same change set.
        let same = source == doc.source_session_id
            && scope == scope_str(doc.scope)
            && chain == doc.chain_id
            && round == doc.round as i64
            && (tree.is_none() || tree == doc.tree_id);
        if !same {
            return Err(AppError::Conflict(
                "A saved review cannot change what it reviewed".into(),
            ));
        }
    }
    let now = now_ms() as i64;
    let summary = doc
        .report
        .as_ref()
        .map(|r| truncate_chars(&r.summary, SUMMARY_COLUMN_CHARS))
        .unwrap_or_default();
    tx.execute(
        "INSERT INTO review_runs (
            id, source_session_id, workdir, chain_id, round, scope, tree_id, branch,
            base_ref, head_ref, pull_number, provider, model, state, verdict, summary,
            created_ms, completed_ms, updated_ms, task_run_id, run_json, task_id
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                   ?17, ?18, ?19, ?20, ?21, ?22)
         ON CONFLICT(id) DO UPDATE SET
            workdir = excluded.workdir,
            tree_id = excluded.tree_id,
            branch = excluded.branch,
            base_ref = excluded.base_ref,
            head_ref = excluded.head_ref,
            pull_number = excluded.pull_number,
            provider = excluded.provider,
            model = excluded.model,
            state = excluded.state,
            verdict = excluded.verdict,
            summary = excluded.summary,
            completed_ms = excluded.completed_ms,
            updated_ms = excluded.updated_ms,
            task_run_id = COALESCE(excluded.task_run_id, review_runs.task_run_id),
            task_id = COALESCE(excluded.task_id, review_runs.task_id),
            run_json = excluded.run_json",
        params![
            doc.review_session_id,
            doc.source_session_id,
            doc.workdir,
            doc.chain_id,
            doc.round as i64,
            scope_str(doc.scope),
            doc.tree_id,
            doc.branch,
            doc.pull.as_ref().map(|p| p.base_ref.clone()),
            doc.pull.as_ref().map(|p| p.head_ref.clone()),
            doc.pull.as_ref().map(|p| p.number as i64),
            doc.provider,
            doc.model,
            doc.state(),
            doc.report.as_ref().map(|r| r.verdict.clone()),
            summary,
            doc.started_at as i64,
            doc.finished_at.map(|v| v as i64),
            now,
            task_run_id,
            json,
            doc.integration_task_id,
        ],
    )
    .map_err(|e| match e {
        rusqlite::Error::SqliteFailure(f, _)
            if (task_run_id.is_some() || doc.integration_task_id.is_some())
                && f.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            invalid("Unknown task run or task")
        }
        other => map_sqlite_err(other),
    })?;
    sync_findings(tx, doc, now)
}

/// Re-derives the run's finding rows from its report. Dismissals in the
/// document become `dismissed`; a status set earlier (through
/// [`StorageService::set_review_finding_status`]) survives a save.
fn sync_findings(tx: &Transaction<'_>, doc: &ReviewRunDoc, now: i64) -> Result<(), AppError> {
    let mut existing: HashMap<String, (String, Option<String>)> = HashMap::new();
    {
        let mut stmt = tx
            .prepare(
                "SELECT finding_id, status, dismissal_reason FROM review_findings WHERE run_id = ?1",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![doc.review_session_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?))
            })
            .map_err(map_sqlite_err)?;
        for row in rows {
            let (id, status, reason) = row.map_err(map_sqlite_err)?;
            existing.insert(id, (status, reason));
        }
    }
    let findings = doc
        .report
        .as_ref()
        .map(|r| r.findings.as_slice())
        .unwrap_or_default();
    let mut seen: HashSet<&str> = HashSet::new();
    let dismissed: HashSet<&str> = doc.dismissed_ids.iter().map(String::as_str).collect();
    for f in findings {
        if !seen.insert(f.id.as_str()) {
            continue;
        }
        let (status, reason) = if dismissed.contains(f.id.as_str()) {
            let prior = existing.get(&f.id).and_then(|(_, r)| r.clone());
            (
                FindingStatus::Dismissed,
                doc.dismissal_reason(&f.id).or(prior),
            )
        } else if let Some((s, r)) = existing.get(&f.id) {
            (FindingStatus::parse(s), r.clone())
        } else {
            (FindingStatus::Open, None)
        };
        let changed = existing
            .get(&f.id)
            .is_none_or(|(s, r)| s != status.as_str() || *r != reason);
        tx.execute(
            "INSERT INTO review_findings (
                run_id, finding_id, severity, category, file, line, title, status,
                dismissal_reason, updated_ms
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(run_id, finding_id) DO UPDATE SET
                severity = excluded.severity,
                category = excluded.category,
                file = excluded.file,
                line = excluded.line,
                title = excluded.title,
                status = excluded.status,
                dismissal_reason = excluded.dismissal_reason,
                updated_ms = CASE WHEN ?11 THEN excluded.updated_ms
                                  ELSE review_findings.updated_ms END",
            params![
                doc.review_session_id,
                f.id,
                f.severity,
                f.category,
                f.file,
                f.line,
                truncate_chars(&f.title, SUMMARY_COLUMN_CHARS),
                status.as_str(),
                reason,
                now,
                changed,
            ],
        )
        .map_err(map_sqlite_err)?;
    }
    for id in existing.keys() {
        if !seen.contains(id.as_str()) {
            tx.execute(
                "DELETE FROM review_findings WHERE run_id = ?1 AND finding_id = ?2",
                params![doc.review_session_id, id],
            )
            .map_err(map_sqlite_err)?;
        }
    }
    Ok(())
}

fn row_to_finding(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReviewFindingRow> {
    Ok(ReviewFindingRow {
        run_id: r.get(0)?,
        finding_id: r.get(1)?,
        severity: r.get(2)?,
        category: r.get(3)?,
        file: r.get(4)?,
        line: r
            .get::<_, Option<i64>>(5)?
            .map(|v| v.clamp(0, u32::MAX as i64) as u32),
        title: r.get(6)?,
        status: FindingStatus::parse(&r.get::<_, String>(7)?),
        dismissal_reason: r.get(8)?,
        updated_ms: r.get::<_, i64>(9)?.max(0) as u64,
    })
}

const FINDING_COLS: &str = "run_id, finding_id, severity, category, file, line, title, status,
     dismissal_reason, updated_ms";

fn row_to_approval(r: &rusqlite::Row<'_>) -> rusqlite::Result<ReviewApprovalRow> {
    let decision: String = r.get(3)?;
    Ok(ReviewApprovalRow {
        id: r.get(0)?,
        run_id: r.get(1)?,
        tree_id: r.get(2)?,
        decision: if decision == "approved" {
            ApprovalDecision::Approved
        } else {
            ApprovalDecision::Rejected
        },
        decided_ms: r.get::<_, i64>(4)?.max(0) as u64,
        consumed_ms: r.get::<_, Option<i64>>(5)?.map(|v| v.max(0) as u64),
        target_ref: r.get(6)?,
        spec_revision_hash: r.get(7)?,
        plan_revision_hash: r.get(8)?,
        target_branch: r.get(9)?,
        task_bound: r.get::<_, i64>(10)? != 0,
    })
}

const APPROVAL_COLS: &str = "id, run_id, tree_id, decision, decided_ms, consumed_ms, target_ref,
     spec_revision_hash, plan_revision_hash, target_branch, task_bound";

/// Overlays the authoritative finding statuses onto the stored document.
fn with_finding_status(mut doc: ReviewRunDoc, findings: &[ReviewFindingRow]) -> ReviewRunDoc {
    let mut dismissals = doc.dismissals.take().unwrap_or_default();
    let mut ids = Vec::new();
    let mut kept = BTreeMap::new();
    for f in findings
        .iter()
        .filter(|f| f.status == FindingStatus::Dismissed)
    {
        ids.push(f.finding_id.clone());
        match (dismissals.remove(&f.finding_id), &f.dismissal_reason) {
            (Some(d), Some(reason)) if d.reason == *reason => {
                kept.insert(f.finding_id.clone(), d);
            }
            (_, Some(reason)) => {
                kept.insert(
                    f.finding_id.clone(),
                    ReviewDismissal {
                        reason: reason.clone(),
                        at: f.updated_ms,
                    },
                );
            }
            _ => {}
        }
    }
    doc.dismissed_ids = ids;
    doc.dismissals = (!kept.is_empty()).then_some(kept);
    doc
}

/// What [`StorageService::claim_review_approval`] needs to check.
#[derive(Debug, Clone, Copy)]
pub struct ApprovalClaim<'a> {
    pub run_id: &'a str,
    pub source_session_id: &'a str,
    pub scope: ReviewDiffScope,
    pub approved_tree: &'a str,
}

impl StorageService {
    /// Inserts or updates a run and re-derives its findings. Any `taskLink`
    /// in the document is ignored: only Rust decides it
    /// ([`Self::save_review_run_linked`]).
    pub fn save_review_run(
        &self,
        run: serde_json::Value,
        task_run_id: Option<&str>,
    ) -> Result<ReviewRunRecord, AppError> {
        self.save_review_run_linked(run, task_run_id, None)
    }

    /// Saves a run with the task link Rust computed for its session (SC-11).
    /// Whatever `taskLink` the renderer sent is replaced: by the link stored
    /// on the first save (it never changes afterwards), else by `link`.
    /// A linked run is saved against the link's task run.
    pub fn save_review_run_linked(
        &self,
        mut run: serde_json::Value,
        task_run_id: Option<&str>,
        link: Option<ReviewTaskLink>,
    ) -> Result<ReviewRunRecord, AppError> {
        validate_task_run_id(task_run_id)?;
        let id = run
            .get("reviewSessionId")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let stored: Option<ReviewTaskLink> = {
            let conn = self.lock_conn()?;
            conn.query_row(
                "SELECT run_json FROM review_runs WHERE id = ?1",
                params![id],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .map_err(map_sqlite_err)?
            .and_then(|j| serde_json::from_str::<ReviewRunDoc>(&j).ok())
            .and_then(|d| d.task_link)
        };
        let link = stored.or(link);
        if let Some(obj) = run.as_object_mut() {
            match &link {
                Some(l) => {
                    obj.insert(
                        "taskLink".into(),
                        serde_json::to_value(l).map_err(|e| invalid(e.to_string()))?,
                    );
                }
                None => {
                    obj.remove("taskLink");
                }
            }
        }
        let linked_run = link.as_ref().map(|l| l.task_run_id.clone());
        let task_run_id = linked_run.as_deref().or(task_run_id);
        let (doc, json) = parse_review_run(run)?;
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        upsert_run(&tx, &doc, &json, task_run_id)?;
        // A review linked to a task run records the task's `review` stage.
        let linked: Option<(Option<String>, String)> = tx
            .query_row(
                "SELECT task_run_id, state FROM review_runs WHERE id = ?1",
                params![doc.review_session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        if let Some((Some(run), state)) = linked {
            super::plans::on_review_saved(&tx, &run, &state)?;
        }
        tx.execute(
            "DELETE FROM review_runs WHERE id IN (
                SELECT id FROM review_runs ORDER BY created_ms DESC, id DESC
                LIMIT -1 OFFSET ?1)",
            params![MAX_REVIEW_RUNS],
        )
        .map_err(map_sqlite_err)?;
        let record = load_record(&tx, &doc.review_session_id)?
            .ok_or_else(|| AppError::NotFound("Review run".into()))?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok(record)
    }

    /// Newest first; optionally only one reviewed session or working folder.
    pub fn list_review_runs(
        &self,
        source_session_id: Option<&str>,
        workdir: Option<&str>,
        limit: Option<u32>,
    ) -> Result<Vec<ReviewRunRecord>, AppError> {
        if let Some(s) = source_session_id {
            validate_key("source session id", s)?;
        }
        validate_opt_text("Working folder", workdir, MAX_PATH_LEN, false)?;
        let limit = limit
            .unwrap_or(DEFAULT_REVIEW_LIST_LIMIT)
            .clamp(1, MAX_REVIEW_LIST_LIMIT);
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id FROM review_runs
                 WHERE (?1 IS NULL OR source_session_id = ?1)
                   AND (?2 IS NULL OR workdir = ?2)
                 ORDER BY created_ms DESC, id DESC LIMIT ?3",
            )
            .map_err(map_sqlite_err)?;
        let ids = stmt
            .query_map(params![source_session_id, workdir, limit], |r| {
                r.get::<_, String>(0)
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        drop(stmt);
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(rec) = load_record(&conn, &id)? {
                out.push(rec);
            }
        }
        Ok(out)
    }

    pub fn delete_review_run(&self, run_id: &str) -> Result<(), AppError> {
        validate_key("review id", run_id)?;
        let conn = self.lock_conn()?;
        let n = conn
            .execute("DELETE FROM review_runs WHERE id = ?1", params![run_id])
            .map_err(map_sqlite_err)?;
        if n == 0 {
            return Err(AppError::NotFound(format!("Review run {run_id}")));
        }
        Ok(())
    }

    pub fn set_review_finding_status(
        &self,
        run_id: &str,
        finding_id: &str,
        status: FindingStatus,
        reason: Option<&str>,
    ) -> Result<ReviewFindingRow, AppError> {
        validate_key("review id", run_id)?;
        validate_key("finding id", finding_id)?;
        let reason = match status {
            FindingStatus::Dismissed => reason
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .map(|r| clean_text(r, MAX_REASON_CHARS, true)),
            _ => None,
        };
        let conn = self.lock_conn()?;
        let n = conn
            .execute(
                "UPDATE review_findings SET status = ?3, dismissal_reason = ?4, updated_ms = ?5
                 WHERE run_id = ?1 AND finding_id = ?2",
                params![run_id, finding_id, status.as_str(), reason, now_ms() as i64],
            )
            .map_err(map_sqlite_err)?;
        if n == 0 {
            return Err(AppError::NotFound(format!("Finding {finding_id}")));
        }
        conn.query_row(
            &format!(
                "SELECT {FINDING_COLS} FROM review_findings WHERE run_id = ?1 AND finding_id = ?2"
            ),
            params![run_id, finding_id],
            row_to_finding,
        )
        .map_err(map_sqlite_err)
    }

    /// Records the user's decision on the exact change set of a finished
    /// review. An approval is only accepted when the review could be
    /// committed: newest review of its session, readable, no open findings
    /// at or above the repository's minimum severity, and the same tree.
    pub fn record_review_approval(
        &self,
        run_id: &str,
        tree_id: &str,
        decision: ApprovalDecision,
    ) -> Result<ReviewApprovalRow, AppError> {
        self.record_review_approval_bound(run_id, tree_id, decision, None)
    }

    /// [`Self::record_review_approval`] for a task-linked review (SC-11):
    /// `task` is the extended fingerprint read just now. It must match the
    /// spec / plan revisions the review was built from, and is stored with
    /// the approval so the commit can re-check every part. A task-linked
    /// review can only be approved with a fingerprint.
    pub fn record_review_approval_bound(
        &self,
        run_id: &str,
        tree_id: &str,
        decision: ApprovalDecision,
        task: Option<&TaskFingerprint>,
    ) -> Result<ReviewApprovalRow, AppError> {
        validate_key("review id", run_id)?;
        validate_hex("tree id", tree_id)?;
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let rec = load_record(&tx, run_id)?
            .ok_or_else(|| AppError::NotFound(format!("Review run {run_id}")))?;
        let doc = &rec.run;
        if doc.pull.is_some() || doc.scope == ReviewDiffScope::Branch {
            return Err(invalid("Pull request reviews are advisory"));
        }
        if doc.integration_task_id.is_some() {
            return Err(invalid(
                "Integration reviews are advisory; approve each repository's own review",
            ));
        }
        if doc.tree_id.as_deref() != Some(tree_id) {
            return Err(AppError::Conflict(
                "The approval does not match the reviewed change set".into(),
            ));
        }
        if decision == ApprovalDecision::Approved {
            match (&doc.task_link, task) {
                (None, None) => {}
                (Some(link), Some(fp)) => {
                    let reviewed = TaskFingerprint {
                        spec_revision_hash: Some(link.spec_revision_hash.clone()),
                        plan_revision_hash: link.plan_revision_hash.clone(),
                        target_ref: fp.target_ref.clone(),
                    };
                    if let Some(why) = reviewed.mismatch(fp) {
                        let why = why.replace("the approval", "the review");
                        return Err(AppError::Conflict(why));
                    }
                }
                (Some(_), None) => {
                    return Err(AppError::Conflict(
                        "This review belongs to a task; its spec and plan could not be checked"
                            .into(),
                    ))
                }
                (None, Some(_)) => return Err(invalid("This review is not linked to a task")),
            }
            let Some(report) = doc.report.as_ref().filter(|_| doc.state() == "done") else {
                return Err(invalid("The review has not finished"));
            };
            if report.parse_error.is_some() {
                return Err(invalid("The review result could not be read"));
            }
            if doc.approval.is_some() {
                return Err(AppError::Conflict("Already committed".into()));
            }
            let min = doc
                .policy
                .as_ref()
                .and_then(|p| p.get("minSeverity"))
                .and_then(|v| v.as_str())
                .map(severity_rank)
                .unwrap_or(SEVERITIES.len());
            let blocking = rec
                .findings
                .iter()
                .any(|f| f.status == FindingStatus::Open && severity_rank(&f.severity) <= min);
            if blocking {
                return Err(invalid("Fix or dismiss the open findings first"));
            }
            let newer: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM review_runs
                     WHERE source_session_id = ?1 AND id <> ?2 AND created_ms > ?3",
                    params![doc.source_session_id, run_id, doc.started_at as i64],
                    |r| r.get(0),
                )
                .map_err(map_sqlite_err)?;
            if newer > 0 {
                return Err(AppError::Conflict("A newer review exists".into()));
            }
            let pending = tx
                .query_row(
                    &format!(
                        "SELECT {APPROVAL_COLS} FROM review_approvals
                         WHERE run_id = ?1 AND tree_id = ?2 AND decision = 'approved'
                           AND consumed_ms IS NULL
                         ORDER BY decided_ms DESC LIMIT 1"
                    ),
                    params![run_id, tree_id],
                    row_to_approval,
                )
                .optional()
                .map_err(map_sqlite_err)?;
            if let Some(p) = pending {
                let same = !p.task_bound
                    || task.is_some_and(|fp| {
                        fp.spec_revision_hash == p.spec_revision_hash
                            && fp.plan_revision_hash == p.plan_revision_hash
                            && fp.target_ref == p.target_branch
                    });
                if same {
                    tx.commit().map_err(map_sqlite_err)?;
                    return Ok(p);
                }
                // An unused approval for other revisions or another branch
                // can never be used now; a fresh one replaces it.
                tx.execute(
                    "UPDATE review_approvals SET decision = 'rejected' WHERE id = ?1",
                    params![p.id],
                )
                .map_err(map_sqlite_err)?;
            }
        }
        let id = Uuid::new_v4().to_string();
        let fp = task.filter(|_| decision == ApprovalDecision::Approved);
        tx.execute(
            "INSERT INTO review_approvals (id, run_id, tree_id, decision, decided_ms,
                spec_revision_hash, plan_revision_hash, target_branch, task_bound)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                run_id,
                tree_id,
                decision.as_str(),
                now_ms() as i64,
                fp.and_then(|f| f.spec_revision_hash.clone()),
                fp.and_then(|f| f.plan_revision_hash.clone()),
                fp.and_then(|f| f.target_ref.clone()),
                fp.is_some() as i64
            ],
        )
        .map_err(map_sqlite_err)?;
        let row = tx
            .query_row(
                &format!("SELECT {APPROVAL_COLS} FROM review_approvals WHERE id = ?1"),
                params![id],
                row_to_approval,
            )
            .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok(row)
    }

    /// Takes the unconsumed approval for exactly this run, session, scope and
    /// tree before committing. Single use: a second claim fails. Returns the
    /// approval id for [`Self::finish_review_approval`].
    pub fn claim_review_approval(&self, claim: &ApprovalClaim<'_>) -> Result<String, AppError> {
        self.claim_review_approval_bound(claim).map(|(id, _)| id)
    }

    /// [`Self::claim_review_approval`], also returning the extended
    /// fingerprint of a task-linked approval (SC-11).
    pub fn claim_review_approval_bound(
        &self,
        claim: &ApprovalClaim<'_>,
    ) -> Result<(String, Option<TaskFingerprint>), AppError> {
        validate_key("review id", claim.run_id)?;
        validate_hex("tree id", claim.approved_tree)?;
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let row: Option<(String, String, Option<String>)> = tx
            .query_row(
                "SELECT source_session_id, scope, tree_id FROM review_runs WHERE id = ?1",
                params![claim.run_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let Some((source, scope, tree)) = row else {
            return Err(AppError::NotFound(format!("Review run {}", claim.run_id)));
        };
        if source != claim.source_session_id
            || scope != scope_str(claim.scope)
            || tree.as_deref() != Some(claim.approved_tree)
        {
            return Err(AppError::Conflict(
                "The approval does not match the reviewed change set".into(),
            ));
        }
        let row: Option<ReviewApprovalRow> = tx
            .query_row(
                &format!(
                    "SELECT {APPROVAL_COLS} FROM review_approvals
                     WHERE run_id = ?1 AND tree_id = ?2 AND decision = 'approved'
                       AND consumed_ms IS NULL
                     ORDER BY decided_ms DESC LIMIT 1"
                ),
                params![claim.run_id, claim.approved_tree],
                row_to_approval,
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let fp = row
            .as_ref()
            .filter(|r| r.task_bound)
            .map(|r| TaskFingerprint {
                spec_revision_hash: r.spec_revision_hash.clone(),
                plan_revision_hash: r.plan_revision_hash.clone(),
                target_ref: r.target_branch.clone(),
            });
        let id = row.map(|r| r.id);
        let Some(id) = id else {
            return Err(AppError::Conflict(
                "No unused approval for this review. Approve it again.".into(),
            ));
        };
        tx.execute(
            "UPDATE review_approvals SET consumed_ms = ?2 WHERE id = ?1 AND consumed_ms IS NULL",
            params![id, now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok((id, fp))
    }

    /// Completes a claim: records the commit on success, or releases the
    /// approval again when the commit was refused (e.g. the tree changed).
    pub fn finish_review_approval(
        &self,
        approval_id: &str,
        commit_sha: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        match commit_sha {
            Some(sha) => {
                validate_hex("commit sha", sha)?;
                conn.execute(
                    "UPDATE review_approvals SET target_ref = ?2 WHERE id = ?1",
                    params![approval_id, sha],
                )
            }
            None => conn.execute(
                "UPDATE review_approvals SET consumed_ms = NULL
                 WHERE id = ?1 AND target_ref IS NULL",
                params![approval_id],
            ),
        }
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    /// The approved commit: claims the approval, then lets
    /// [`git::git_commit_approved`] refuse a changed tree exactly as before.
    /// A refused commit releases the approval; a successful one keeps it
    /// consumed with the commit sha as its target.
    pub fn commit_approved_review(
        &self,
        dir: &Path,
        claim: &ApprovalClaim<'_>,
        message: &str,
    ) -> Result<ReviewCommitResult, AppError> {
        self.commit_approved_review_checked(dir, claim, message, &|| {
            Err(AppError::Conflict(
                "This approval belongs to a task; its spec and plan could not be checked".into(),
            ))
        })
    }

    /// [`Self::commit_approved_review`] for any review. For a task-linked
    /// approval, `current` reads the extended fingerprint right before the
    /// git write and every part must still match (SC-11); a mismatch
    /// releases the approval and refuses with the specific reason. Approvals
    /// without a fingerprint never call `current` (behaviour unchanged).
    pub fn commit_approved_review_checked(
        &self,
        dir: &Path,
        claim: &ApprovalClaim<'_>,
        message: &str,
        current: &dyn Fn() -> Result<TaskFingerprint, AppError>,
    ) -> Result<ReviewCommitResult, AppError> {
        let (approval, fp) = self.claim_review_approval_bound(claim)?;
        if let Some(fp) = fp {
            let refused = match current() {
                Ok(now) => fp.mismatch(&now).map(|w| AppError::Conflict(w.into())),
                Err(e) => Some(e),
            };
            if let Some(e) = refused {
                self.finish_review_approval(&approval, None)?;
                return Err(e);
            }
        }
        match git::git_commit_approved(dir, claim.scope, claim.approved_tree, message) {
            Ok(res) => {
                // The commit exists; failing to record its sha must not
                // report it as failed. The approval stays consumed.
                if let Err(e) = self.finish_review_approval(&approval, Some(&res.sha)) {
                    eprintln!(
                        "nostd: could not record the commit of review {}: {e}",
                        claim.run_id
                    );
                }
                Ok(res)
            }
            Err(e) => {
                self.finish_review_approval(&approval, None)?;
                Err(e)
            }
        }
    }

    /// One stored run (with authoritative finding status).
    pub fn get_review_run(&self, run_id: &str) -> Result<Option<ReviewRunRecord>, AppError> {
        validate_key("review id", run_id)?;
        let conn = self.lock_conn()?;
        load_record(&conn, run_id)
    }

    /// Integration reviews recorded against a task (SC-12), newest first.
    pub fn integration_reviews_for_task(
        &self,
        task_id: &str,
    ) -> Result<Vec<ReviewRunRecord>, AppError> {
        validate_key("task id", task_id)?;
        let conn = self.lock_conn()?;
        let ids: Vec<String> = {
            let mut stmt = conn
                .prepare(
                    "SELECT id FROM review_runs WHERE task_id = ?1
                     ORDER BY created_ms DESC, id DESC LIMIT 20",
                )
                .map_err(map_sqlite_err)?;
            let rows = stmt
                .query_map(params![task_id], |r| r.get::<_, String>(0))
                .map_err(map_sqlite_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sqlite_err)?;
            rows
        };
        let mut out = Vec::new();
        for id in ids {
            if let Some(r) = load_record(&conn, &id)? {
                out.push(r);
            }
        }
        Ok(out)
    }

    /// The newest review linked to a task run (SC-11 drift).
    pub fn latest_review_for_task_run(
        &self,
        task_run_id: &str,
    ) -> Result<Option<ReviewRunRecord>, AppError> {
        validate_key("task run id", task_run_id)?;
        let conn = self.lock_conn()?;
        let id: Option<String> = conn
            .query_row(
                "SELECT id FROM review_runs WHERE task_run_id = ?1
                 ORDER BY created_ms DESC, id DESC LIMIT 1",
                params![task_run_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        match id {
            Some(id) => load_record(&conn, &id),
            None => Ok(None),
        }
    }

    pub fn list_review_approvals(&self, run_id: &str) -> Result<Vec<ReviewApprovalRow>, AppError> {
        validate_key("review id", run_id)?;
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {APPROVAL_COLS} FROM review_approvals WHERE run_id = ?1
                 ORDER BY decided_ms ASC, id ASC"
            ))
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![run_id], row_to_approval)
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    /// Imports the legacy `nostd.review.runs` localStorage array. Each row is
    /// validated on its own: malformed rows are counted and skipped, rows
    /// already stored (same run id) are left untouched, so a retry is safe.
    pub fn import_legacy_review_runs(
        &self,
        rows: Vec<serde_json::Value>,
    ) -> Result<LegacyImportCounts, AppError> {
        if rows.len() > MAX_LEGACY_IMPORT_ROWS {
            return Err(invalid(format!(
                "At most {MAX_LEGACY_IMPORT_ROWS} saved reviews can be imported"
            )));
        }
        let mut counts = LegacyImportCounts::default();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        for (i, value) in rows.into_iter().enumerate() {
            let Ok((doc, json)) = parse_review_run(value) else {
                counts.rejected += 1;
                counts.rejected_indexes.push(i as u32);
                continue;
            };
            let exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM review_runs WHERE id = ?1",
                    params![doc.review_session_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(map_sqlite_err)?;
            if exists.is_some() {
                counts.skipped += 1;
                continue;
            }
            upsert_run(&tx, &doc, &json, None)?;
            // A commit already made from this review: keep it as a consumed
            // approval so it can never be used again.
            if let (Some(a), Some(tree)) = (&doc.approval, &doc.tree_id) {
                tx.execute(
                    "INSERT INTO review_approvals
                        (id, run_id, tree_id, decision, decided_ms, consumed_ms, target_ref)
                     VALUES (?1, ?2, ?3, 'approved', ?4, ?4, ?5)",
                    params![
                        Uuid::new_v4().to_string(),
                        doc.review_session_id,
                        tree,
                        a.approved_at as i64,
                        a.sha
                    ],
                )
                .map_err(map_sqlite_err)?;
            }
            counts.imported += 1;
        }
        tx.execute(
            "DELETE FROM review_runs WHERE id IN (
                SELECT id FROM review_runs ORDER BY created_ms DESC, id DESC
                LIMIT -1 OFFSET ?1)",
            params![MAX_REVIEW_RUNS],
        )
        .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok(counts)
    }
}

fn load_record(
    conn: &rusqlite::Connection,
    run_id: &str,
) -> Result<Option<ReviewRunRecord>, AppError> {
    let row: Option<(String, Option<String>)> = conn
        .query_row(
            "SELECT run_json, task_run_id FROM review_runs WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .map_err(map_sqlite_err)?;
    let Some((json, task_run_id)) = row else {
        return Ok(None);
    };
    let doc: ReviewRunDoc = serde_json::from_str(&json)
        .map_err(|e| AppError::StorageError(format!("Corrupt review run {run_id}: {e}")))?;
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {FINDING_COLS} FROM review_findings WHERE run_id = ?1"
        ))
        .map_err(map_sqlite_err)?;
    let mut findings = stmt
        .query_map(params![run_id], row_to_finding)
        .map_err(map_sqlite_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_sqlite_err)?;
    // Report order, so dismissed ids read like the report.
    let order: HashMap<&str, usize> = doc
        .report
        .as_ref()
        .map(|r| {
            r.findings
                .iter()
                .enumerate()
                .map(|(i, f)| (f.id.as_str(), i))
                .collect()
        })
        .unwrap_or_default();
    findings.sort_by_key(|f| {
        order
            .get(f.finding_id.as_str())
            .copied()
            .unwrap_or(usize::MAX)
    });
    let run = with_finding_status(doc, &findings);
    Ok(Some(ReviewRunRecord {
        run,
        task_run_id,
        findings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn svc() -> StorageService {
        StorageService::open_in_memory().unwrap()
    }

    fn tree() -> String {
        "a".repeat(40)
    }

    fn run_json(id: &str, started: u64) -> serde_json::Value {
        json!({
            "reviewSessionId": id,
            "sourceSessionId": "src-1",
            "provider": "claude-terminal",
            "model": null,
            "billingMode": "subscription",
            "reviewerBillingMode": "subscription",
            "depth": "standard",
            "scope": "workingTree",
            "branch": "main",
            "files": ["src/a.ts"],
            "truncated": false,
            "status": "done",
            "startedAt": started,
            "finishedAt": started + 10,
            "report": {
                "verdict": "changesRequested",
                "summary": "Two issues.",
                "findings": [
                    {"id": "f1", "severity": "high", "category": "performance", "title": "Slow",
                     "file": "src/a.ts", "line": 3, "detail": "d", "suggestion": null},
                    {"id": "f2", "severity": "low", "category": "quality", "title": "Nit",
                     "file": null, "line": null, "detail": "d", "suggestion": "s"}
                ],
                "categories": [
                    {"category": "security", "status": "passed", "count": 0},
                    {"category": "performance", "status": "findings", "count": 1}
                ],
                "parseError": null
            },
            "dismissedIds": [],
            "policy": null,
            "requirements": "do the thing",
            "sourceTitle": "Task",
            "chainId": id,
            "round": 1,
            "autoFixRounds": 0,
            "loopEnded": null,
            "workdir": "/tmp/repo",
            "treeId": tree(),
            "approval": null,
            "reportSchema": 2
        })
    }

    fn dismiss_all(v: &mut serde_json::Value) {
        v["dismissedIds"] = json!(["f1", "f2"]);
        v["dismissals"] = json!({"f1": {"reason": "False positive", "at": 5}});
    }

    #[test]
    fn save_list_round_trip_and_columns() {
        let s = svc();
        let rec = s.save_review_run(run_json("r1", 100), None).unwrap();
        assert_eq!(rec.findings.len(), 2);
        assert!(rec.findings.iter().all(|f| f.status == FindingStatus::Open));
        s.save_review_run(run_json("r2", 200), None).unwrap();
        let list = s.list_review_runs(None, None, None).unwrap();
        assert_eq!(
            list.iter()
                .map(|r| r.run.review_session_id.as_str())
                .collect::<Vec<_>>(),
            ["r2", "r1"]
        );
        let back: ReviewRunDoc = serde_json::from_value(run_json("r1", 100)).unwrap();
        assert_eq!(list[1].run, back);
        assert_eq!(
            s.list_review_runs(Some("other"), None, None).unwrap().len(),
            0
        );
        assert_eq!(
            s.list_review_runs(None, Some("/tmp/repo"), Some(1))
                .unwrap()
                .len(),
            1
        );
        let conn = s.lock_conn().unwrap();
        let (state, summary, scope): (String, String, String) = conn
            .query_row(
                "SELECT state, summary, scope FROM review_runs WHERE id = 'r1'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (state.as_str(), summary.as_str(), scope.as_str()),
            ("done", "Two issues.", "workingTree")
        );
    }

    #[test]
    fn dismissals_map_to_finding_status_and_back() {
        let s = svc();
        let mut v = run_json("r1", 100);
        s.save_review_run(v.clone(), None).unwrap();
        dismiss_all(&mut v);
        let rec = s.save_review_run(v, None).unwrap();
        let f1 = rec.findings.iter().find(|f| f.finding_id == "f1").unwrap();
        assert_eq!(f1.status, FindingStatus::Dismissed);
        assert_eq!(f1.dismissal_reason.as_deref(), Some("False positive"));
        assert_eq!(rec.run.dismissed_ids, ["f1", "f2"]);
        assert_eq!(rec.run.dismissals.as_ref().unwrap()["f1"].at, 5);

        // A status set directly survives a later save without it.
        let row = s
            .set_review_finding_status("r1", "f2", FindingStatus::Open, Some("ignored"))
            .unwrap();
        assert_eq!(row.dismissal_reason, None);
        let rec = s.list_review_runs(None, None, None).unwrap().remove(0);
        assert_eq!(rec.run.dismissed_ids, ["f1"]);
        s.set_review_finding_status("r1", "f2", FindingStatus::Resolved, None)
            .unwrap();
        s.save_review_run(run_json("r1", 100), None).unwrap();
        let rec = s.list_review_runs(None, None, None).unwrap().remove(0);
        let f2 = rec.findings.iter().find(|f| f.finding_id == "f2").unwrap();
        assert_eq!(f2.status, FindingStatus::Resolved);
        assert!(matches!(
            s.set_review_finding_status("r1", "nope", FindingStatus::Open, None),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn size_limits_and_validation() {
        let s = svc();
        // Oversized: the file list goes first and the run is marked.
        let mut v = run_json("big", 100);
        v["report"]["findings"][0]["detail"] = json!("x".repeat(9_000));
        v["files"] = json!((0..400)
            .map(|i| format!("{}{i}", "p".repeat(900)))
            .collect::<Vec<_>>());
        let rec = s.save_review_run(v, None).unwrap();
        assert!(rec.run.files.is_empty() && rec.run.truncated);
        assert_eq!(rec.run.storage_truncated, Some(true));
        assert_eq!(
            rec.run.report.as_ref().unwrap().findings[0].detail.len(),
            9_000
        );
        // Then finding details.
        let mut v = run_json("big2", 100);
        let findings: Vec<_> = (0..100)
            .map(|i| {
                json!({"id": format!("f{i}"), "severity": "low", "category": "quality",
                "title": "t", "detail": "d".repeat(5_000), "suggestion": "s"})
            })
            .collect();
        v["report"]["findings"] = json!(findings);
        let rec = s.save_review_run(v, None).unwrap();
        let report = rec.run.report.unwrap();
        assert_eq!(report.findings.len(), 100);
        assert!(report
            .findings
            .iter()
            .all(|f| f.detail.is_empty() && f.suggestion.is_none()));
        // Only when nothing droppable is left is it refused.
        let mut v = run_json("huge", 100);
        let findings: Vec<_> = (0..MAX_FINDINGS)
            .map(|i| {
                json!({"id": format!("f{i}"), "severity": "low", "category": "quality",
                "title": "t".repeat(MAX_TITLE_CHARS), "detail": ""})
            })
            .collect();
        v["report"]["findings"] = json!(findings);
        let err = s.save_review_run(v, None).unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
        for id in ["big", "big2"] {
            s.delete_review_run(id).unwrap();
        }

        for (path, bad) in [
            ("/reviewSessionId", json!("../x")),
            ("/depth", json!("extreme")),
            ("/scope", json!("everything")),
            ("/treeId", json!("not-hex")),
            ("/round", json!(0)),
            ("/report/findings/0/severity", json!("urgent")),
            ("/report/categories/0/status", json!("great")),
            ("/outcome", json!("exploded")),
            ("/report/findings/0/id", json!("bad id")),
            ("/files", json!("not a list")),
        ] {
            let mut v = run_json("r1", 100);
            match v.pointer_mut(path) {
                Some(slot) => *slot = bad,
                None => {
                    v[&path[1..]] = bad;
                }
            }
            assert!(
                matches!(s.save_review_run(v, None), Err(AppError::InvalidInput(_))),
                "{path} accepted"
            );
        }
        assert!(s.list_review_runs(None, None, None).unwrap().is_empty());
        assert!(matches!(
            s.save_review_run(run_json("r1", 1), Some("no-such-run")),
            Err(AppError::InvalidInput(_))
        ));
    }

    #[test]
    fn reviewer_and_git_text_is_cleaned_not_refused() {
        let s = svc();
        let mut v = run_json("r1", 100);
        v["report"]["findings"][0]["title"] = json!(format!(
            "two\nlines\tand\u{0007}{}",
            "t".repeat(MAX_TITLE_CHARS)
        ));
        v["report"]["findings"][0]["file"] =
            json!(format!("src/\u{001b}a.ts{}", "p".repeat(MAX_PATH_LEN)));
        v["report"]["summary"] = json!("s".repeat(MAX_SUMMARY_CHARS + 50));
        v["report"]["parseError"] = json!("e".repeat(MAX_PARSE_ERROR_CHARS + 50));
        v["files"] = json!((0..MAX_FILES + 5)
            .map(|i| format!("f\u{0000}{i}.ts"))
            .collect::<Vec<_>>());
        v["branch"] = json!("feat/\u{0007}x");
        let rec = s.save_review_run(v, None).unwrap();
        let run = rec.run;
        let report = run.report.as_ref().unwrap();
        let f = &report.findings[0];
        assert!(f.title.starts_with("two lines and"));
        assert_eq!(f.title.chars().count(), MAX_TITLE_CHARS);
        assert!(f.file.as_deref().unwrap().starts_with("src/a.ts"));
        assert_eq!(f.file.as_deref().unwrap().chars().count(), MAX_PATH_LEN);
        assert_eq!(report.summary.chars().count(), MAX_SUMMARY_CHARS);
        assert_eq!(
            report.parse_error.as_deref().unwrap().chars().count(),
            MAX_PARSE_ERROR_CHARS
        );
        assert_eq!(run.files.len(), MAX_FILES);
        assert!(run.truncated);
        assert_eq!(run.files[0], "f0.ts");
        assert_eq!(run.branch.as_deref(), Some("feat/x"));
        assert_eq!(rec.findings[0].title.chars().count(), SUMMARY_COLUMN_CHARS);
    }

    #[test]
    fn identity_of_a_saved_review_is_immutable() {
        let s = svc();
        s.save_review_run(run_json("r1", 100), None).unwrap();
        let mut v = run_json("r1", 100);
        v["treeId"] = json!("b".repeat(40));
        assert!(matches!(
            s.save_review_run(v, None),
            Err(AppError::Conflict(_))
        ));
        let mut v = run_json("r1", 100);
        v["sourceSessionId"] = json!("src-2");
        assert!(matches!(
            s.save_review_run(v, None),
            Err(AppError::Conflict(_))
        ));
    }

    #[test]
    fn secrets_are_redacted_and_unproven_passes_hidden() {
        let s = svc();
        let mut v = run_json("r1", 100);
        v["report"]["summary"] = json!("leaked ghp_abcdefghijklmnopqrstuvwxyz0123456789 here");
        v["requirements"] = json!(format!(
            "{}\u{001b}",
            "r".repeat(MAX_REQUIREMENTS_CHARS + 10)
        ));
        v["sourceTitle"] = json!("bad\u{0007}title");
        v.as_object_mut().unwrap().remove("reportSchema");
        let rec = s.save_review_run(v, None).unwrap();
        // Prompt context is bounded and cleaned instead of refused.
        assert_eq!(rec.run.source_title, "badtitle");
        let req = rec.run.requirements.as_deref().unwrap();
        assert_eq!(req.chars().count(), MAX_REQUIREMENTS_CHARS);
        assert!(!req.contains('\u{001b}'));
        let report = rec.run.report.unwrap();
        assert!(!report
            .summary
            .contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
        assert_eq!(report.categories[0].status, "notChecked");
        // Schema 2 keeps the reviewer's listed passes.
        let rec = s.save_review_run(run_json("r2", 200), None).unwrap();
        assert_eq!(rec.run.report.unwrap().categories[0].status, "passed");
    }

    #[test]
    fn delete_cascades_to_findings_and_approvals() {
        let s = svc();
        let mut v = run_json("r1", 100);
        dismiss_all(&mut v);
        s.save_review_run(v, None).unwrap();
        s.record_review_approval("r1", &tree(), ApprovalDecision::Approved)
            .unwrap();
        s.delete_review_run("r1").unwrap();
        let conn = s.lock_conn().unwrap();
        for t in ["review_findings", "review_approvals"] {
            let n: i64 = conn
                .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(n, 0, "{t}");
        }
        drop(conn);
        assert!(matches!(
            s.delete_review_run("r1"),
            Err(AppError::NotFound(_))
        ));
    }

    #[test]
    fn approval_requires_a_committable_review_and_is_consumed_once() {
        let s = svc();
        let t = tree();
        s.save_review_run(run_json("r1", 100), None).unwrap();
        // Open findings block approval.
        assert!(matches!(
            s.record_review_approval("r1", &t, ApprovalDecision::Approved),
            Err(AppError::InvalidInput(_))
        ));
        let mut v = run_json("r1", 100);
        dismiss_all(&mut v);
        s.save_review_run(v, None).unwrap();
        // A different tree is refused.
        assert!(matches!(
            s.record_review_approval("r1", &"b".repeat(40), ApprovalDecision::Approved),
            Err(AppError::Conflict(_))
        ));
        let a = s
            .record_review_approval("r1", &t, ApprovalDecision::Approved)
            .unwrap();
        // Recording twice reuses the pending approval.
        let again = s
            .record_review_approval("r1", &t, ApprovalDecision::Approved)
            .unwrap();
        assert_eq!(a.id, again.id);

        let claim = ApprovalClaim {
            run_id: "r1",
            source_session_id: "src-1",
            scope: ReviewDiffScope::WorkingTree,
            approved_tree: &t,
        };
        // Wrong session, scope or tree: refused without consuming.
        for bad in [
            ApprovalClaim {
                source_session_id: "src-2",
                ..claim
            },
            ApprovalClaim {
                scope: ReviewDiffScope::Staged,
                ..claim
            },
            ApprovalClaim {
                approved_tree: &"c".repeat(40),
                ..claim
            },
        ] {
            assert!(matches!(
                s.claim_review_approval(&bad),
                Err(AppError::Conflict(_))
            ));
        }
        let id = s.claim_review_approval(&claim).unwrap();
        assert_eq!(id, a.id);
        assert!(matches!(
            s.claim_review_approval(&claim),
            Err(AppError::Conflict(_))
        ));
        // A refused commit releases the claim; a successful one keeps it.
        s.finish_review_approval(&id, None).unwrap();
        let id = s.claim_review_approval(&claim).unwrap();
        s.finish_review_approval(&id, Some(&"d".repeat(40)))
            .unwrap();
        s.finish_review_approval(&id, None).unwrap();
        let rows = s.list_review_approvals("r1").unwrap();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].consumed_ms.is_some());
        assert_eq!(rows[0].target_ref.as_deref(), Some("d".repeat(40).as_str()));
        assert!(matches!(
            s.claim_review_approval(&claim),
            Err(AppError::Conflict(_))
        ));

        // A newer review of the same session blocks approving the old one.
        s.save_review_run(run_json("r0", 50), None).unwrap();
        let mut old = run_json("r0", 50);
        dismiss_all(&mut old);
        s.save_review_run(old, None).unwrap();
        assert!(matches!(
            s.record_review_approval("r0", &t, ApprovalDecision::Approved),
            Err(AppError::Conflict(_))
        ));
    }

    #[test]
    fn approval_refused_for_pull_running_and_unreadable_reviews() {
        let s = svc();
        let t = tree();
        let mut pull = run_json("p1", 100);
        pull["sourceSessionId"] = json!("pr:7");
        pull["scope"] = json!("branch");
        pull["pull"] = json!({"number": 7, "title": "t", "baseRef": "main", "headRef": "x"});
        s.save_review_run(pull, None).unwrap();
        assert!(s
            .record_review_approval("p1", &t, ApprovalDecision::Approved)
            .is_err());

        let mut running = run_json("r1", 100);
        running["status"] = json!("running");
        running["report"] = json!(null);
        s.save_review_run(running, None).unwrap();
        assert!(s
            .record_review_approval("r1", &t, ApprovalDecision::Approved)
            .is_err());

        let mut broken = run_json("r1", 100);
        broken["report"] = json!({"verdict": "unknown", "summary": "", "findings": [],
            "categories": [], "parseError": "Review cancelled."});
        broken["outcome"] = json!("cancelled");
        s.save_review_run(broken, None).unwrap();
        assert!(s
            .record_review_approval("r1", &t, ApprovalDecision::Approved)
            .is_err());
        // A rejection can always be recorded for a matching tree.
        let r = s
            .record_review_approval("r1", &t, ApprovalDecision::Rejected)
            .unwrap();
        assert_eq!(r.decision, ApprovalDecision::Rejected);
        assert!(s
            .claim_review_approval(&ApprovalClaim {
                run_id: "r1",
                source_session_id: "src-1",
                scope: ReviewDiffScope::WorkingTree,
                approved_tree: &t,
            })
            .is_err());
    }

    #[test]
    fn legacy_import_is_idempotent_and_rejects_malformed_rows() {
        let s = svc();
        let mut committed = run_json("old-2", 200);
        committed["approval"] = json!({"approvedAt": 300, "sha": "c0ffee".repeat(6) + "0000",
            "branch": "main", "message": "m"});
        dismiss_all(&mut committed);
        let mut legacy_pass = run_json("old-1", 100);
        legacy_pass.as_object_mut().unwrap().remove("reportSchema");
        legacy_pass.as_object_mut().unwrap().remove("model");
        legacy_pass.as_object_mut().unwrap().remove("treeId");
        let mut bad = run_json("bad", 1);
        bad["status"] = json!("weird");
        let rows = vec![
            legacy_pass,
            committed,
            bad,
            json!("not an object"),
            json!({"reviewSessionId": "x"}),
        ];
        let counts = s.import_legacy_review_runs(rows.clone()).unwrap();
        assert_eq!(
            counts,
            LegacyImportCounts {
                imported: 2,
                skipped: 0,
                rejected: 3,
                rejected_indexes: vec![2, 3, 4],
            }
        );
        let again = s.import_legacy_review_runs(rows).unwrap();
        assert_eq!(
            again,
            LegacyImportCounts {
                imported: 0,
                skipped: 2,
                rejected: 3,
                rejected_indexes: vec![2, 3, 4],
            }
        );
        let list = s.list_review_runs(None, None, None).unwrap();
        assert_eq!(list.len(), 2);
        let old1 = list
            .iter()
            .find(|r| r.run.review_session_id == "old-1")
            .unwrap();
        assert_eq!(
            old1.run.report.as_ref().unwrap().categories[0].status,
            "notChecked"
        );
        let old2 = list
            .iter()
            .find(|r| r.run.review_session_id == "old-2")
            .unwrap();
        assert_eq!(old2.run.dismissed_ids, ["f1", "f2"]);
        // The commit already made from a legacy review is a consumed approval.
        let approvals = s.list_review_approvals("old-2").unwrap();
        assert_eq!(approvals.len(), 1);
        assert!(approvals[0].consumed_ms.is_some());
        let t = tree();
        assert!(s
            .claim_review_approval(&ApprovalClaim {
                run_id: "old-2",
                source_session_id: "src-1",
                scope: ReviewDiffScope::WorkingTree,
                approved_tree: &t,
            })
            .is_err());
        assert!(s
            .import_legacy_review_runs(vec![json!({}); MAX_LEGACY_IMPORT_ROWS + 1])
            .is_err());
    }

    #[test]
    fn task_run_link_is_set_null_when_the_run_goes() {
        let s = svc();
        let g = s.create_workspace_group("W").unwrap();
        {
            let conn = s.lock_conn().unwrap();
            conn.execute_batch(&format!(
                "INSERT INTO tasks (id, workspace_id, seq, stable_key, title, state, created_ms, updated_ms)
                     VALUES ('t1', '{}', 1, 'TASK-0001', 'T', 'backlog', 1, 1);
                 INSERT INTO task_runs (id, task_id, repo_id, state, started_ms)
                     VALUES ('tr1', 't1', 'repo', 'completed', 1);",
                g.id
            ))
            .unwrap();
        }
        let rec = s.save_review_run(run_json("r1", 100), Some("tr1")).unwrap();
        assert_eq!(rec.task_run_id.as_deref(), Some("tr1"));
        // A later save without a link keeps it.
        let rec = s.save_review_run(run_json("r1", 100), None).unwrap();
        assert_eq!(rec.task_run_id.as_deref(), Some("tr1"));
        s.lock_conn()
            .unwrap()
            .execute("DELETE FROM task_runs WHERE id = 'tr1'", [])
            .unwrap();
        let rec = s.list_review_runs(None, None, None).unwrap().remove(0);
        assert_eq!(rec.task_run_id, None);
    }

    fn git(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    }

    #[test]
    fn approved_commit_still_refuses_a_changed_tree_and_consumes_once() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["config", "user.name", "nostd-test"]);
        git(repo, &["config", "user.email", "test@nostd.local"]);
        git(repo, &["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "a.txt"]);
        git(repo, &["commit", "-q", "-m", "init"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        let t = git::review_tree_id(repo, ReviewDiffScope::WorkingTree).unwrap();

        let s = svc();
        let mut v = run_json("r1", 100);
        v["treeId"] = json!(t);
        dismiss_all(&mut v);
        s.save_review_run(v, None).unwrap();
        let claim = ApprovalClaim {
            run_id: "r1",
            source_session_id: "src-1",
            scope: ReviewDiffScope::WorkingTree,
            approved_tree: &t,
        };
        // No recorded approval: refused before git runs.
        assert!(matches!(
            s.commit_approved_review(repo, &claim, "m"),
            Err(AppError::Conflict(_))
        ));
        s.record_review_approval("r1", &t, ApprovalDecision::Approved)
            .unwrap();
        // Files edited after the review: git refuses, the approval survives.
        std::fs::write(repo.join("a.txt"), "three\n").unwrap();
        let err = s.commit_approved_review(repo, &claim, "m").unwrap_err();
        assert!(err.to_string().contains("edited after the review"), "{err}");
        assert!(s.list_review_approvals("r1").unwrap()[0]
            .consumed_ms
            .is_none());

        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        let res = s.commit_approved_review(repo, &claim, "Reviewed").unwrap();
        let rows = s.list_review_approvals("r1").unwrap();
        assert!(rows[0].consumed_ms.is_some());
        assert_eq!(rows[0].target_ref.as_deref(), Some(res.sha.as_str()));
        // Single use: the same approval cannot commit again.
        assert!(matches!(
            s.commit_approved_review(repo, &claim, "again"),
            Err(AppError::Conflict(_))
        ));
    }

    fn hash(c: char) -> String {
        std::iter::repeat_n(c, 64).collect()
    }

    fn fp(spec: char, plan: char, target: &str) -> TaskFingerprint {
        TaskFingerprint {
            spec_revision_hash: Some(hash(spec)),
            plan_revision_hash: Some(hash(plan)),
            target_ref: Some(target.into()),
        }
    }

    fn linked_run(id: &str, tree: &str) -> serde_json::Value {
        let mut v = run_json(id, 100);
        v["treeId"] = json!(tree);
        v["taskLink"] = json!({
            "taskId": "t1", "taskRunId": "tr1", "specId": "s1",
            "specRevisionHash": hash('a'), "planRevisionHash": hash('b'),
            "requirementIds": ["REQ-001"], "packageId": null
        });
        dismiss_all(&mut v);
        v
    }

    fn link() -> ReviewTaskLink {
        ReviewTaskLink {
            task_id: "t1".into(),
            task_run_id: "tr1".into(),
            spec_id: "s1".into(),
            spec_revision_hash: hash('a'),
            plan_revision_hash: Some(hash('b')),
            requirement_ids: vec!["REQ-001".into()],
            package_id: None,
        }
    }

    /// Seeds the task run the link names and saves with Rust's link.
    fn save_linked(s: &StorageService, v: serde_json::Value) {
        {
            let conn = s.lock_conn().unwrap();
            conn.execute_batch(
                "INSERT OR IGNORE INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                     VALUES ('g1', 'W', NULL, 1, 1);
                 INSERT OR IGNORE INTO tasks (id, workspace_id, seq, stable_key, title, description, state,
                     workflow_mode, revision, created_ms, updated_ms)
                     VALUES ('t1', 'g1', 1, 'TASK-0001', 'T', '', 'running', 'direct', 1, 1, 1);
                 INSERT OR IGNORE INTO task_runs (id, task_id, repo_id, state, started_ms)
                     VALUES ('tr1', 't1', 'r', 'running', 1);",
            )
            .unwrap();
        }
        s.save_review_run_linked(v, None, Some(link())).unwrap();
    }

    #[test]
    fn rust_decides_the_task_link_not_the_renderer() {
        let s = svc();
        let t = tree();
        // Renderer strips the link: the review is still task-bound.
        let mut stripped = linked_run("r1", &t);
        stripped.as_object_mut().unwrap().remove("taskLink");
        save_linked(&s, stripped);
        let rec = s.get_review_run("r1").unwrap().unwrap();
        assert_eq!(rec.run.task_link, Some(link()));
        assert_eq!(rec.task_run_id.as_deref(), Some("tr1"));
        assert!(matches!(
            s.record_review_approval("r1", &t, ApprovalDecision::Approved),
            Err(AppError::Conflict(_))
        ));
        // A later save without (or with another) link keeps it.
        s.save_review_run(linked_run("r1", &t), None).unwrap();
        let mut plain = linked_run("r1", &t);
        plain.as_object_mut().unwrap().remove("taskLink");
        let rec = s.save_review_run(plain, None).unwrap();
        assert_eq!(rec.run.task_link, Some(link()));
        // Renderer invents a link for a plain review: ignored.
        let rec = s.save_review_run(linked_run("r2", &t), None).unwrap();
        assert!(rec.run.task_link.is_none());
    }

    #[test]
    fn task_linked_approval_binds_spec_plan_and_target() {
        let s = svc();
        let t = tree();
        save_linked(&s, linked_run("r1", &t));
        // A task-linked review is never approved without its fingerprint,
        // nor for revisions other than the reviewed ones.
        assert!(matches!(
            s.record_review_approval("r1", &t, ApprovalDecision::Approved),
            Err(AppError::Conflict(_))
        ));
        let err = s
            .record_review_approval_bound(
                "r1",
                &t,
                ApprovalDecision::Approved,
                Some(&fp('c', 'b', "refs/heads/x")),
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("spec.md changed since the review"),
            "{err}"
        );
        let err = s
            .record_review_approval_bound(
                "r1",
                &t,
                ApprovalDecision::Approved,
                Some(&fp('a', 'c', "refs/heads/x")),
            )
            .unwrap_err();
        assert!(
            err.to_string().contains("plan.md changed since the review"),
            "{err}"
        );
        let row = s
            .record_review_approval_bound(
                "r1",
                &t,
                ApprovalDecision::Approved,
                Some(&fp('a', 'b', "refs/heads/x")),
            )
            .unwrap();
        assert!(row.task_bound);
        assert_eq!(row.spec_revision_hash, Some(hash('a')));
        assert_eq!(row.plan_revision_hash, Some(hash('b')));
        assert_eq!(row.target_branch.as_deref(), Some("refs/heads/x"));
        // The link of a saved review cannot change afterwards.
        // A renderer-sent link change is ignored: the stored link stays.
        let mut moved = linked_run("r1", &t);
        moved["taskLink"]["specRevisionHash"] = json!(hash('c'));
        let rec = s.save_review_run(moved, None).unwrap();
        assert_eq!(
            rec.run.task_link.unwrap().spec_revision_hash,
            hash('a'),
            "the stored link never changes"
        );
        // Plain reviews refuse a fingerprint (nothing to bind it to).
        s.save_review_run(
            {
                let mut v = run_json("plain", 200);
                dismiss_all(&mut v);
                v
            },
            None,
        )
        .unwrap();
        assert!(matches!(
            s.record_review_approval_bound(
                "plain",
                &t,
                ApprovalDecision::Approved,
                Some(&fp('a', 'b', "x"))
            ),
            Err(AppError::InvalidInput(_))
        ));
        let plain = s
            .record_review_approval("plain", &t, ApprovalDecision::Approved)
            .unwrap();
        assert!(!plain.task_bound && plain.spec_revision_hash.is_none());
    }

    #[test]
    fn extended_fingerprint_refuses_commit_after_spec_plan_source_or_target_change() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path();
        git(repo, &["init", "-q", "-b", "main"]);
        git(repo, &["config", "user.name", "nostd-test"]);
        git(repo, &["config", "user.email", "test@nostd.local"]);
        git(repo, &["config", "commit.gpgsign", "false"]);
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(repo, &["add", "a.txt"]);
        git(repo, &["commit", "-q", "-m", "init"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        let t = git::review_tree_id(repo, ReviewDiffScope::WorkingTree).unwrap();

        let s = svc();
        save_linked(&s, linked_run("r1", &t));
        let approved = fp('a', 'b', "refs/heads/main");
        s.record_review_approval_bound("r1", &t, ApprovalDecision::Approved, Some(&approved))
            .unwrap();
        let claim = ApprovalClaim {
            run_id: "r1",
            source_session_id: "src-1",
            scope: ReviewDiffScope::WorkingTree,
            approved_tree: &t,
        };
        let unconsumed = |s: &StorageService| {
            s.list_review_approvals("r1")
                .unwrap()
                .iter()
                .any(|a| a.consumed_ms.is_none() && a.decision == ApprovalDecision::Approved)
        };
        for (now, why) in [
            (fp('c', 'b', "refs/heads/main"), "spec.md changed"),
            (fp('a', 'c', "refs/heads/main"), "plan.md changed"),
            (fp('a', 'b', "refs/heads/other"), "target branch changed"),
        ] {
            let err = s
                .commit_approved_review_checked(repo, &claim, "m", &|| Ok(now.clone()))
                .unwrap_err();
            assert!(err.to_string().contains(why), "{why}: {err}");
            assert!(unconsumed(&s), "a refused commit releases the approval");
        }
        // A failing read is a refusal too.
        assert!(s
            .commit_approved_review_checked(repo, &claim, "m", &|| Err(AppError::NotFound(
                "spec".into()
            )))
            .is_err());
        // Source change: git refuses on the tree id as before.
        std::fs::write(repo.join("a.txt"), "three\n").unwrap();
        let err = s
            .commit_approved_review_checked(repo, &claim, "m", &|| Ok(approved.clone()))
            .unwrap_err();
        assert!(err.to_string().contains("edited after the review"), "{err}");
        assert!(unconsumed(&s));
        // The plain commit path cannot use a task-bound approval.
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        assert!(s.commit_approved_review(repo, &claim, "m").is_err());
        let res = s
            .commit_approved_review_checked(repo, &claim, "Reviewed", &|| Ok(approved.clone()))
            .unwrap();
        assert_eq!(res.branch.as_deref(), Some("main"));
        // Single use.
        assert!(matches!(
            s.commit_approved_review_checked(repo, &claim, "again", &|| Ok(approved.clone())),
            Err(AppError::Conflict(_))
        ));
        assert_eq!(
            git::commit_target_ref(repo).unwrap(),
            "refs/heads/main".to_string()
        );
    }

    #[test]
    fn upgrades_a_v19_database_with_review_approvals() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("v19.db");
        {
            let mut conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            super::super::apply_migrations_through(&mut conn, 19).unwrap();
            conn.execute_batch(&format!(
                "INSERT INTO review_runs (id, source_session_id, chain_id, round, scope, provider,
                    state, created_ms, updated_ms, run_json)
                 VALUES ('r1', 'src-1', 'r1', 1, 'workingTree', 'codex', 'done', 1, 1, '{{}}');
                 INSERT INTO review_approvals (id, run_id, tree_id, decision, decided_ms)
                 VALUES ('a1', 'r1', '{}', 'approved', 2);",
                tree()
            ))
            .unwrap();
        }
        let s = StorageService::open_path(&db).unwrap();
        let rows = s.list_review_approvals("r1").unwrap();
        assert!(!rows[0].task_bound && rows[0].target_branch.is_none());
        let v: i64 = s
            .lock_conn()
            .unwrap()
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(v >= 20);
        assert_eq!(s.list_review_approvals("r1").unwrap().len(), 1);
    }

    #[test]
    fn integration_review_findings_are_recorded_against_the_task_and_never_approved() {
        let s = svc();
        {
            let conn = s.lock_conn().unwrap();
            conn.execute_batch(
                "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                     VALUES ('g1', 'W', NULL, 1, 1);
                 INSERT INTO tasks (id, workspace_id, seq, stable_key, title, description, state,
                     workflow_mode, revision, created_ms, updated_ms)
                     VALUES ('t1', 'g1', 1, 'TASK-0001', 'T', '', 'running', 'direct', 1, 1, 1);",
            )
            .unwrap();
        }
        let mut v = run_json("int-1", 100);
        v["integrationTaskId"] = json!("t1");
        v["treeId"] = serde_json::Value::Null;
        s.save_review_run(v, None).unwrap();
        let recs = s.integration_reviews_for_task("t1").unwrap();
        assert_eq!(recs.len(), 1);
        assert_eq!(recs[0].findings.len(), 2);
        assert_eq!(recs[0].run.integration_task_id.as_deref(), Some("t1"));
        assert!(s
            .record_review_approval("int-1", &tree(), ApprovalDecision::Approved)
            .is_err());
        let mut bad = run_json("int-2", 100);
        bad["integrationTaskId"] = json!("nope");
        assert!(s.save_review_run(bad, None).is_err());
    }

    #[test]
    fn upgrades_a_v13_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("v13.db");
        {
            let mut conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            super::super::apply_migrations_through(&mut conn, 13).unwrap();
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'review_runs'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0);
            conn.execute_batch(
                "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                     VALUES ('g1', 'Old', NULL, 1, 1);",
            )
            .unwrap();
        }
        let s = StorageService::open_path(&db).unwrap();
        assert_eq!(s.list_tasks("g1", None, None, None).unwrap().total, 0);
        s.save_review_run(run_json("r1", 1), None).unwrap();
        assert_eq!(s.list_review_runs(None, None, None).unwrap().len(), 1);
        let v: i64 = s
            .lock_conn()
            .unwrap()
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, super::super::LATEST_SCHEMA_VERSION as i64);
    }
}
