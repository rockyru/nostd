//! Deterministic retrieval v1, budget and guard (SC-08 / CE-03, CE-05,
//! CE-06; CE §6 and §7).
//!
//! Plain Rust over a [`ContextDb`] and roots already resolved by the caller
//! (`workspace::scope::resolve_scope`). No Tauri types.
//!
//! Pipeline: term extraction → ranked candidate lists (FTS5 bm25, path
//! names, explicit paths, changed files, LSP diagnostics) → reciprocal rank
//! fusion (k = 60) with a stable tie-break → guard (deny list, re-read from
//! disk and hash check, secret scan, dedupe) → category budget under a hard
//! total cap. Mandatory instructions (root `AGENTS.md` / `CLAUDE.md`) are
//! reserved first; if they do not fit, the request fails with
//! `insufficient_budget` instead of truncating them.
//!
//! Every number here (budgets, limits, weights) is a tunable default from
//! CE §7, not a measured optimum.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::agents::redaction::{contains_likely_secret, redact_secrets};
use crate::context::chunk::{chunk_text, estimate_tokens};
use crate::context::db::{status, ContextDb, IndexedChunk};
use crate::context::indexer::{head_oid, read_text_checked, SkipReason};
use crate::context::policy::is_denied;
use crate::context::search::fts_expression;
use crate::context::sha256_hex;
use crate::error::AppError;

/// `estimatedTokens` are characters / 4 (CE §7 conservative fallback).
pub const TOKENIZER_ID: &str = "chars/4-estimate";
/// Reciprocal rank fusion constant.
pub const RRF_K: f64 = 60.0;
pub const MIN_BUDGET_TOKENS: usize = 500;
pub const MAX_BUDGET_TOKENS: usize = 64_000;
pub const MAX_REQUEST_QUERY_CHARS: usize = 4_000;
pub const MAX_EXPLICIT_PATHS: usize = 32;
const MAX_PATH_CHARS: usize = 512;
const MAX_TASK_ID_CHARS: usize = 128;
/// FTS terms taken from one request.
const MAX_RETRIEVAL_TERMS: usize = 24;
/// Candidates guarded (re-read, hashed, scanned) per request.
const MAX_CANDIDATES: usize = 300;
/// Diagnostics considered per repository.
pub const MAX_DIAGNOSTICS_PER_REPO: usize = 200;
/// Bytes of `git diff` output considered per repository.
const MAX_DIFF_BYTES: usize = 1024 * 1024;
/// A per-file diff section larger than this is not offered as evidence.
const MAX_DIFF_SECTION_BYTES: usize = 16 * 1024;
/// Instruction files reserved first, at each repository root.
pub const INSTRUCTION_FILES: &[&str] = &["AGENTS.md", "CLAUDE.md"];
/// Stored query preview (redacted) in the manifest.
const MAX_STORED_QUERY_CHARS: usize = 512;

/// Category allocations at the 12k reference budget (CE §7). The 1k for
/// approved memory (SC-14) is taken only by approved records; whatever they
/// leave is spare space that redistribution hands to whichever category
/// still has candidates.
const REFERENCE_BUDGET: usize = 12_000;
const ALLOC_INSTRUCTIONS: usize = 2_000;
const ALLOC_DIFF: usize = 1_000;
const ALLOC_MEMORY: usize = 1_000;
/// Render overhead (CE §7 manifest share), counted during assembly so the
/// rendered Markdown stays within the shown estimate: a fixed header
/// (untrusted-data note, package/strategy/token lines, truncation notes)
/// plus a line per repository, plus per item a provenance line, a heading
/// and fences.
pub const RENDER_HEADER_CHARS: usize = 1_400;
pub const RENDER_REPO_LINE_CHARS: usize = 160;
/// Repository names are cut to this many characters when rendered.
pub const RENDER_REPO_NAME_CHARS: usize = 64;
/// Fixed per-item characters besides the location: list/heading markup,
/// reason brackets, omitted-state note, two fences with a language tag.
const RENDER_ITEM_FIXED_CHARS: usize = 120;

/// Estimated tokens the render adds for one item (location twice).
pub fn item_overhead_tokens(e: &ContextEvidence) -> usize {
    let loc = RENDER_REPO_NAME_CHARS + e.relative_path.chars().count() + 48;
    let reasons: usize = e.reason_codes.iter().map(|r| r.len() + 2).sum();
    estimate_tokens(2 * loc + reasons + RENDER_ITEM_FIXED_CHARS)
}

/// Body text as rendered: a literal `</attached_file` (the composer's
/// attachment delimiter) is broken with a zero-width space.
pub fn neutralize_body(body: &str) -> String {
    body.replace("</attached_file", "<\u{200B}/attached_file")
}

fn body_tokens(body: &str) -> usize {
    estimate_tokens(neutralize_body(body).chars().count())
}

fn item_cost(e: &ContextEvidence) -> usize {
    e.estimated_tokens + item_overhead_tokens(e)
}

fn instruction_evidence(repo_id: &str, name: &str, lines: &[&str], end: usize) -> ContextEvidence {
    let body = lines[..end].join("\n");
    ContextEvidence {
        repo_id: repo_id.to_string(),
        relative_path: name.to_string(),
        start_line: 1,
        end_line: end as i64,
        content_hash: sha256_hex(body.as_bytes()),
        reason_codes: vec![reason::REQUIRED_INSTRUCTION.into()],
        estimated_tokens: body_tokens(&body),
        stale: false,
        kind: EvidenceKind::Instruction,
        category: category::INSTRUCTIONS.into(),
    }
}

pub mod category {
    pub const INSTRUCTIONS: &str = "instructions";
    /// Approved requirements and acceptance criteria (SC-09), mandatory.
    pub const SPEC: &str = "spec";
    pub const CODE: &str = "code";
    pub const TESTS_CONTRACTS: &str = "tests_contracts";
    pub const DIFF_DIAGNOSTICS: &str = "diff_diagnostics";
    /// Approved engineering memory (SC-14).
    pub const MEMORY: &str = "memory";
}

pub mod reason {
    pub const LEXICAL_MATCH: &str = "lexical_match";
    pub const PATH_MATCH: &str = "path_match";
    pub const EXPLICIT_PATH: &str = "explicit_path";
    pub const CHANGED_FILE: &str = "changed_file";
    pub const DIAGNOSTIC: &str = "diagnostic";
    pub const REQUIRED_INSTRUCTION: &str = "required_instruction";
    pub const REQUIRED_REQUIREMENT: &str = "required_requirement";
    pub const REQUIRED_ACCEPTANCE: &str = "required_acceptance_criterion";
    /// From a repository another in-scope repository declares it depends on.
    pub const DECLARED_DEPENDENCY: &str = "declared_dependency";
    /// An approved, non-stale engineering memory record (SC-14).
    pub const APPROVED_MEMORY: &str = "approved_memory";
}

/// Keys of `excludedCounts` (always all present).
pub mod excluded {
    pub const SECRETS: &str = "secrets";
    pub const DENIED: &str = "denied";
    pub const STALE: &str = "stale";
    pub const DUPLICATE: &str = "duplicate";
    pub const BUDGET: &str = "budget";
    pub const UNREADABLE: &str = "unreadable";
    pub const ALL: &[&str] = &[SECRETS, DENIED, STALE, DUPLICATE, BUDGET, UNREADABLE];
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum ContextPurpose {
    Research,
    Implement,
    Validate,
    Review,
    Handoff,
}

/// The existing execution strategy values (no second enum on the frontend;
/// `custom` maps to `balanced` there).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum ContextStrategy {
    Performance,
    Balanced,
    Economy,
    Precision,
    Manual,
}

/// Tunable defaults per strategy (CE §7), not measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrategyParams {
    pub default_budget: usize,
    /// Manual: only explicit paths (plus mandatory instructions).
    pub automatic: bool,
    pub lexical_limit: usize,
    /// Files per path term.
    pub path_limit: usize,
    pub changed_files: usize,
    /// Locate changed chunks from `git diff` hunks (else the first chunk).
    pub use_diff_hunks: bool,
    pub chunks_per_explicit_file: usize,
    pub code_alloc: usize,
    pub tests_alloc: usize,
    pub time_bound: Duration,
}

impl ContextStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Performance => "performance",
            Self::Balanced => "balanced",
            Self::Economy => "economy",
            Self::Precision => "precision",
            Self::Manual => "manual",
        }
    }

    pub fn params(self) -> StrategyParams {
        let base = StrategyParams {
            default_budget: 12_000,
            automatic: true,
            lexical_limit: 40,
            path_limit: 5,
            changed_files: 20,
            use_diff_hunks: true,
            chunks_per_explicit_file: 8,
            code_alloc: 6_000,
            tests_alloc: 1_500,
            time_bound: Duration::from_secs(8),
        };
        match self {
            Self::Balanced => base,
            // Smaller budget, exact matches, minimal expansion.
            Self::Economy => StrategyParams {
                default_budget: 6_000,
                lexical_limit: 15,
                path_limit: 2,
                changed_files: 8,
                chunks_per_explicit_file: 4,
                ..base
            },
            // Fast and bounded: index only for changed files (no diff run
            // unless the diff itself was asked for), tighter time bound.
            Self::Performance => StrategyParams {
                lexical_limit: 30,
                changed_files: 10,
                use_diff_hunks: false,
                time_bound: Duration::from_secs(3),
                ..base
            },
            // Larger budget, wider tests/docs/contracts.
            Self::Precision => StrategyParams {
                default_budget: 24_000,
                lexical_limit: 80,
                path_limit: 8,
                changed_files: 40,
                chunks_per_explicit_file: 16,
                code_alloc: 5_000,
                tests_alloc: 2_500,
                ..base
            },
            Self::Manual => StrategyParams {
                automatic: false,
                lexical_limit: 0,
                path_limit: 0,
                changed_files: 0,
                use_diff_hunks: false,
                ..base
            },
        }
    }
}

impl ContextPurpose {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Research => "research",
            Self::Implement => "implement",
            Self::Validate => "validate",
            Self::Review => "review",
            Self::Handoff => "handoff",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextRequest {
    pub workspace_id: String,
    pub repo_ids: Vec<String>,
    #[serde(default)]
    pub task_id: Option<String>,
    pub purpose: ContextPurpose,
    pub query: String,
    #[serde(default)]
    pub budget_tokens: Option<usize>,
    pub strategy: ContextStrategy,
    /// Repository-relative paths, applied to every repository in scope.
    #[serde(default)]
    pub explicit_paths: Vec<String>,
    #[serde(default)]
    pub include_diff: bool,
    /// Client-chosen id to cancel the retrieval with `context_index_cancel`.
    #[serde(default)]
    pub op_id: Option<String>,
}

impl ContextRequest {
    /// Payload bounds; scope membership is checked by `resolve_scope`.
    pub fn validate(&self) -> Result<(), AppError> {
        if self.query.chars().count() > MAX_REQUEST_QUERY_CHARS || self.query.contains('\0') {
            return Err(AppError::InvalidInput(format!(
                "Query must be at most {MAX_REQUEST_QUERY_CHARS} characters"
            )));
        }
        if self.explicit_paths.len() > MAX_EXPLICIT_PATHS {
            return Err(AppError::InvalidInput(format!(
                "At most {MAX_EXPLICIT_PATHS} explicit paths"
            )));
        }
        for p in &self.explicit_paths {
            if p.chars().count() > MAX_PATH_CHARS || p.contains('\0') {
                return Err(AppError::InvalidInput("Invalid explicit path".into()));
            }
        }
        if let Some(t) = &self.task_id {
            if t.is_empty()
                || t.len() > MAX_TASK_ID_CHARS
                || t.chars().any(|c| c.is_control() || c.is_whitespace())
            {
                return Err(AppError::InvalidInput("Invalid task id".into()));
            }
        }
        if let Some(op) = &self.op_id {
            if op.is_empty()
                || op.len() > 64
                || !op.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                return Err(AppError::InvalidInput("Invalid operation id".into()));
            }
        }
        Ok(())
    }

    pub fn budget(&self) -> usize {
        self.budget_tokens
            .unwrap_or(self.strategy.params().default_budget)
            .clamp(MIN_BUDGET_TOKENS, MAX_BUDGET_TOKENS)
    }
}

/// One LSP diagnostic already published for a file (1-based line).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticHint {
    pub relative_path: String,
    pub line: u32,
    /// LSP severity: 1 error, 2 warning, 3 information, 4 hint.
    pub severity: u8,
}

/// A repository root resolved by the caller, with optional diagnostics.
#[derive(Debug, Clone, Default)]
pub struct RetrievalRoot {
    pub repo_id: String,
    pub canonical_root: PathBuf,
    /// `None`: no LSP session covers this root (recorded as a warning).
    pub diagnostics: Option<Vec<DiagnosticHint>>,
    /// Directory whose working-tree changes and diff are used instead of
    /// the root (a task run's linked worktree, resolved by the caller
    /// through `repo_for_dir`).
    pub diff_root: Option<PathBuf>,
    /// In-scope repositories that declare a dependency on this one (W7
    /// edges, one hop; SC-12). Its evidence gets `declared_dependency`.
    pub declared_dependents: Vec<String>,
    /// Declared dependencies of this repository outside the request's
    /// scope: never included, only named in a warning.
    pub declared_out_of_scope: Vec<String>,
}

/// Declared W7 dependency edges (`(repo, depends_on)`) applied to a request
/// scope (SC-12, CE-04): for each repository in scope, one hop along its
/// declared edges, kept only when the dependency is also in scope.
/// Returns, per in-scope repository, the in-scope repositories that depend
/// on it, and the declared dependencies of each that lie outside the scope.
/// No inferred edges (ADR 0003).
pub fn declared_expansion(
    scope: &[String],
    edges: &[(String, String)],
) -> (BTreeMap<String, Vec<String>>, BTreeMap<String, Vec<String>>) {
    let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut outside: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (from, to) in edges {
        if from == to || !scope.contains(from) {
            continue;
        }
        if scope.contains(to) {
            let v = dependents.entry(to.clone()).or_default();
            if !v.contains(from) {
                v.push(from.clone());
            }
        } else {
            let v = outside.entry(from.clone()).or_default();
            if !v.contains(to) {
                v.push(to.clone());
            }
        }
    }
    (dependents, outside)
}

impl RetrievalRoot {
    fn change_root(&self) -> &Path {
        self.diff_root.as_deref().unwrap_or(&self.canonical_root)
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "lowercase")]
pub enum EvidenceKind {
    Instruction,
    Code,
    Diff,
    /// A requirement or acceptance-criterion line of a spec.md (SC-09).
    Spec,
    /// An approved memory record (SC-14); `relative_path` is
    /// `memory/<id>`, the body comes from `context.db`, not a file.
    Memory,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextEvidence {
    pub repo_id: String,
    pub relative_path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub content_hash: String,
    pub reason_codes: Vec<String>,
    pub estimated_tokens: usize,
    pub stale: bool,
    pub kind: EvidenceKind,
    pub category: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CategoryUse {
    pub allocated: usize,
    pub used: usize,
}

/// Everything except the package id and creation time (those are not part
/// of the digest).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Assembled {
    pub workspace_id: String,
    pub repo_ids: Vec<String>,
    pub task_id: Option<String>,
    pub purpose: ContextPurpose,
    pub strategy: ContextStrategy,
    /// Redacted, truncated copy of the query (provenance only).
    pub query: String,
    pub explicit_paths: Vec<String>,
    pub include_diff: bool,
    pub evidence: Vec<ContextEvidence>,
    pub estimated_tokens: usize,
    pub budget: usize,
    pub tokenizer_id: String,
    pub warnings: Vec<String>,
    pub excluded_counts: BTreeMap<String, usize>,
    pub allocation: BTreeMap<String, CategoryUse>,
    /// HEAD oid per repository (`None` outside Git or unborn).
    pub heads: BTreeMap<String, Option<String>>,
    /// Task stage provenance (SC-09); absent for plain packages, so their
    /// canonical JSON (and digest) is unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_context: Option<TaskContextMeta>,
    /// Worktree a repository's diff was taken from (absent: its root).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub diff_roots: BTreeMap<String, String>,
}

/// What a task stage package was built from (part of the digest).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskContextMeta {
    pub task_id: String,
    pub stage: String,
    pub spec_id: Option<String>,
    /// SHA-256 of spec.md as read for this package.
    pub spec_revision_hash: Option<String>,
    pub plan_revision_hash: Option<String>,
    pub requirement_ids: Vec<String>,
    /// Whether the spec was approved for exactly that spec.md hash.
    pub spec_approved: bool,
}

/// Mandatory spec evidence built by the caller from one file it has just
/// read and secret-checked. `start_line..=end_line` slices to the body
/// whose hash is `content_hash`, so preview re-validation applies as usual.
pub fn spec_line_evidence(
    repo_id: &str,
    rel: &str,
    line: i64,
    body: &str,
    reason: &str,
) -> ContextEvidence {
    ContextEvidence {
        repo_id: repo_id.to_string(),
        relative_path: rel.to_string(),
        start_line: line,
        end_line: line,
        content_hash: sha256_hex(body.as_bytes()),
        reason_codes: vec![reason.to_string()],
        estimated_tokens: body_tokens(body),
        stale: false,
        kind: EvidenceKind::Spec,
        category: category::SPEC.into(),
    }
}

// ---------------------------------------------------------------------------
// Term extraction

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryTerms {
    /// FTS terms (lower-case alphanumeric), priority order, bounded.
    pub words: Vec<String>,
    /// `snake_case`, `camelCase`, `Type::path` identifiers (case kept).
    pub identifiers: Vec<String>,
    /// Path-like tokens (`src/a.rs`, `config.ts`), `:line` stripped.
    pub paths: Vec<String>,
    pub quoted: Vec<String>,
    /// Error codes (`E0308`, `TS2345`) and `error: ...` messages.
    pub errors: Vec<String>,
}

const STOPWORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "how",
    "i", "in", "into", "is", "it", "me", "my", "of", "on", "or", "please", "should", "that", "the",
    "this", "to", "we", "what", "when", "where", "which", "why", "with", "you",
];

fn push_unique(v: &mut Vec<String>, s: String) {
    if !s.is_empty() && !v.contains(&s) {
        v.push(s);
    }
}

fn is_identifier(tok: &str) -> bool {
    let core = tok.replace("::", "");
    if core.chars().count() < 3 {
        return false;
    }
    let mut chars = core.chars();
    let first = chars.next().unwrap_or(' ');
    if !(first.is_alphabetic() || first == '_') {
        return false;
    }
    if !core.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return false;
    }
    let camel = core
        .chars()
        .zip(core.chars().skip(1))
        .any(|(a, b)| a.is_lowercase() && b.is_uppercase());
    core.contains('_') || camel || tok.contains("::")
}

fn is_error_code(tok: &str) -> bool {
    let (prefix, digits) = tok.split_at(tok.find(|c: char| c.is_ascii_digit()).unwrap_or(0));
    matches!(prefix, "E" | "TS" | "CS")
        && (3..=5).contains(&digits.len())
        && digits.chars().all(|c| c.is_ascii_digit())
}

/// A normalised repository-relative path, or `None` for anything that is
/// not one (absolute, `..`, URLs, versions like `1.5`).
pub fn normalize_path_token(raw: &str) -> Option<String> {
    let mut t = raw.trim();
    if t.contains("://") || t.starts_with('/') || t.starts_with('~') || t.contains('\\') {
        return None;
    }
    t = t.strip_prefix("./").unwrap_or(t);
    // `src/a.rs:12` or `src/a.rs:12:4`
    while let Some((head, tail)) = t.rsplit_once(':') {
        if !tail.is_empty() && tail.chars().all(|c| c.is_ascii_digit()) {
            t = head;
        } else {
            break;
        }
    }
    if t.is_empty() || t.contains(':') {
        return None;
    }
    let parts: Vec<&str> = t.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return None;
    }
    let name = parts.last()?;
    let has_ext = name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && (1..=8).contains(&ext.len())
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && !stem.chars().all(|c| c.is_ascii_digit() || c == '.')
    });
    if !(parts.len() > 1 || has_ext) {
        return None;
    }
    if !t
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '@' | '+'))
    {
        return None;
    }
    Some(t.to_string())
}

fn quoted_spans(q: &str) -> Vec<String> {
    let chars: Vec<char> = q.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let opens =
            matches!(c, '"' | '`') || (c == '\'' && (i == 0 || !chars[i - 1].is_alphanumeric()));
        if opens {
            if let Some(len) = chars[i + 1..].iter().position(|&d| d == c || d == '\n') {
                let end = i + 1 + len;
                if chars[end] == c && (2..=120).contains(&len) {
                    let s: String = chars[i + 1..end].iter().collect();
                    let s = s.trim().to_string();
                    if !s.is_empty() {
                        out.push(s);
                    }
                    i = end + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

pub fn extract_terms(query: &str) -> QueryTerms {
    let q: String = query.chars().take(MAX_REQUEST_QUERY_CHARS).collect();
    let mut t = QueryTerms::default();
    for s in quoted_spans(&q) {
        push_unique(&mut t.quoted, s);
    }
    for line in q.lines() {
        let lower = line.to_lowercase();
        for marker in ["error:", "error[", "panicked at"] {
            if let Some(pos) = lower.find(marker) {
                let rest = &line[pos..];
                let rest = rest.split_once(':').map(|(_, r)| r).unwrap_or(rest).trim();
                let msg: String = rest.chars().take(100).collect();
                if msg.chars().count() >= 4 {
                    push_unique(&mut t.errors, msg);
                }
            }
        }
    }
    for raw in q.split_whitespace() {
        let tok = raw.trim_matches(|c: char| {
            matches!(
                c,
                ',' | ';'
                    | '('
                    | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '<'
                    | '>'
                    | '"'
                    | '\''
                    | '`'
                    | '!'
                    | '?'
            )
        });
        let tok = tok.trim_end_matches(['.', ':']);
        if tok.is_empty() {
            continue;
        }
        if let Some(p) = normalize_path_token(tok) {
            push_unique(&mut t.paths, p);
            continue;
        }
        if is_error_code(tok) {
            push_unique(&mut t.errors, tok.to_string());
        } else if is_identifier(tok) {
            push_unique(&mut t.identifiers, tok.to_string());
            for part in tok.split("::").filter(|p| p.len() >= 3) {
                if part != tok {
                    push_unique(&mut t.identifiers, part.to_string());
                }
            }
        }
    }
    // FTS words: exact references first, then the rest of the query.
    let mut ordered = String::new();
    for s in t
        .identifiers
        .iter()
        .chain(&t.errors)
        .chain(&t.quoted)
        .chain(&t.paths)
    {
        ordered.push_str(s);
        ordered.push(' ');
    }
    ordered.push_str(&q);
    for raw in ordered.split(|c: char| !c.is_alphanumeric()) {
        if t.words.len() >= MAX_RETRIEVAL_TERMS {
            break;
        }
        let w: String = raw.to_lowercase().chars().take(64).collect();
        if w.chars().count() < 2 || STOPWORDS.contains(&w.as_str()) {
            continue;
        }
        push_unique(&mut t.words, w);
    }
    t
}

/// Terms whose literal occurrence in a chunk earns the exact-hit boost.
fn exact_needles(t: &QueryTerms) -> Vec<&str> {
    t.identifiers
        .iter()
        .chain(&t.errors)
        .chain(&t.quoted)
        .map(String::as_str)
        .filter(|s| s.chars().count() >= 3)
        .collect()
}

// ---------------------------------------------------------------------------
// Categories

pub fn category_for(rel: &str) -> &'static str {
    let lower = rel.to_ascii_lowercase();
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let dirs: Vec<&str> = lower.split('/').collect();
    let in_test_dir = dirs[..dirs.len().saturating_sub(1)].iter().any(|d| {
        matches!(
            *d,
            "test" | "tests" | "__tests__" | "e2e" | "spec" | "specs"
        )
    });
    let test_name = name.contains(".test.")
        || name.contains(".spec.")
        || name.contains("_test.")
        || name.starts_with("test_");
    let contract = name.ends_with(".proto")
        || name.ends_with(".graphql")
        || name.ends_with(".gql")
        || name.ends_with(".schema.json")
        || name.starts_with("openapi")
        || name.starts_with("swagger");
    let doc = name.ends_with(".md") || name.ends_with(".markdown") || name.ends_with(".rst");
    if in_test_dir || test_name || contract || doc {
        category::TESTS_CONTRACTS
    } else {
        category::CODE
    }
}

fn scaled(value: usize, budget: usize) -> usize {
    value * budget / REFERENCE_BUDGET
}

// ---------------------------------------------------------------------------
// Candidates and fusion

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Key {
    repo_id: String,
    path: String,
    start: i64,
    end: i64,
    kind: EvidenceKind,
}

#[derive(Debug, Clone)]
struct Candidate {
    key: Key,
    /// Hash recorded at retrieval (index) time; checked against disk.
    content_hash: String,
    reasons: BTreeSet<&'static str>,
    score: f64,
}

#[derive(Default)]
struct Fusion {
    items: HashMap<Key, Candidate>,
}

impl Fusion {
    fn add(&mut self, list: &[(Key, String)], reason: &'static str) {
        for (rank, (key, hash)) in list.iter().enumerate() {
            let c = self.items.entry(key.clone()).or_insert_with(|| Candidate {
                key: key.clone(),
                content_hash: hash.clone(),
                reasons: BTreeSet::new(),
                score: 0.0,
            });
            c.score += 1.0 / (RRF_K + rank as f64 + 1.0);
            c.reasons.insert(reason);
        }
    }

    fn boost(&mut self, key: &Key, amount: f64) {
        if let Some(c) = self.items.get_mut(key) {
            c.score += amount;
        }
    }

    /// Score descending; ties by repo id, path, start line, end, kind.
    fn ranked(self) -> Vec<Candidate> {
        let mut v: Vec<Candidate> = self.items.into_values().collect();
        v.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.key.cmp(&b.key)));
        v
    }
}

fn chunk_key(c: &IndexedChunk) -> (Key, String) {
    (
        Key {
            repo_id: c.repo_id.clone(),
            path: c.relative_path.clone(),
            start: c.start_line,
            end: c.end_line,
            kind: EvidenceKind::Code,
        },
        c.content_hash.clone(),
    )
}

/// Lines `start..=end` (1-based) as the chunker joins them.
pub fn slice_lines(text: &str, start: i64, end: i64) -> Option<String> {
    if start < 1 || end < start {
        return None;
    }
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    if end as usize > lines.len() {
        return None;
    }
    Some(lines[(start - 1) as usize..end as usize].join("\n"))
}

/// The attachment/log sanitizer's detectors in their source-code form.
pub fn contains_secret(text: &str) -> bool {
    contains_likely_secret(text)
}

struct RootCtx<'a> {
    root: &'a RetrievalRoot,
    /// Index root id when the repository is enabled and has been scanned.
    index_id: Option<i64>,
}

impl RootCtx<'_> {
    /// Chunks of a file: from the index when present, else from disk
    /// (policy-checked). Bounded to `limit`.
    ///
    /// The file is read (policy-checked) first; if its content no longer
    /// matches the indexed hash, it is re-chunked from disk instead of
    /// handing out stale index ranges. Only index-only lexical hits can be
    /// dropped as stale later.
    fn file_chunks(&self, db: &ContextDb, rel: &str, limit: usize) -> Vec<(Key, String)> {
        let Ok(text) = read_text_checked(&self.root.canonical_root, rel) else {
            return Vec::new();
        };
        if let Some(id) = self.index_id {
            let fresh = db
                .file(id, rel)
                .ok()
                .flatten()
                .is_some_and(|f| f.content_hash == sha256_hex(text.as_bytes()));
            if fresh {
                if let Ok(rows) = db.chunks_for_file(id, rel, limit) {
                    if !rows.is_empty() {
                        return rows.iter().map(chunk_key).collect();
                    }
                }
            }
        }
        chunk_text(&text)
            .into_iter()
            .take(limit)
            .map(|c| {
                (
                    Key {
                        repo_id: self.root.repo_id.clone(),
                        path: rel.to_string(),
                        start: c.start_line as i64,
                        end: c.end_line as i64,
                        kind: EvidenceKind::Code,
                    },
                    sha256_hex(c.body.as_bytes()),
                )
            })
            .collect()
    }
}

/// Changed new-side line ranges of one file diff.
pub type Hunks = Vec<(i64, i64)>;
/// Per-file `git diff` sections: `path -> (section text, hunks)`.
pub type DiffSections = BTreeMap<String, (String, Hunks)>;

/// `git diff HEAD` (plus untracked files) of one repository, split per file.
pub fn diff_sections(root: &Path) -> DiffSections {
    let mut out = BTreeMap::new();
    let Ok(d) =
        crate::git::git_review_diff(root, crate::git::ReviewDiffScope::WorkingTree, &[], None)
    else {
        return out;
    };
    let mut text = d.diff;
    if text.len() > MAX_DIFF_BYTES {
        let mut end = MAX_DIFF_BYTES;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    let mut current: Option<(String, String, Hunks)> = None;
    let flush = |cur: Option<(String, String, Hunks)>, out: &mut DiffSections| {
        if let Some((path, body, hunks)) = cur {
            out.insert(path, (body, hunks));
        }
    };
    for line in text.split_inclusive('\n') {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            flush(current.take(), &mut out);
            let path = rest
                .trim_end()
                .rsplit_once(" b/")
                .map(|(_, p)| p.to_string())
                .unwrap_or_default();
            current = Some((path, String::new(), Vec::new()));
        }
        if let Some((_, body, hunks)) = current.as_mut() {
            body.push_str(line);
            if let Some(h) = line.strip_prefix("@@ ") {
                if let Some(plus) = h.split_whitespace().find(|p| p.starts_with('+')) {
                    let spec = &plus[1..];
                    let (s, n) = spec.split_once(',').unwrap_or((spec, "1"));
                    if let (Ok(s), Ok(n)) = (s.parse::<i64>(), n.parse::<i64>()) {
                        hunks.push((s.max(1), (s + n.max(1) - 1).max(1)));
                    }
                }
            } else if line.starts_with("new file (untracked)") {
                hunks.push((1, i64::MAX));
            }
        }
    }
    flush(current.take(), &mut out);
    out.retain(|p, _| !p.is_empty());
    out
}

fn diff_line_range(hunks: &[(i64, i64)]) -> (i64, i64) {
    let start = hunks.iter().map(|h| h.0).min().unwrap_or(1);
    let end = hunks
        .iter()
        .map(|h| if h.1 == i64::MAX { h.0 } else { h.1 })
        .max()
        .unwrap_or(start);
    (start, end.max(start))
}

#[derive(Default)]
struct Counts(BTreeMap<String, usize>);

impl Counts {
    fn new() -> Self {
        Self(excluded::ALL.iter().map(|k| (k.to_string(), 0)).collect())
    }
    fn bump(&mut self, key: &str) {
        *self.0.entry(key.to_string()).or_default() += 1;
    }
}

struct Guarded {
    evidence: ContextEvidence,
    rank: usize,
}

/// Runs retrieval for `req` over `roots` (resolved by the caller, in
/// request order). Errors: `Canceled`, `insufficient_budget` (as
/// `InvalidInput`), or a scope mismatch.
pub fn retrieve(
    db: &ContextDb,
    roots: &[RetrievalRoot],
    req: &ContextRequest,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Assembled, AppError> {
    retrieve_with(db, roots, req, &[], cancel, deadline)
}

/// [`retrieve`] with mandatory spec evidence (SC-09), reserved in the
/// selection order of spec-driven §9: requirements, then repository
/// instructions, then acceptance criteria, then everything retrieved. If a
/// mandatory spec item does not fit, the request fails with
/// `insufficient_budget` (nothing mandatory is truncated).
pub fn retrieve_with(
    db: &ContextDb,
    roots: &[RetrievalRoot],
    req: &ContextRequest,
    spec_items: &[ContextEvidence],
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Assembled, AppError> {
    retrieve_full(db, roots, req, spec_items, &[], cancel, deadline)
}

/// [`retrieve_with`] plus approved memory items (SC-14), placed after the
/// mandatory items within the memory allocation (1k at 12k, scaled). A
/// record that does not fit is left out (`budget` count); none is cut.
pub fn retrieve_full(
    db: &ContextDb,
    roots: &[RetrievalRoot],
    req: &ContextRequest,
    spec_items: &[ContextEvidence],
    memory_items: &[ContextEvidence],
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Assembled, AppError> {
    req.validate()?;
    for id in &req.repo_ids {
        if !roots.iter().any(|r| &r.repo_id == id) {
            return Err(AppError::InvalidInput(format!(
                "Repository {id} is outside the resolved scope"
            )));
        }
    }
    if roots.iter().any(|r| !req.repo_ids.contains(&r.repo_id)) {
        return Err(AppError::InvalidInput(
            "Resolved roots do not match the request".into(),
        ));
    }
    let params = req.strategy.params();
    let budget = req.budget();
    let check = |warnings: &mut Vec<String>, timed_out: &mut bool| -> Result<bool, AppError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(AppError::Canceled);
        }
        if !*timed_out && Instant::now() >= deadline {
            *timed_out = true;
            warnings.push(format!(
                "time_bound: retrieval stopped after {}s; results are partial",
                params.time_bound.as_secs()
            ));
        }
        Ok(!*timed_out)
    };
    let mut warnings: Vec<String> = Vec::new();
    let mut timed_out = false;
    let mut counts = Counts::new();
    let terms = extract_terms(&req.query);

    // Roots, heads, index state.
    let mut ctxs: Vec<RootCtx<'_>> = Vec::new();
    let mut heads = BTreeMap::new();
    for root in roots {
        let row = db.root(&req.workspace_id, &root.repo_id)?;
        let index_id = row.as_ref().and_then(|r| {
            let usable = r.enabled
                && matches!(
                    r.status.as_str(),
                    status::READY | status::STALE | status::INDEXING
                )
                && r.generation > 0;
            usable.then_some(r.id)
        });
        match &row {
            Some(r) if index_id.is_some() && r.status != status::READY => warnings.push(format!(
                "index_{}: repository {} index is {}; stale chunks are dropped",
                r.status, root.repo_id, r.status
            )),
            _ if index_id.is_none() && params.automatic => warnings.push(format!(
                "not_indexed: repository {} is not indexed; only instructions, explicit paths and changed files are used",
                root.repo_id
            )),
            _ => {}
        }
        heads.insert(root.repo_id.clone(), head_oid(&root.canonical_root));
        ctxs.push(RootCtx { root, index_id });
    }

    // Mandatory instructions (secret-checked whole, then capped below).
    let mut instruction_texts: Vec<(String, &str, String)> = Vec::new();
    for ctx in &ctxs {
        for name in INSTRUCTION_FILES {
            let path = ctx.root.canonical_root.join(name);
            if !path.exists() {
                continue;
            }
            match read_text_checked(&ctx.root.canonical_root, name) {
                Ok(text) => {
                    let lines = text.lines().count().max(1) as i64;
                    let body = slice_lines(&text, 1, lines).unwrap_or_default();
                    if contains_secret(&body) {
                        counts.bump(excluded::SECRETS);
                        warnings.push(format!(
                            "instruction_excluded: {} in {} looks like it contains a secret",
                            name, ctx.root.repo_id
                        ));
                        continue;
                    }
                    instruction_texts.push((ctx.root.repo_id.clone(), *name, text));
                }
                Err(SkipReason::Denied | SkipReason::Escape) => counts.bump(excluded::DENIED),
                Err(_) => counts.bump(excluded::UNREADABLE),
            }
        }
    }
    let spec_repos: BTreeSet<&str> = spec_items
        .iter()
        .map(|e| e.repo_id.as_str())
        .filter(|id| !ctxs.iter().any(|c| c.root.repo_id == *id))
        .collect();
    let header = estimate_tokens(
        RENDER_HEADER_CHARS + RENDER_REPO_LINE_CHARS * (ctxs.len() + spec_repos.len()),
    );
    let available = budget.saturating_sub(header);
    let insufficient = |what: &str| {
        AppError::InvalidInput(format!(
            "insufficient_budget: required {what} do not fit the {budget}-token budget; \
             raise the budget"
        ))
    };
    let (spec_reqs, spec_acs): (Vec<&ContextEvidence>, Vec<&ContextEvidence>) =
        spec_items.iter().partition(|e| {
            !e.reason_codes
                .iter()
                .any(|r| r == reason::REQUIRED_ACCEPTANCE)
        });
    let req_cost: usize = spec_reqs.iter().map(|e| item_cost(e)).sum();
    let ac_cost: usize = spec_acs.iter().map(|e| item_cost(e)).sum();
    if req_cost > available {
        return Err(insufficient("requirements"));
    }
    // Instructions are capped at their category share (2k at 12k, scaled):
    // a longer file contributes its first whole lines plus an explicit,
    // user-visible `instructions_truncated` warning; code is not squeezed.
    let alloc_instructions = scaled(ALLOC_INSTRUCTIONS, budget).min(available - req_cost);
    let mut instructions: Vec<ContextEvidence> = Vec::new();
    let mut mandatory = 0usize;
    for (repo_id, name, text) in &instruction_texts {
        let lines: Vec<&str> = text
            .lines()
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect();
        if lines.is_empty() {
            continue;
        }
        let full = instruction_evidence(repo_id, name, &lines, lines.len());
        if mandatory + item_cost(&full) <= alloc_instructions {
            mandatory += item_cost(&full);
            instructions.push(full);
            continue;
        }
        // Largest whole-line prefix that fits.
        let (mut lo, mut hi) = (0usize, lines.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            let e = instruction_evidence(repo_id, name, &lines, mid);
            if mandatory + item_cost(&e) <= alloc_instructions {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        if lo == 0 {
            return Err(AppError::InvalidInput(format!(
                "insufficient_budget: required instructions ({name} in {repo_id}) do not fit \
                 the {budget}-token budget even in part; raise the budget"
            )));
        }
        let part = instruction_evidence(repo_id, name, &lines, lo);
        let omitted = full.estimated_tokens.saturating_sub(part.estimated_tokens);
        warnings.push(format!(
            "instructions_truncated: {omitted} tokens omitted; open {name} \
             ({lo} of {} lines included, repository {repo_id})",
            lines.len()
        ));
        mandatory += item_cost(&part);
        instructions.push(part);
    }
    if req_cost + mandatory + ac_cost > available {
        return Err(insufficient("acceptance criteria"));
    }

    // Ranked candidate lists.
    let mut fusion = Fusion::default();
    let mut explicit_list: Vec<(Key, String)> = Vec::new();
    let mut exact_path_keys: Vec<Key> = Vec::new();
    let mut explicit: Vec<String> = Vec::new();
    for raw in &req.explicit_paths {
        match normalize_path_token(raw).or_else(|| {
            let t = raw.trim().trim_start_matches("./");
            (!t.is_empty() && !t.starts_with('/') && !t.contains("..")).then(|| t.to_string())
        }) {
            Some(p) => push_unique(&mut explicit, p),
            None => {
                counts.bump(excluded::DENIED);
                warnings.push("explicit_path_rejected: a path is not repository-relative".into());
            }
        }
    }
    let mut query_paths: Vec<String> = Vec::new();
    for p in &terms.paths {
        push_unique(&mut query_paths, p.clone());
    }
    for rel in &explicit {
        if is_denied(rel) {
            counts.bump(excluded::DENIED);
            warnings.push(format!("explicit_path_denied: {rel} is excluded by policy"));
            continue;
        }
        let mut found = false;
        for ctx in &ctxs {
            let chunks = ctx.file_chunks(db, rel, params.chunks_per_explicit_file);
            found |= !chunks.is_empty();
            explicit_list.extend(chunks);
        }
        if !found {
            warnings.push(format!(
                "explicit_path_missing: {rel} was not found or is not readable text"
            ));
        }
    }
    fusion.add(&explicit_list, reason::EXPLICIT_PATH);
    for (k, _) in &explicit_list {
        // Explicitly named evidence ranks above everything automatic.
        fusion.boost(k, 1.0);
    }

    let exact = exact_needles(&terms);
    // Automatic stages stop at the time bound; explicit paths and
    // instructions (gathered above) are always guarded and kept.
    if params.automatic && check(&mut warnings, &mut timed_out)? {
        'auto: {
            // Lexical (FTS5 bm25).
            let index_ids: Vec<i64> = ctxs.iter().filter_map(|c| c.index_id).collect();
            let lexical = if terms.words.is_empty() || index_ids.is_empty() {
                Vec::new()
            } else {
                db.search_chunks(
                    &req.workspace_id,
                    &index_ids,
                    &fts_expression(&terms.words),
                    params.lexical_limit,
                )?
            };
            let lex_list: Vec<(Key, String)> = lexical.iter().map(chunk_key).collect();
            fusion.add(&lex_list, reason::LEXICAL_MATCH);
            for (c, (k, _)) in lexical.iter().zip(&lex_list) {
                if exact.iter().any(|n| c.body.contains(n)) {
                    fusion.boost(k, 1.0 / (RRF_K + 1.0));
                }
            }
            if !check(&mut warnings, &mut timed_out)? {
                break 'auto;
            }

            // Path names: path tokens, then identifiers / words as file names.
            let mut path_list: Vec<(Key, String)> = Vec::new();
            let mut needles: Vec<(String, bool)> =
                query_paths.iter().map(|p| (p.clone(), true)).collect();
            for w in terms.identifiers.iter().chain(&terms.words) {
                if w.chars().count() >= 4 {
                    needles.push((w.to_lowercase(), false));
                }
            }
            needles.truncate(MAX_RETRIEVAL_TERMS);
            for ctx in &ctxs {
                let Some(id) = ctx.index_id else { continue };
                for (needle, is_path) in &needles {
                    for rel in db.paths_matching(id, needle, params.path_limit)? {
                        let name = rel.rsplit('/').next().unwrap_or(&rel).to_lowercase();
                        // Words must match the file name, not any directory.
                        if !is_path && !name.contains(needle.as_str()) {
                            continue;
                        }
                        let exact_hit = *is_path
                            && (rel.eq_ignore_ascii_case(needle)
                                || rel.to_lowercase().ends_with(&format!("/{needle}")));
                        for (k, h) in ctx.file_chunks(db, &rel, 1) {
                            if exact_hit {
                                exact_path_keys.push(k.clone());
                            }
                            if !path_list.iter().any(|(x, _)| x == &k) {
                                path_list.push((k, h));
                            }
                        }
                    }
                }
            }
            fusion.add(&path_list, reason::PATH_MATCH);
            for k in &exact_path_keys {
                fusion.boost(k, 1.0 / (RRF_K + 1.0));
            }
            if !check(&mut warnings, &mut timed_out)? {
                break 'auto;
            }

            // Changed files (and optionally their diff), per repository.
            let mut changed_list: Vec<(Key, String)> = Vec::new();
            let mut diff_list: Vec<(Key, String)> = Vec::new();
            let mut diff_too_large = 0usize;
            for ctx in &ctxs {
                if timed_out {
                    break;
                }
                let Ok(st) = crate::git::git_status(ctx.root.change_root()) else {
                    continue;
                };
                if !st.is_repo {
                    continue;
                }
                let mut changed: Vec<String> = st
                    .entries
                    .iter()
                    .map(|e| e.relative_path.clone())
                    .filter(|p| !p.ends_with('/'))
                    .collect();
                changed.sort();
                changed.dedup();
                let denied = changed.iter().filter(|p| is_denied(p)).count();
                for _ in 0..denied {
                    counts.bump(excluded::DENIED);
                }
                changed.retain(|p| !is_denied(p));
                changed.truncate(params.changed_files);
                let sections = if params.use_diff_hunks || req.include_diff {
                    diff_sections(ctx.root.change_root())
                } else {
                    BTreeMap::new()
                };
                for rel in &changed {
                    let chunks = ctx.file_chunks(db, rel, 64);
                    match sections.get(rel) {
                        Some((_, hunks)) if !hunks.is_empty() && params.use_diff_hunks => {
                            changed_list.extend(
                                chunks
                                    .into_iter()
                                    .filter(|(k, _)| {
                                        hunks.iter().any(|(s, e)| k.start <= *e && k.end >= *s)
                                    })
                                    .take(params.chunks_per_explicit_file),
                            );
                        }
                        _ => changed_list.extend(chunks.into_iter().take(1)),
                    }
                    if req.include_diff {
                        if let Some((body, hunks)) = sections.get(rel) {
                            if body.len() > MAX_DIFF_SECTION_BYTES {
                                diff_too_large += 1;
                                continue;
                            }
                            let (s, e) = diff_line_range(hunks);
                            diff_list.push((
                                Key {
                                    repo_id: ctx.root.repo_id.clone(),
                                    path: rel.clone(),
                                    start: s,
                                    end: e,
                                    kind: EvidenceKind::Diff,
                                },
                                sha256_hex(body.as_bytes()),
                            ));
                        }
                    }
                }
            }
            if diff_too_large > 0 {
                warnings.push(format!(
                    "diff_too_large: {diff_too_large} file diff(s) over {} KiB were left out",
                    MAX_DIFF_SECTION_BYTES / 1024
                ));
            }
            fusion.add(&changed_list, reason::CHANGED_FILE);
            fusion.add(&diff_list, reason::CHANGED_FILE);
            if !check(&mut warnings, &mut timed_out)? {
                break 'auto;
            }

            // LSP diagnostics already published for these roots.
            let mut diag_list: Vec<(Key, String)> = Vec::new();
            let mut lsp_unavailable = false;
            for ctx in &ctxs {
                let Some(diags) = &ctx.root.diagnostics else {
                    lsp_unavailable = true;
                    continue;
                };
                let mut diags: Vec<&DiagnosticHint> = diags
                    .iter()
                    .filter(|d| !is_denied(&d.relative_path))
                    .collect();
                diags.sort_by(|a, b| {
                    a.severity
                        .cmp(&b.severity)
                        .then_with(|| a.relative_path.cmp(&b.relative_path))
                        .then_with(|| a.line.cmp(&b.line))
                });
                diags.truncate(MAX_DIAGNOSTICS_PER_REPO);
                for d in diags {
                    for (k, h) in ctx.file_chunks(db, &d.relative_path, 64) {
                        if k.start <= d.line as i64
                            && k.end >= d.line as i64
                            && !diag_list.iter().any(|(x, _)| x == &k)
                        {
                            diag_list.push((k, h));
                        }
                    }
                }
            }
            if lsp_unavailable {
                warnings.push(
                    "diagnostics_unavailable: no running language server covers a repository; \
                 diagnostics were not used"
                        .into(),
                );
            }
            fusion.add(&diag_list, reason::DIAGNOSTIC);
        }
    }

    // Guard every ranked candidate: deny list, re-read and hash, secrets.
    let mut texts: HashMap<(String, String), Result<String, SkipReason>> = HashMap::new();
    let mut diffs: HashMap<String, DiffSections> = HashMap::new();
    let mut guarded: Vec<Guarded> = Vec::new();
    for (rank, cand) in fusion.ranked().into_iter().take(MAX_CANDIDATES).enumerate() {
        if !check(&mut warnings, &mut timed_out)? && !cand.reasons.contains(reason::EXPLICIT_PATH) {
            continue;
        }
        let key = &cand.key;
        if is_denied(&key.path) {
            counts.bump(excluded::DENIED);
            continue;
        }
        let Some(ctx) = ctxs.iter().find(|c| c.root.repo_id == key.repo_id) else {
            continue;
        };
        let body = if key.kind == EvidenceKind::Diff {
            let sections = diffs
                .entry(key.repo_id.clone())
                .or_insert_with(|| diff_sections(ctx.root.change_root()));
            match sections.get(&key.path) {
                Some((b, _)) => b.clone(),
                None => {
                    counts.bump(excluded::STALE);
                    continue;
                }
            }
        } else {
            let text = texts
                .entry((key.repo_id.clone(), key.path.clone()))
                .or_insert_with(|| read_text_checked(&ctx.root.canonical_root, &key.path));
            match text {
                Ok(t) => match slice_lines(t, key.start, key.end) {
                    Some(b) => b,
                    None => {
                        counts.bump(excluded::STALE);
                        continue;
                    }
                },
                Err(SkipReason::Denied | SkipReason::Escape) => {
                    counts.bump(excluded::DENIED);
                    continue;
                }
                Err(SkipReason::Missing) => {
                    counts.bump(excluded::STALE);
                    continue;
                }
                Err(_) => {
                    counts.bump(excluded::UNREADABLE);
                    continue;
                }
            }
        };
        if sha256_hex(body.as_bytes()) != cand.content_hash {
            counts.bump(excluded::STALE);
            continue;
        }
        if contains_secret(&body) {
            counts.bump(excluded::SECRETS);
            continue;
        }
        // Diffs, and chunks found only through a diagnostic, use the
        // diff/diagnostics allocation.
        let diagnostic_only = cand.reasons.contains(reason::DIAGNOSTIC) && cand.reasons.len() == 1;
        let category = if key.kind == EvidenceKind::Diff || diagnostic_only {
            category::DIFF_DIAGNOSTICS
        } else {
            category_for(&key.path)
        };
        guarded.push(Guarded {
            rank,
            evidence: ContextEvidence {
                repo_id: key.repo_id.clone(),
                relative_path: key.path.clone(),
                start_line: key.start,
                end_line: key.end,
                content_hash: cand.content_hash.clone(),
                reason_codes: cand.reasons.iter().map(|r| r.to_string()).collect(),
                estimated_tokens: body_tokens(&body),
                stale: false,
                kind: key.kind,
                category: category.into(),
            },
        });
    }
    if counts.0[excluded::STALE] > 0 {
        warnings.push(format!(
            "stale_evidence: {} candidate(s) changed on disk since indexing and were dropped; \
             refresh the index",
            counts.0[excluded::STALE]
        ));
    }

    // Budget: categories first, then redistribution under the hard cap.
    let mut alloc: BTreeMap<String, CategoryUse> = BTreeMap::new();
    for (cat, a) in [
        (category::INSTRUCTIONS, alloc_instructions),
        (category::CODE, scaled(params.code_alloc, budget)),
        (
            category::TESTS_CONTRACTS,
            scaled(params.tests_alloc, budget),
        ),
        (category::DIFF_DIAGNOSTICS, scaled(ALLOC_DIFF, budget)),
    ] {
        alloc.insert(
            cat.to_string(),
            CategoryUse {
                allocated: a,
                used: 0,
            },
        );
    }
    alloc.get_mut(category::INSTRUCTIONS).expect("set").used = mandatory;
    if !spec_items.is_empty() {
        alloc.insert(
            category::SPEC.to_string(),
            CategoryUse {
                allocated: req_cost + ac_cost,
                used: req_cost + ac_cost,
            },
        );
    }
    let mut used_total = mandatory + req_cost + ac_cost;
    let mut memory: Vec<ContextEvidence> = Vec::new();
    if !memory_items.is_empty() {
        let allocated = scaled(ALLOC_MEMORY, budget);
        let mut used = 0usize;
        for e in memory_items {
            let c = item_cost(e);
            if used + c <= allocated && used_total + c <= available {
                used += c;
                used_total += c;
                memory.push(e.clone());
            } else {
                counts.bump(excluded::BUDGET);
            }
        }
        alloc.insert(
            category::MEMORY.to_string(),
            CategoryUse { allocated, used },
        );
    }
    let mut selected: Vec<Guarded> = Vec::new();
    // Mandatory items (instructions and spec lines) are never duplicated.
    let reserved: Vec<ContextEvidence> = instructions
        .iter()
        .chain(spec_items.iter())
        .cloned()
        .collect();
    let mut seen_hashes: BTreeSet<String> =
        reserved.iter().map(|e| e.content_hash.clone()).collect();
    let overlaps = |sel: &[Guarded], ins: &[ContextEvidence], e: &ContextEvidence| {
        let hit = |o: &ContextEvidence| {
            o.repo_id == e.repo_id
                && o.relative_path == e.relative_path
                && (o.kind == e.kind
                    || o.kind == EvidenceKind::Instruction
                    || o.kind == EvidenceKind::Spec)
                && o.start_line <= e.end_line
                && o.end_line >= e.start_line
        };
        sel.iter().any(|g| hit(&g.evidence)) || ins.iter().any(hit)
    };
    let mut deferred: Vec<Guarded> = Vec::new();
    for g in guarded {
        let e = &g.evidence;
        if seen_hashes.contains(&e.content_hash) || overlaps(&selected, &reserved, e) {
            counts.bump(excluded::DUPLICATE);
            continue;
        }
        let c = item_cost(e);
        let cat = alloc.get_mut(&e.category).expect("known category");
        if cat.used + c <= cat.allocated && used_total + c <= available {
            cat.used += c;
            used_total += c;
            seen_hashes.insert(e.content_hash.clone());
            selected.push(g);
        } else {
            deferred.push(g);
        }
    }
    for g in deferred {
        let e = &g.evidence;
        if seen_hashes.contains(&e.content_hash) || overlaps(&selected, &reserved, e) {
            counts.bump(excluded::DUPLICATE);
            continue;
        }
        let c = item_cost(e);
        if used_total + c <= available {
            alloc.get_mut(&e.category).expect("known category").used += c;
            used_total += c;
            seen_hashes.insert(e.content_hash.clone());
            selected.push(g);
        } else {
            counts.bump(excluded::BUDGET);
        }
    }
    selected.sort_by_key(|g| g.rank);
    let mut evidence: Vec<ContextEvidence> = spec_reqs.into_iter().cloned().collect();
    evidence.extend(instructions);
    evidence.extend(spec_acs.into_iter().cloned());
    evidence.extend(memory);
    evidence.extend(selected.into_iter().map(|g| g.evidence));
    // Declared cross-repository edges (SC-12): mark evidence of an in-scope
    // dependency, and name the out-of-scope ones without including them.
    for root in roots {
        if !root.declared_dependents.is_empty() {
            for e in evidence.iter_mut().filter(|e| {
                e.repo_id == root.repo_id
                    && e.kind != EvidenceKind::Spec
                    && e.kind != EvidenceKind::Memory
            }) {
                if !e
                    .reason_codes
                    .iter()
                    .any(|r| r == reason::DECLARED_DEPENDENCY)
                {
                    e.reason_codes.push(reason::DECLARED_DEPENDENCY.into());
                }
            }
        }
        for dep in &root.declared_out_of_scope {
            warnings.push(format!(
                "declared_dependency_out_of_scope: {} depends on {dep}, which is outside this \
                 request's scope and was not included",
                root.repo_id
            ));
        }
    }
    if evidence.is_empty() {
        warnings.push("empty_result: no evidence matched this request".into());
    }

    let query: String = redact_secrets(&req.query)
        .chars()
        .take(MAX_STORED_QUERY_CHARS)
        .collect();
    Ok(Assembled {
        workspace_id: req.workspace_id.clone(),
        repo_ids: req.repo_ids.clone(),
        task_id: req.task_id.clone(),
        purpose: req.purpose,
        strategy: req.strategy,
        query,
        explicit_paths: explicit,
        include_diff: req.include_diff,
        evidence,
        // Evidence bodies, per-item render overhead and the header.
        estimated_tokens: used_total + header,
        budget,
        tokenizer_id: TOKENIZER_ID.into(),
        warnings,
        excluded_counts: counts.0,
        allocation: alloc,
        heads,
        task_context: None,
        diff_roots: roots
            .iter()
            .filter_map(|r| {
                r.diff_root
                    .as_ref()
                    .map(|d| (r.repo_id.clone(), d.to_string_lossy().into_owned()))
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_identifiers_paths_quotes_and_errors() {
        let t = extract_terms(
            "Fix parse_config in src/config.rs:42 — \"invalid port\" error: expected u16 \
             (E0308) and fetchWithRetry, see Foo::bar. Version 1.5 isn't a path.",
        );
        assert!(t.identifiers.contains(&"parse_config".to_string()));
        assert!(t.identifiers.contains(&"fetchWithRetry".to_string()));
        assert!(t.identifiers.contains(&"Foo::bar".to_string()));
        assert_eq!(t.paths, vec!["src/config.rs".to_string()]);
        assert!(t.quoted.contains(&"invalid port".to_string()));
        assert!(t.errors.contains(&"E0308".to_string()));
        assert!(t.errors.iter().any(|e| e.starts_with("expected u16")));
        // Exact references lead the FTS terms; stopwords are dropped.
        assert_eq!(t.words[0], "parse");
        assert!(!t.words.contains(&"the".to_string()));
        assert!(t.words.len() <= MAX_RETRIEVAL_TERMS);
    }

    #[test]
    fn path_tokens_reject_escapes_and_versions() {
        assert_eq!(
            normalize_path_token("./src/a.ts:3:1").as_deref(),
            Some("src/a.ts")
        );
        assert_eq!(
            normalize_path_token("README.md").as_deref(),
            Some("README.md")
        );
        for bad in [
            "../x.rs",
            "/etc/passwd",
            "https://a.b/c",
            "1.5",
            "a\\b.rs",
            "word",
        ] {
            assert!(normalize_path_token(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn categories_and_strategy_defaults() {
        assert_eq!(category_for("src/auth/session.ts"), category::CODE);
        assert_eq!(
            category_for("src/auth/session.spec.ts"),
            category::TESTS_CONTRACTS
        );
        assert_eq!(category_for("tests/e2e/a.ts"), category::TESTS_CONTRACTS);
        assert_eq!(
            category_for("docs/deployment.md"),
            category::TESTS_CONTRACTS
        );
        assert_eq!(category_for("api/openapi.yaml"), category::TESTS_CONTRACTS);
        assert_eq!(ContextStrategy::Economy.params().default_budget, 6_000);
        assert_eq!(ContextStrategy::Balanced.params().default_budget, 12_000);
        assert_eq!(ContextStrategy::Performance.params().default_budget, 12_000);
        assert_eq!(ContextStrategy::Precision.params().default_budget, 24_000);
        assert!(!ContextStrategy::Manual.params().automatic);
    }

    #[test]
    fn fusion_is_rrf_with_stable_tie_break() {
        let k = |p: &str| Key {
            repo_id: "r".into(),
            path: p.into(),
            start: 1,
            end: 2,
            kind: EvidenceKind::Code,
        };
        let mut f = Fusion::default();
        f.add(
            &[(k("b.rs"), "h".into()), (k("a.rs"), "h".into())],
            reason::LEXICAL_MATCH,
        );
        f.add(&[(k("a.rs"), "h".into())], reason::PATH_MATCH);
        f.add(
            &[(k("d.rs"), "h".into()), (k("c.rs"), "h".into())],
            reason::CHANGED_FILE,
        );
        let ranked = f.ranked();
        let order: Vec<&str> = ranked.iter().map(|c| c.key.path.as_str()).collect();
        // a: 1/62 + 1/61 beats b: 1/61; b and d tie at 1/61 -> path order.
        assert_eq!(order, vec!["a.rs", "b.rs", "d.rs", "c.rs"]);
        assert_eq!(
            ranked[0].reasons.iter().copied().collect::<Vec<_>>(),
            vec![reason::LEXICAL_MATCH, reason::PATH_MATCH]
        );
    }

    #[test]
    fn diff_sections_parse_hunks() {
        // Exercised end to end in context::tests; here only the slicing.
        assert_eq!(slice_lines("a\r\nb\nc", 2, 3).as_deref(), Some("b\nc"));
        assert!(slice_lines("a", 1, 2).is_none());
        assert_eq!(diff_line_range(&[(5, 9), (20, 22)]), (5, 22));
        assert_eq!(diff_line_range(&[(1, i64::MAX)]), (1, 1));
        assert!(contains_secret(&format!(
            "token = {}",
            ["gh", "p_", "abcdefghijklmnop", "qrstuvwxyz0123456789"].concat()
        )));
        assert!(!contains_secret("fn main() {}"));
    }
}
