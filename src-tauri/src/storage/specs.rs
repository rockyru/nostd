//! Derived SQLite index of native specifications (SC-04, ADR 0003
//! decision 4).
//!
//! The Markdown files in `<repo>/.nostd/specs/SPEC-NNN-slug/` are the source
//! of truth for content; these tables hold what nostd derives from them:
//! one `specifications` row per spec folder and workspace, content hashes per
//! revision (never bodies), the requirements / acceptance criteria parsed
//! from the current `spec.md` revision, clarification records and the
//! artifact bindings (relative path, hash, parser version) used to detect
//! changes on disk. The lifecycle state is local and enforced here: a state
//! written into a manifest by hand never grants more than `awaiting_approval`.

use std::collections::{HashMap, HashSet};

use rusqlite::{params, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{map_sqlite_err, now_ms, StorageService, TaskDetail};
use crate::agents::redaction::redact_secrets;
use crate::error::AppError;
use crate::specs::files::SpecFileKind;
use crate::specs::parser::{AcceptanceCriterion, ParsedSpec, Requirement, PARSER_VERSION};

pub const DEFAULT_SPEC_PAGE: u32 = 100;
/// Most specs returned by one list call (the list is paginated).
pub const MAX_SPEC_PAGE: u32 = 500;
/// Revision rows kept per spec (hashes only); older ones are pruned.
const MAX_REVISIONS_PER_SPEC: i64 = 500;
const MAX_REVISIONS_RETURNED: i64 = 200;
const MAX_ANSWER_CHARS: usize = 2_000;
const MAX_QUERY_CHARS: usize = 200;
const MAX_ID_LEN: usize = 200;
pub const MAX_SPEC_TITLE_CHARS: usize = 200;

/// Specification lifecycle (`docs/spec-driven.md` §5).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SpecState {
    Draft,
    Clarifying,
    AwaitingApproval,
    Approved,
    Superseded,
    Archived,
}

impl SpecState {
    pub const ALL: [SpecState; 6] = [
        Self::Draft,
        Self::Clarifying,
        Self::AwaitingApproval,
        Self::Approved,
        Self::Superseded,
        Self::Archived,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Clarifying => "clarifying",
            Self::AwaitingApproval => "awaiting_approval",
            Self::Approved => "approved",
            Self::Superseded => "superseded",
            Self::Archived => "archived",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.as_str() == s)
    }

    /// The full transition table. `archived` is restorable to `draft`.
    pub fn allowed_next(self) -> &'static [SpecState] {
        use SpecState::*;
        match self {
            Draft => &[Clarifying, AwaitingApproval, Archived],
            Clarifying => &[Draft, AwaitingApproval, Archived],
            AwaitingApproval => &[Draft, Clarifying, Approved, Archived],
            Approved => &[Superseded, Archived],
            Superseded => &[Archived],
            Archived => &[Draft],
        }
    }

    /// States a spec found on disk may start in. Approval is local and bound
    /// to a revision (SC-06), so a manifest claiming `approved` or
    /// `superseded` is not trusted.
    pub fn trusted_from_manifest(s: &str) -> Option<Self> {
        match Self::parse(s)? {
            st @ (Self::Draft | Self::Clarifying | Self::AwaitingApproval | Self::Archived) => {
                Some(st)
            }
            _ => None,
        }
    }
}

/// Targets offered to the user (approval is not available in SC-04).
pub fn spec_manual_targets(from: SpecState) -> Vec<SpecState> {
    from.allowed_next()
        .iter()
        .copied()
        .filter(|t| *t != SpecState::Approved)
        .collect()
}

pub fn check_spec_transition(from: SpecState, to: SpecState) -> Result<(), AppError> {
    if to == SpecState::Approved {
        return Err(AppError::InvalidInput(
            "Approve a specification with Approve spec (bound to the spec.md hash), not a state change"
                .into(),
        ));
    }
    if !from.allowed_next().contains(&to) {
        return Err(AppError::InvalidInput(format!(
            "A specification cannot move from {} to {}",
            from.as_str(),
            to.as_str()
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClarificationStatus {
    Open,
    Answered,
    Assumed,
    Blocking,
}

impl ClarificationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Answered => "answered",
            Self::Assumed => "assumed",
            Self::Blocking => "blocking",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [Self::Open, Self::Answered, Self::Assumed, Self::Blocking]
            .into_iter()
            .find(|t| t.as_str() == s)
    }
}

/// Where a specification's files come from.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum SpecSourceKind {
    /// `.nostd/specs/SPEC-NNN-slug/`, editable in nostd.
    Native,
    /// A Spec Kit feature folder indexed in place (SC-05), read-only.
    Speckit,
}

impl SpecSourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Speckit => "speckit",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecSummary {
    pub id: String,
    pub workspace_id: String,
    pub home_repo_id: String,
    pub spec_key: String,
    pub title: String,
    pub state: SpecState,
    pub current_revision: i64,
    /// Relative to the repository root (`.nostd/specs/SPEC-NNN-slug`).
    pub rel_dir: String,
    pub archived: bool,
    /// The folder was not found the last time the repository was scanned.
    pub missing: bool,
    pub requirement_count: i64,
    /// Clarifications that are `open` or `blocking`.
    pub open_question_count: i64,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub source_kind: SpecSourceKind,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecPage {
    pub specs: Vec<SpecSummary>,
    pub total: u64,
    pub next_offset: Option<u32>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpecListFilter {
    /// Matches key or title (case-insensitive substring).
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub state: Option<SpecState>,
    #[serde(default)]
    pub include_archived: bool,
    #[serde(default)]
    pub home_repo_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecRevision {
    pub revision: i64,
    pub file: SpecFileKind,
    pub sha256: String,
    pub parent_revision: Option<i64>,
    pub created_ms: u64,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecClarificationRecord {
    pub key: String,
    pub question: String,
    pub options: Vec<String>,
    pub answer: Option<String>,
    pub status: ClarificationStatus,
    /// `file` when the answer is the `- Answer:` line in spec.md (edit the
    /// file to change it), `local` when it was recorded in nostd only.
    pub answer_source: Option<String>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecTaskRef {
    pub id: String,
    pub stable_key: String,
    pub title: String,
}

/// Hash and stat of an artifact as last indexed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingStat {
    pub hash: String,
    pub size: u64,
    pub modified_ms: i64,
    /// Indexed by the current [`PARSER_VERSION`].
    pub current_parser: bool,
}

/// A file present in the spec folder, as just read or stat'ed.
#[derive(Debug, Clone)]
pub struct IndexedFile {
    pub kind: SpecFileKind,
    pub hash: String,
    pub size: u64,
    pub modified_ms: i64,
}

/// What the service read from one spec folder.
pub struct SpecIndexInput<'a> {
    pub workspace_id: &'a str,
    pub home_repo_id: &'a str,
    pub rel_dir: &'a str,
    pub seq: u32,
    pub spec_key: &'a str,
    pub title: &'a str,
    /// Used only when the row is created.
    pub initial_state: SpecState,
    pub created_ms: i64,
    pub files: &'a [IndexedFile],
    /// Parse of the current `spec.md`, when it is present.
    pub parsed: Option<&'a ParsedSpec>,
    /// Revision note for changed files.
    pub note: &'a str,
}

const SUMMARY_COLUMNS: &str = "s.id, s.workspace_id, s.home_repo_id, s.spec_key, s.title, s.state,
    s.current_revision, s.rel_dir, s.archived, s.missing, s.requirement_count,
    (SELECT COUNT(*) FROM spec_clarifications c WHERE c.spec_id = s.id
        AND c.status IN ('open', 'blocking')),
    s.created_ms, s.updated_ms, s.source_kind";

fn row_to_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<SpecSummary> {
    let state: String = row.get(5)?;
    Ok(SpecSummary {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        home_repo_id: row.get(2)?,
        spec_key: row.get(3)?,
        title: row.get(4)?,
        state: SpecState::parse(&state).unwrap_or(SpecState::Draft),
        current_revision: row.get(6)?,
        rel_dir: row.get(7)?,
        archived: row.get::<_, i64>(8)? != 0,
        missing: row.get::<_, i64>(9)? != 0,
        requirement_count: row.get(10)?,
        open_question_count: row.get(11)?,
        created_ms: row.get::<_, i64>(12)?.max(0) as u64,
        updated_ms: row.get::<_, i64>(13)?.max(0) as u64,
        source_kind: if row.get::<_, String>(14)? == "speckit" {
            SpecSourceKind::Speckit
        } else {
            SpecSourceKind::Native
        },
    })
}

fn validate_id(kind: &str, id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > MAX_ID_LEN
        || id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput(format!("Invalid {kind} id")));
    }
    Ok(())
}

/// One-line, bounded, printable title without secret-looking content.
pub fn validate_spec_title(title: &str) -> Result<String, AppError> {
    let t = title.trim();
    if t.is_empty() || t.chars().count() > MAX_SPEC_TITLE_CHARS || t.chars().any(char::is_control) {
        return Err(AppError::InvalidInput(format!(
            "Title must be 1-{MAX_SPEC_TITLE_CHARS} printable characters on one line"
        )));
    }
    if redact_secrets(t) != t {
        return Err(AppError::InvalidInput(
            "Title looks like it contains a secret".into(),
        ));
    }
    Ok(t.to_string())
}

/// Title for the index from untrusted file text: first line, bounded,
/// control characters dropped.
pub fn index_title(raw: &str) -> String {
    let t: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_SPEC_TITLE_CHARS)
        .collect();
    let t = t.trim();
    if t.is_empty() {
        "Untitled".into()
    } else {
        t.to_string()
    }
}

fn escape_like(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn spec_file_rel(rel_dir: &str, kind: SpecFileKind) -> String {
    format!("{rel_dir}/{}", kind.as_str())
}

/// Replaces requirements / criteria with those of `revision_id` and merges
/// clarifications (file answers win; local answers survive edits that do
/// not touch the question).
fn apply_parsed(
    tx: &Transaction<'_>,
    spec_id: &str,
    revision_id: &str,
    parsed: &ParsedSpec,
) -> Result<(), AppError> {
    let now = now_ms() as i64;
    tx.execute(
        "DELETE FROM requirements WHERE revision_id IN
            (SELECT id FROM spec_revisions WHERE spec_id = ?1)",
        params![spec_id],
    )
    .map_err(map_sqlite_err)?;
    tx.execute(
        "DELETE FROM acceptance_criteria WHERE revision_id IN
            (SELECT id FROM spec_revisions WHERE spec_id = ?1)",
        params![spec_id],
    )
    .map_err(map_sqlite_err)?;
    for (i, r) in parsed.requirements.iter().enumerate() {
        tx.execute(
            "INSERT INTO requirements (revision_id, stable_key, text, priority, applicable, position)
             VALUES (?1, ?2, ?3, NULL, 1, ?4)",
            params![revision_id, r.key, r.text, i as i64],
        )
        .map_err(map_sqlite_err)?;
    }
    for (i, a) in parsed.acceptance.iter().enumerate() {
        tx.execute(
            "INSERT INTO acceptance_criteria
                (revision_id, stable_key, requirement_key, text, mandatory, position)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                revision_id,
                a.key,
                a.requirement_key,
                a.text,
                a.mandatory as i64,
                i as i64
            ],
        )
        .map_err(map_sqlite_err)?;
    }

    let mut existing: HashMap<String, (Option<String>, String, Option<String>)> = HashMap::new();
    {
        let mut stmt = tx
            .prepare(
                "SELECT key, answer, status, answer_source FROM spec_clarifications
                 WHERE spec_id = ?1",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            })
            .map_err(map_sqlite_err)?;
        for row in rows {
            let (k, a, s, src) = row.map_err(map_sqlite_err)?;
            existing.insert(k, (a, s, src));
        }
    }
    let keep: HashSet<&str> = parsed
        .clarifications
        .iter()
        .map(|q| q.key.as_str())
        .collect();
    for key in existing.keys() {
        if !keep.contains(key.as_str()) {
            tx.execute(
                "DELETE FROM spec_clarifications WHERE spec_id = ?1 AND key = ?2",
                params![spec_id, key],
            )
            .map_err(map_sqlite_err)?;
        }
    }
    for q in &parsed.clarifications {
        let options = serde_json::to_string(&q.options).unwrap_or_else(|_| "[]".into());
        let (answer, status, source) = match (&q.answer, existing.get(&q.key)) {
            (Some(a), prev) => {
                let st = match prev.map(|p| p.1.as_str()) {
                    Some("assumed") => "assumed",
                    _ => "answered",
                };
                (Some(a.clone()), st.to_string(), Some("file".to_string()))
            }
            // The file answer was removed: back to open.
            (None, Some((_, _, Some(src)))) if src == "file" => (None, "open".into(), None),
            (None, Some((a, s, src))) => (a.clone(), s.clone(), src.clone()),
            (None, None) => (None, "open".into(), None),
        };
        tx.execute(
            "INSERT INTO spec_clarifications
                (spec_id, key, question, options, answer, status, answer_source, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(spec_id, key) DO UPDATE SET question = excluded.question,
                options = excluded.options, answer = excluded.answer,
                status = excluded.status, answer_source = excluded.answer_source,
                updated_ms = CASE WHEN spec_clarifications.answer IS excluded.answer
                    AND spec_clarifications.status = excluded.status
                    AND spec_clarifications.question = excluded.question
                    THEN spec_clarifications.updated_ms ELSE excluded.updated_ms END",
            params![spec_id, q.key, q.question, options, answer, status, source, now],
        )
        .map_err(map_sqlite_err)?;
    }
    tx.execute(
        "UPDATE specifications SET requirement_count = ?2 WHERE id = ?1",
        params![spec_id, parsed.requirements.len() as i64],
    )
    .map_err(map_sqlite_err)?;
    Ok(())
}

struct SpecHead {
    state: SpecState,
    revision: i64,
}

fn spec_head(
    tx: &Transaction<'_>,
    workspace_id: &str,
    spec_id: &str,
) -> Result<SpecHead, AppError> {
    tx.query_row(
        "SELECT state, current_revision FROM specifications WHERE id = ?1 AND workspace_id = ?2",
        params![spec_id, workspace_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
    )
    .optional()
    .map_err(map_sqlite_err)?
    .map(|(s, revision)| SpecHead {
        state: SpecState::parse(&s).unwrap_or(SpecState::Draft),
        revision,
    })
    .ok_or_else(|| AppError::NotFound(format!("Specification {spec_id}")))
}

impl StorageService {
    /// Repository ids of a workspace, in workspace order.
    pub fn workspace_repo_ids(&self, workspace_id: &str) -> Result<Vec<String>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT workspace_id FROM workspace_group_repos WHERE group_id = ?1
                 ORDER BY position",
            )
            .map_err(map_sqlite_err)?;
        let ids = stmt
            .query_map(params![workspace_id], |r| r.get::<_, String>(0))
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(ids)
    }

    /// Role of a repository in a workspace (for the portable manifest).
    pub fn workspace_repo_role(
        &self,
        workspace_id: &str,
        repo_id: &str,
    ) -> Result<Option<String>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT role FROM workspace_group_repos WHERE group_id = ?1 AND workspace_id = ?2",
            params![workspace_id, repo_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()
        .map(Option::flatten)
        .map_err(map_sqlite_err)
    }

    /// Indexed hashes/stats of a spec folder's artifacts, keyed by file.
    pub fn spec_binding_stats(
        &self,
        workspace_id: &str,
        repo_id: &str,
        rel_dir: &str,
    ) -> Result<(Option<String>, HashMap<SpecFileKind, BindingStat>), AppError> {
        let conn = self.lock_conn()?;
        let spec: Option<(String, i64)> = conn
            .query_row(
                "SELECT id, missing FROM specifications
                 WHERE workspace_id = ?1 AND home_repo_id = ?2 AND rel_dir = ?3",
                params![workspace_id, repo_id, rel_dir],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let mut out = HashMap::new();
        let Some((id, missing)) = spec else {
            return Ok((None, out));
        };
        let mut stmt = conn
            .prepare(
                "SELECT rel_path, content_hash, size_bytes, modified_ms, parser_version
                 FROM artifact_bindings WHERE spec_id = ?1",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                ))
            })
            .map_err(map_sqlite_err)?;
        for row in rows {
            let (path, hash, size, mtime, parser) = row.map_err(map_sqlite_err)?;
            let Some(kind) = path.rsplit('/').next().and_then(SpecFileKind::parse) else {
                continue;
            };
            out.insert(
                kind,
                BindingStat {
                    hash,
                    size: size.max(0) as u64,
                    modified_ms: mtime,
                    current_parser: parser == PARSER_VERSION,
                },
            );
        }
        // A spec flagged missing must be re-indexed when it reappears.
        Ok((if missing != 0 { None } else { Some(id) }, out))
    }

    /// Creates or refreshes the index of one spec folder. A file whose hash
    /// differs from its binding gets a new revision (hash only); a changed
    /// `spec.md` replaces the extracted requirements and merges
    /// clarifications. Returns the spec id.
    pub fn index_spec(&self, input: &SpecIndexInput<'_>) -> Result<String, AppError> {
        validate_id("workspace", input.workspace_id)?;
        validate_id("repository", input.home_repo_id)?;
        let now = now_ms() as i64;
        let title = index_title(input.title);
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let existing: Option<(String, i64)> = tx
            .query_row(
                "SELECT id, current_revision FROM specifications
                 WHERE workspace_id = ?1 AND home_repo_id = ?2 AND rel_dir = ?3",
                params![input.workspace_id, input.home_repo_id, input.rel_dir],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let (spec_id, mut revision) = match existing {
            Some(e) => e,
            None => {
                let id = Uuid::new_v4().to_string();
                let state = input.initial_state;
                tx.execute(
                    "INSERT INTO specifications (id, workspace_id, home_repo_id, spec_key, seq,
                        title, state, current_revision, rel_dir, archived, missing,
                        requirement_count, created_ms, updated_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, ?9, 0, 0, ?10, ?11)",
                    params![
                        id,
                        input.workspace_id,
                        input.home_repo_id,
                        input.spec_key,
                        input.seq as i64,
                        title,
                        state.as_str(),
                        input.rel_dir,
                        (state == SpecState::Archived) as i64,
                        input.created_ms,
                        now
                    ],
                )
                .map_err(map_sqlite_err)?;
                (id, 0)
            }
        };

        let mut bindings: HashMap<String, (String, i64)> = HashMap::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT rel_path, content_hash, parser_version FROM artifact_bindings
                     WHERE spec_id = ?1",
                )
                .map_err(map_sqlite_err)?;
            let rows = stmt
                .query_map(params![spec_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(map_sqlite_err)?;
            for row in rows {
                let (p, h, v) = row.map_err(map_sqlite_err)?;
                bindings.insert(p, (h, v));
            }
        }

        let mut changed = false;
        let mut present = HashSet::new();
        for f in input.files {
            let rel = spec_file_rel(input.rel_dir, f.kind);
            present.insert(rel.clone());
            let prev = bindings.get(&rel);
            let content_changed = prev.map(|(h, _)| h != &f.hash).unwrap_or(true);
            let reparse = f.kind == SpecFileKind::Spec
                && (content_changed || prev.is_some_and(|(_, v)| *v != PARSER_VERSION));
            let mut revision_id: Option<String> = None;
            if content_changed {
                let parent = (revision > 0).then_some(revision);
                revision += 1;
                let rid = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO spec_revisions (id, spec_id, revision, file, sha256,
                        parent_revision, created_ms, note)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        rid,
                        spec_id,
                        revision,
                        f.kind.as_str(),
                        f.hash,
                        parent,
                        now,
                        input.note
                    ],
                )
                .map_err(map_sqlite_err)?;
                revision_id = Some(rid);
                changed = true;
            }
            tx.execute(
                "INSERT INTO artifact_bindings (id, workspace_id, repo_id, source_kind, rel_path,
                    content_hash, size_bytes, modified_ms, parser_version, spec_id, updated_ms)
                 VALUES (?1, ?2, ?3, 'native', ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                 ON CONFLICT(workspace_id, repo_id, rel_path) DO UPDATE SET
                    content_hash = excluded.content_hash, size_bytes = excluded.size_bytes,
                    modified_ms = excluded.modified_ms, parser_version = excluded.parser_version,
                    spec_id = excluded.spec_id, updated_ms = excluded.updated_ms",
                params![
                    Uuid::new_v4().to_string(),
                    input.workspace_id,
                    input.home_repo_id,
                    rel,
                    f.hash,
                    f.size as i64,
                    f.modified_ms,
                    PARSER_VERSION,
                    spec_id,
                    now
                ],
            )
            .map_err(map_sqlite_err)?;
            if reparse {
                if let Some(parsed) = input.parsed {
                    let rid = match revision_id {
                        Some(r) => r,
                        None => tx
                            .query_row(
                                "SELECT id FROM spec_revisions WHERE spec_id = ?1
                                 AND file = 'spec.md' ORDER BY revision DESC LIMIT 1",
                                params![spec_id],
                                |r| r.get::<_, String>(0),
                            )
                            .map_err(map_sqlite_err)?,
                    };
                    apply_parsed(&tx, &spec_id, &rid, parsed)?;
                }
            }
        }
        for rel in bindings.keys() {
            if !present.contains(rel) {
                tx.execute(
                    "DELETE FROM artifact_bindings WHERE spec_id = ?1 AND rel_path = ?2",
                    params![spec_id, rel],
                )
                .map_err(map_sqlite_err)?;
                if rel.ends_with("/spec.md") {
                    apply_parsed(&tx, &spec_id, "-", &ParsedSpec::default())?;
                }
                changed = true;
            }
        }
        tx.execute(
            "UPDATE specifications SET title = ?2, current_revision = ?3, missing = 0,
                updated_ms = CASE WHEN ?4 THEN ?5 ELSE updated_ms END
             WHERE id = ?1",
            params![spec_id, title, revision, changed, now],
        )
        .map_err(map_sqlite_err)?;
        // Approvals and plans follow the hashes just read (SC-06).
        let hash_of = |k: SpecFileKind| {
            input
                .files
                .iter()
                .find(|f| f.kind == k)
                .map(|f| f.hash.as_str())
        };
        super::plans::reconcile_artifacts(
            &tx,
            &spec_id,
            hash_of(SpecFileKind::Spec),
            hash_of(SpecFileKind::Plan),
        )?;
        if changed {
            tx.execute(
                "DELETE FROM spec_revisions WHERE spec_id = ?1 AND revision <= ?2
                    AND NOT EXISTS (SELECT 1 FROM requirements r WHERE r.revision_id = spec_revisions.id)
                    AND NOT EXISTS (SELECT 1 FROM acceptance_criteria a
                        WHERE a.revision_id = spec_revisions.id)",
                params![spec_id, revision - MAX_REVISIONS_PER_SPEC],
            )
            .map_err(map_sqlite_err)?;
        }
        tx.commit().map_err(map_sqlite_err)?;
        Ok(spec_id)
    }

    /// Flags specs of a repository whose folders were not found on disk.
    pub fn mark_missing_specs(
        &self,
        workspace_id: &str,
        repo_id: &str,
        present_rel_dirs: &[String],
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, rel_dir FROM specifications
                 WHERE workspace_id = ?1 AND home_repo_id = ?2 AND missing = 0
                    AND source_kind = 'native'",
            )
            .map_err(map_sqlite_err)?;
        let rows: Vec<(String, String)> = stmt
            .query_map(params![workspace_id, repo_id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<_, _>>()
            .map_err(map_sqlite_err)?;
        drop(stmt);
        let present: HashSet<&str> = present_rel_dirs.iter().map(String::as_str).collect();
        for (id, rel) in rows {
            if !present.contains(rel.as_str()) {
                conn.execute(
                    "UPDATE specifications SET missing = 1 WHERE id = ?1",
                    params![id],
                )
                .map_err(map_sqlite_err)?;
            }
        }
        Ok(())
    }

    /// Flags one spec as missing on disk (its folder was not found).
    pub fn mark_spec_missing(&self, workspace_id: &str, spec_id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE specifications SET missing = 1 WHERE id = ?1 AND workspace_id = ?2",
            params![spec_id, workspace_id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    /// Other present folders of the same repository using this spec's key.
    pub fn duplicate_spec_dirs(
        &self,
        workspace_id: &str,
        spec: &SpecSummary,
    ) -> Result<Vec<String>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT rel_dir FROM specifications WHERE workspace_id = ?1
                 AND home_repo_id = ?2 AND spec_key = ?3 AND id <> ?4 AND missing = 0
                    AND source_kind = 'native'
                 ORDER BY rel_dir LIMIT 20",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(
                params![workspace_id, spec.home_repo_id, spec.spec_key, spec.id],
                |r| r.get::<_, String>(0),
            )
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    /// Highest spec number known for a repository of a workspace.
    pub fn max_spec_seq(&self, workspace_id: &str, repo_id: &str) -> Result<u32, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM specifications
             WHERE workspace_id = ?1 AND home_repo_id = ?2 AND source_kind = 'native'",
            params![workspace_id, repo_id],
            |r| r.get::<_, i64>(0),
        )
        .map(|v| v.clamp(0, u32::MAX as i64) as u32)
        .map_err(map_sqlite_err)
    }

    /// One page of a workspace's specs (summaries only). Specs whose home
    /// repository left the workspace are not listed.
    pub fn list_specs(
        &self,
        workspace_id: &str,
        filter: &SpecListFilter,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> Result<SpecPage, AppError> {
        validate_id("workspace", workspace_id)?;
        let limit = limit.unwrap_or(DEFAULT_SPEC_PAGE).clamp(1, MAX_SPEC_PAGE);
        let offset = offset.unwrap_or(0);
        let query = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .map(|q| {
                if q.chars().count() > MAX_QUERY_CHARS {
                    Err(AppError::InvalidInput("Search text is too long".into()))
                } else {
                    Ok(format!("%{}%", escape_like(&q.to_lowercase())))
                }
            })
            .transpose()?;
        if let Some(r) = &filter.home_repo_id {
            validate_id("repository", r)?;
        }
        let include_archived = filter.include_archived || filter.state == Some(SpecState::Archived);
        let where_sql = "s.workspace_id = ?1
            AND EXISTS (SELECT 1 FROM workspace_group_repos g
                WHERE g.group_id = s.workspace_id AND g.workspace_id = s.home_repo_id)
            AND (?2 IS NULL OR s.state = ?2)
            AND (?3 OR s.archived = 0)
            AND (?4 IS NULL OR s.home_repo_id = ?4)
            AND (?5 IS NULL OR lower(s.spec_key) LIKE ?5 ESCAPE '\\'
                OR lower(s.title) LIKE ?5 ESCAPE '\\')";
        let state = filter.state.map(SpecState::as_str);
        let conn = self.lock_conn()?;
        let total: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM specifications s WHERE {where_sql}"),
                params![
                    workspace_id,
                    state,
                    include_archived,
                    filter.home_repo_id,
                    query
                ],
                |r| r.get(0),
            )
            .map_err(map_sqlite_err)?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {SUMMARY_COLUMNS} FROM specifications s WHERE {where_sql}
                 ORDER BY s.archived, s.updated_ms DESC, s.spec_key, s.id
                 LIMIT ?6 OFFSET ?7"
            ))
            .map_err(map_sqlite_err)?;
        let specs = stmt
            .query_map(
                params![
                    workspace_id,
                    state,
                    include_archived,
                    filter.home_repo_id,
                    query,
                    limit as i64,
                    offset as i64
                ],
                row_to_summary,
            )
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        let next = offset as u64 + specs.len() as u64;
        Ok(SpecPage {
            next_offset: (next < total as u64).then_some(next as u32),
            total: total.max(0) as u64,
            specs,
        })
    }

    /// Summary of one spec of a workspace (others are not found).
    pub fn spec_summary(&self, workspace_id: &str, spec_id: &str) -> Result<SpecSummary, AppError> {
        validate_id("workspace", workspace_id)?;
        validate_id("specification", spec_id)?;
        let conn = self.lock_conn()?;
        conn.query_row(
            &format!(
                "SELECT {SUMMARY_COLUMNS} FROM specifications s
                 WHERE s.id = ?1 AND s.workspace_id = ?2"
            ),
            params![spec_id, workspace_id],
            row_to_summary,
        )
        .optional()
        .map_err(map_sqlite_err)?
        .ok_or_else(|| AppError::NotFound(format!("Specification {spec_id}")))
    }

    pub fn spec_revisions(&self, spec_id: &str) -> Result<Vec<SpecRevision>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT revision, file, sha256, parent_revision, created_ms, note
                 FROM spec_revisions WHERE spec_id = ?1 ORDER BY revision DESC LIMIT ?2",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id, MAX_REVISIONS_RETURNED], |r| {
                let file: String = r.get(1)?;
                Ok(SpecRevision {
                    revision: r.get(0)?,
                    file: SpecFileKind::parse(&file).unwrap_or(SpecFileKind::Spec),
                    sha256: r.get(2)?,
                    parent_revision: r.get(3)?,
                    created_ms: r.get::<_, i64>(4)?.max(0) as u64,
                    note: r.get(5)?,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    pub fn spec_clarifications(
        &self,
        spec_id: &str,
    ) -> Result<Vec<SpecClarificationRecord>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT key, question, options, answer, status, answer_source, updated_ms
                 FROM spec_clarifications WHERE spec_id = ?1 ORDER BY key",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id], |r| {
                let options: String = r.get(2)?;
                let status: String = r.get(4)?;
                Ok(SpecClarificationRecord {
                    key: r.get(0)?,
                    question: r.get(1)?,
                    options: serde_json::from_str(&options).unwrap_or_default(),
                    answer: r.get(3)?,
                    status: ClarificationStatus::parse(&status)
                        .unwrap_or(ClarificationStatus::Open),
                    answer_source: r.get(5)?,
                    updated_ms: r.get::<_, i64>(6)?.max(0) as u64,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    pub fn spec_linked_tasks(&self, spec_id: &str) -> Result<Vec<SpecTaskRef>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT t.id, t.stable_key, t.title FROM tasks t
                 JOIN specifications s ON s.id = t.spec_id AND s.workspace_id = t.workspace_id
                 WHERE t.spec_id = ?1 ORDER BY t.seq LIMIT 200",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id], |r| {
                Ok(SpecTaskRef {
                    id: r.get(0)?,
                    stable_key: r.get(1)?,
                    title: r.get(2)?,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows)
    }

    /// Moves a spec along the transition table. `expected_revision` is the
    /// content revision the caller saw. `awaiting_approval` requires no
    /// blocking clarification.
    pub fn transition_spec(
        &self,
        workspace_id: &str,
        spec_id: &str,
        expected_revision: i64,
        to: SpecState,
    ) -> Result<SpecSummary, AppError> {
        validate_id("workspace", workspace_id)?;
        validate_id("specification", spec_id)?;
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = spec_head(&tx, workspace_id, spec_id)?;
            if head.revision != expected_revision {
                return Err(AppError::Conflict(format!(
                    "The specification changed (revision {}, expected {expected_revision}); reload and retry",
                    head.revision
                )));
            }
            check_spec_transition(head.state, to)?;
            if to == SpecState::AwaitingApproval {
                let blocking: Vec<String> = {
                    let mut stmt = tx
                        .prepare(
                            "SELECT key FROM spec_clarifications
                             WHERE spec_id = ?1 AND status = 'blocking' ORDER BY key",
                        )
                        .map_err(map_sqlite_err)?;
                    let rows = stmt
                        .query_map(params![spec_id], |r| r.get::<_, String>(0))
                        .map_err(map_sqlite_err)?
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(map_sqlite_err)?;
                    rows
                };
                if !blocking.is_empty() {
                    return Err(AppError::InvalidInput(format!(
                        "Resolve blocking questions first: {}",
                        blocking.join(", ")
                    )));
                }
            }
            tx.execute(
                "UPDATE specifications SET state = ?2, archived = ?3, updated_ms = ?4 WHERE id = ?1",
                params![
                    spec_id,
                    to.as_str(),
                    (to == SpecState::Archived) as i64,
                    now_ms() as i64
                ],
            )
            .map_err(map_sqlite_err)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.spec_summary(workspace_id, spec_id)
    }

    /// Records an answer / status for a clarification in SQLite only (the
    /// Markdown is never patched). Answers written in spec.md win and can
    /// only be changed by editing the file; their status may still become
    /// `assumed`.
    pub fn set_spec_clarification(
        &self,
        workspace_id: &str,
        spec_id: &str,
        key: &str,
        answer: Option<&str>,
        status: ClarificationStatus,
    ) -> Result<(), AppError> {
        validate_id("workspace", workspace_id)?;
        validate_id("specification", spec_id)?;
        validate_id("question", key)?;
        let answer = answer.map(str::trim).filter(|a| !a.is_empty());
        if let Some(a) = answer {
            if a.chars().count() > MAX_ANSWER_CHARS {
                return Err(AppError::InvalidInput(format!(
                    "Answer must be at most {MAX_ANSWER_CHARS} characters"
                )));
            }
        }
        let answer = answer.map(redact_secrets);
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        spec_head(&tx, workspace_id, spec_id)?;
        let row: Option<(Option<String>, Option<String>)> = tx
            .query_row(
                "SELECT answer, answer_source FROM spec_clarifications WHERE spec_id = ?1 AND key = ?2",
                params![spec_id, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let Some((file_answer, source)) = row else {
            return Err(AppError::NotFound(format!("Question {key}")));
        };
        let (answer, source) = if source.as_deref() == Some("file") {
            if answer.is_some() && answer != file_answer {
                return Err(AppError::InvalidInput(format!(
                    "{key} is answered in spec.md; edit the file to change the answer"
                )));
            }
            if matches!(
                status,
                ClarificationStatus::Open | ClarificationStatus::Blocking
            ) {
                return Err(AppError::InvalidInput(format!(
                    "{key} is answered in spec.md; remove the answer there to reopen it"
                )));
            }
            (file_answer, Some("file".to_string()))
        } else {
            let src = answer.as_ref().map(|_| "local".to_string());
            (answer, src)
        };
        if matches!(
            status,
            ClarificationStatus::Answered | ClarificationStatus::Assumed
        ) && answer.is_none()
        {
            return Err(AppError::InvalidInput(format!(
                "An {} question needs an answer",
                status.as_str()
            )));
        }
        tx.execute(
            "UPDATE spec_clarifications SET answer = ?3, status = ?4, answer_source = ?5,
                updated_ms = ?6 WHERE spec_id = ?1 AND key = ?2",
            params![
                spec_id,
                key,
                answer,
                status.as_str(),
                source,
                now_ms() as i64
            ],
        )
        .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok(())
    }

    /// Links a task to a spec of the same workspace (or unlinks it).
    pub fn set_task_spec(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
        spec_id: Option<&str>,
    ) -> Result<TaskDetail, AppError> {
        validate_id("workspace", workspace_id)?;
        validate_id("task", task_id)?;
        if let Some(s) = spec_id {
            validate_id("specification", s)?;
        }
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let rev: i64 = tx
                .query_row(
                    "SELECT revision FROM tasks WHERE id = ?1 AND workspace_id = ?2",
                    params![task_id, workspace_id],
                    |r| r.get(0),
                )
                .optional()
                .map_err(map_sqlite_err)?
                .ok_or_else(|| AppError::NotFound(format!("Task {task_id}")))?;
            if rev != expected_revision {
                return Err(AppError::Conflict(format!(
                    "The task changed (revision {rev}, expected {expected_revision}); reload and retry"
                )));
            }
            if let Some(s) = spec_id {
                let archived: Option<i64> = tx
                    .query_row(
                        "SELECT s.archived FROM specifications s WHERE s.id = ?1
                            AND s.workspace_id = ?2
                            AND EXISTS (SELECT 1 FROM workspace_group_repos g
                                WHERE g.group_id = s.workspace_id
                                AND g.workspace_id = s.home_repo_id)",
                        params![s, workspace_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(map_sqlite_err)?;
                match archived {
                    None => {
                        return Err(AppError::InvalidInput(
                            "The specification is not in this task's workspace (or its repository left it)".into(),
                        ))
                    }
                    Some(a) if a != 0 => {
                        return Err(AppError::InvalidInput(
                            "An archived specification cannot be linked".into(),
                        ))
                    }
                    Some(_) => {}
                }
            }
            // Requirement links belong to the previous spec (SC-09).
            tx.execute(
                "DELETE FROM task_requirements WHERE task_id = ?1
                 AND EXISTS (SELECT 1 FROM tasks WHERE id = ?1 AND spec_id IS NOT ?2)",
                params![task_id, spec_id],
            )
            .map_err(map_sqlite_err)?;
            tx.execute(
                "UPDATE tasks SET spec_id = ?3, revision = revision + 1, updated_ms = ?4
                 WHERE id = ?1 AND revision = ?2",
                params![task_id, expected_revision, spec_id, now_ms() as i64],
            )
            .map_err(map_sqlite_err)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }

    /// The spec row (id, source) indexed at `rel_dir` and its artifact
    /// bindings, for Spec Kit previews and stale checks.
    pub fn speckit_bindings(
        &self,
        workspace_id: &str,
        repo_id: &str,
        rel_dir: &str,
    ) -> Result<SpeckitBindings, AppError> {
        validate_id("workspace", workspace_id)?;
        validate_id("repository", repo_id)?;
        let conn = self.lock_conn()?;
        let spec: Option<(String, String)> = conn
            .query_row(
                "SELECT id, source_kind FROM specifications
                 WHERE workspace_id = ?1 AND home_repo_id = ?2 AND rel_dir = ?3",
                params![workspace_id, repo_id, rel_dir],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let Some((id, kind)) = spec else {
            return Ok((None, Vec::new()));
        };
        let kind = if kind == "speckit" {
            SpecSourceKind::Speckit
        } else {
            SpecSourceKind::Native
        };
        let mut stmt = conn
            .prepare(
                "SELECT rel_path, content_hash, parser_version FROM artifact_bindings
                 WHERE spec_id = ?1 ORDER BY rel_path",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![id], |r| {
                Ok(SpeckitBinding {
                    rel_path: r.get(0)?,
                    hash: r.get(1)?,
                    parser_version: r.get(2)?,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok((Some((id, kind)), rows))
    }

    /// Creates or refreshes the index of one imported Spec Kit feature
    /// folder. Unchanged hashes (and parser version) are a no-op; any change
    /// adds one revision (keyed on the `spec.md` hash) and replaces the
    /// extracted ids. Returns the spec id and whether anything changed.
    pub fn index_speckit(&self, input: &SpeckitIndexInput<'_>) -> Result<(String, bool), AppError> {
        validate_id("workspace", input.workspace_id)?;
        validate_id("repository", input.repo_id)?;
        let now = now_ms() as i64;
        let title = index_title(input.title);
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        let existing: Option<(String, i64, String)> = tx
            .query_row(
                "SELECT id, current_revision, source_kind FROM specifications
                 WHERE workspace_id = ?1 AND home_repo_id = ?2 AND rel_dir = ?3",
                params![input.workspace_id, input.repo_id, input.rel_dir],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let (spec_id, revision) = match existing {
            Some((_, _, kind)) if kind != "speckit" => {
                return Err(AppError::Conflict(format!(
                    "{} is already indexed as a native specification",
                    input.rel_dir
                )));
            }
            Some((id, rev, _)) => (id, rev),
            None => {
                let id = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO specifications (id, workspace_id, home_repo_id, spec_key, seq,
                        title, state, current_revision, rel_dir, archived, missing,
                        requirement_count, created_ms, updated_ms, source_kind)
                     VALUES (?1, ?2, ?3, ?4, 0, ?5, 'draft', 0, ?6, 0, 0, 0, ?7, ?7, 'speckit')",
                    params![
                        id,
                        input.workspace_id,
                        input.repo_id,
                        input.spec_key,
                        title,
                        input.rel_dir,
                        now
                    ],
                )
                .map_err(map_sqlite_err)?;
                (id, 0)
            }
        };
        let mut bindings: HashMap<String, (String, i64)> = HashMap::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT rel_path, content_hash, parser_version FROM artifact_bindings
                     WHERE spec_id = ?1",
                )
                .map_err(map_sqlite_err)?;
            let rows = stmt
                .query_map(params![spec_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                })
                .map_err(map_sqlite_err)?;
            for row in rows {
                let (p, h, v) = row.map_err(map_sqlite_err)?;
                bindings.insert(p, (h, v));
            }
        }
        let same = bindings.len() == input.files.len()
            && input.files.iter().all(|f| {
                bindings
                    .get(&f.rel_path)
                    .is_some_and(|(h, v)| h == &f.hash && *v == PARSER_VERSION)
            });
        let plan_rel = format!("{}/plan.md", input.rel_dir);
        let plan_hash = input
            .files
            .iter()
            .find(|f| f.rel_path == plan_rel)
            .map(|f| f.hash.as_str());
        super::plans::reconcile_artifacts(&tx, &spec_id, Some(input.spec_hash), plan_hash)?;
        if same {
            tx.commit().map_err(map_sqlite_err)?;
            return Ok((spec_id, false));
        }
        let changed: Vec<&str> = input
            .files
            .iter()
            .filter(|f| bindings.get(&f.rel_path).map(|(h, _)| h) != Some(&f.hash))
            .map(|f| f.rel_path.rsplit('/').next().unwrap_or(&f.rel_path))
            .collect();
        let note = if revision == 0 {
            "Imported from Spec Kit".to_string()
        } else if changed.is_empty() {
            "Re-imported from Spec Kit".to_string()
        } else {
            format!("Re-imported from Spec Kit ({})", changed.join(", "))
        };
        let next = revision + 1;
        let rid = Uuid::new_v4().to_string();
        tx.execute(
            "INSERT INTO spec_revisions (id, spec_id, revision, file, sha256,
                parent_revision, created_ms, note)
             VALUES (?1, ?2, ?3, 'spec.md', ?4, ?5, ?6, ?7)",
            params![
                rid,
                spec_id,
                next,
                input.spec_hash,
                (revision > 0).then_some(revision),
                now,
                note
            ],
        )
        .map_err(map_sqlite_err)?;
        tx.execute(
            "DELETE FROM artifact_bindings WHERE spec_id = ?1",
            params![spec_id],
        )
        .map_err(map_sqlite_err)?;
        for f in input.files {
            tx.execute(
                "INSERT INTO artifact_bindings (id, workspace_id, repo_id, source_kind, rel_path,
                    content_hash, size_bytes, modified_ms, parser_version, spec_id, updated_ms)
                 VALUES (?1, ?2, ?3, 'speckit', ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    Uuid::new_v4().to_string(),
                    input.workspace_id,
                    input.repo_id,
                    f.rel_path,
                    f.hash,
                    f.size as i64,
                    f.modified_ms,
                    PARSER_VERSION,
                    spec_id,
                    now
                ],
            )
            .map_err(map_sqlite_err)?;
        }
        apply_parsed(&tx, &spec_id, &rid, input.parsed)?;
        tx.execute(
            "UPDATE specifications SET title = ?2, current_revision = ?3, missing = 0,
                updated_ms = ?4 WHERE id = ?1",
            params![spec_id, title, next, now],
        )
        .map_err(map_sqlite_err)?;
        tx.execute(
            "DELETE FROM spec_revisions WHERE spec_id = ?1 AND revision <= ?2
                AND NOT EXISTS (SELECT 1 FROM requirements r WHERE r.revision_id = spec_revisions.id)
                AND NOT EXISTS (SELECT 1 FROM acceptance_criteria a
                    WHERE a.revision_id = spec_revisions.id)",
            params![spec_id, next - MAX_REVISIONS_PER_SPEC],
        )
        .map_err(map_sqlite_err)?;
        tx.commit().map_err(map_sqlite_err)?;
        Ok((spec_id, true))
    }

    /// Indexed requirements and acceptance criteria of a spec, in file
    /// order (the line number is not stored; it is reported as 0).
    pub fn spec_indexed_ids(
        &self,
        spec_id: &str,
    ) -> Result<(Vec<Requirement>, Vec<AcceptanceCriterion>), AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT r.stable_key, r.text FROM requirements r
                 JOIN spec_revisions v ON v.id = r.revision_id
                 WHERE v.spec_id = ?1 ORDER BY r.position",
            )
            .map_err(map_sqlite_err)?;
        let reqs = stmt
            .query_map(params![spec_id], |r| {
                Ok(Requirement {
                    key: r.get(0)?,
                    text: r.get(1)?,
                    line: 0,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        let mut stmt = conn
            .prepare(
                "SELECT a.stable_key, a.requirement_key, a.text, a.mandatory
                 FROM acceptance_criteria a
                 JOIN spec_revisions v ON v.id = a.revision_id
                 WHERE v.spec_id = ?1 ORDER BY a.position",
            )
            .map_err(map_sqlite_err)?;
        let acs = stmt
            .query_map(params![spec_id], |r| {
                Ok(AcceptanceCriterion {
                    key: r.get(0)?,
                    requirement_key: r.get(1)?,
                    text: r.get(2)?,
                    mandatory: r.get::<_, i64>(3)? != 0,
                    line: 0,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok((reqs, acs))
    }
}

/// The spec row (id, source) at a folder, if any, and its bindings.
pub type SpeckitBindings = (Option<(String, SpecSourceKind)>, Vec<SpeckitBinding>);

/// One indexed artifact of a spec (relative path, hash, parser version).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpeckitBinding {
    pub rel_path: String,
    pub hash: String,
    pub parser_version: i64,
}

/// A file of an imported Spec Kit feature folder, as just read.
#[derive(Debug, Clone)]
pub struct SpeckitIndexFile {
    /// Relative to the repository root, `/`-separated.
    pub rel_path: String,
    pub hash: String,
    pub size: u64,
    pub modified_ms: i64,
}

/// What the importer read from one Spec Kit feature folder.
pub struct SpeckitIndexInput<'a> {
    pub workspace_id: &'a str,
    pub repo_id: &'a str,
    /// The original feature folder (`specs/001-my-feature`).
    pub rel_dir: &'a str,
    pub spec_key: &'a str,
    pub title: &'a str,
    pub spec_hash: &'a str,
    pub files: &'a [SpeckitIndexFile],
    /// Extracted ids (external keys kept verbatim).
    pub parsed: &'a ParsedSpec,
}
