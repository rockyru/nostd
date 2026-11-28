//! Approved engineering memory and task checkpoints (SC-14 / CE-07, CE §8).
//!
//! Compact, typed records in `context.db` (`context_memory`), never a
//! transcript. A record the user adds directly is approved; one proposed
//! from a review finding or a task stays pending until the user approves
//! it. Only approved, non-stale records reach context packages (reason
//! `approved_memory`, CE §7 memory allocation).
//!
//! Bodies are bounded (4 KB), refused when they look like a secret and
//! redacted otherwise. Source references are repository-relative paths
//! with a line range and the SHA-256 of those lines as read from disk when
//! the record was created or approved; on every list and retrieval the
//! lines are hashed again and a mismatch marks the record `stale` with a
//! reason. A new approved record with the same kind and an overlapping
//! source range as an existing one is reported as a conflict so the user
//! can supersede it; nothing is overwritten silently.
//!
//! TODO(CE-09 / MCP): agent-proposed records (`origin = agent_proposal`)
//! need a structured transport from the agent; there is none yet, so no
//! agent writes memory automatically.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::agents::redaction::{contains_likely_secret, redact_secrets};
use crate::context::chunk::estimate_tokens;
use crate::context::db::{db_err, now_ms, ContextDb};
use crate::context::indexer::read_text_checked;
use crate::context::policy::is_denied;
use crate::context::retrieve::{category, reason, slice_lines, ContextEvidence, EvidenceKind};
use crate::context::sha256_hex;
use crate::error::AppError;

pub const MAX_BODY_BYTES: usize = 4 * 1024;
pub const MAX_NOTE_BYTES: usize = 2 * 1024;
pub const MAX_REFS: usize = 16;
const MAX_LIST: usize = 500;
const MAX_PATH_CHARS: usize = 512;
const MAX_ID_CHARS: usize = 128;
/// Synthetic evidence path prefix of a memory record in a package.
pub const MEMORY_PATH_PREFIX: &str = "memory/";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    Decision,
    Convention,
    Fact,
    Blocker,
    Checkpoint,
    ReviewFinding,
}

impl MemoryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Decision => "decision",
            Self::Convention => "convention",
            Self::Fact => "fact",
            Self::Blocker => "blocker",
            Self::Checkpoint => "checkpoint",
            Self::ReviewFinding => "review_finding",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "decision" => Self::Decision,
            "convention" => Self::Convention,
            "blocker" => Self::Blocker,
            "checkpoint" => Self::Checkpoint,
            "review_finding" => Self::ReviewFinding,
            _ => Self::Fact,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryOrigin {
    User,
    /// Reserved for CE-09 / MCP; nothing creates it yet.
    AgentProposal,
    Review,
    /// Proposed from a task (pending until approved).
    Task,
}

impl MemoryOrigin {
    fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::AgentProposal => "agent_proposal",
            Self::Review => "review",
            Self::Task => "task",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "agent_proposal" => Self::AgentProposal,
            "review" => Self::Review,
            "task" => Self::Task,
            _ => Self::User,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryStatus {
    Pending,
    Approved,
    Rejected,
    Stale,
    Superseded,
}

impl MemoryStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Stale => "stale",
            Self::Superseded => "superseded",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "approved" => Self::Approved,
            "rejected" => Self::Rejected,
            "stale" => Self::Stale,
            "superseded" => Self::Superseded,
            _ => Self::Pending,
        }
    }
}

/// A repository-relative line range and the hash of those lines.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceFileRef {
    pub repo_id: String,
    pub path: String,
    pub start_line: i64,
    pub end_line: i64,
    #[serde(default)]
    pub content_hash: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationFact {
    /// Command id or acceptance criterion key.
    pub label: String,
    pub result: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSetFact {
    pub repo_id: String,
    /// Git tree id of the task run's worktree (`None`: could not compute).
    pub tree_id: Option<String>,
}

/// What a checkpoint records (CE §8 resume facts).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointFacts {
    pub task_title: String,
    pub requirement_keys: Vec<String>,
    pub change_set: Vec<ChangeSetFact>,
    pub validation: Vec<ValidationFact>,
    pub blockers: Vec<String>,
    #[serde(default)]
    pub next_steps: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceRefs {
    #[serde(default)]
    pub files: Vec<SourceFileRef>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub review_run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<CheckpointFacts>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub id: String,
    pub workspace_id: String,
    pub repo_id: Option<String>,
    pub kind: MemoryKind,
    pub body: String,
    pub source_refs: SourceRefs,
    pub origin: MemoryOrigin,
    pub status: MemoryStatus,
    pub status_reason: Option<String>,
    pub supersedes_id: Option<String>,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub expires_ms: Option<i64>,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SourceFileInput {
    pub repo_id: String,
    pub path: String,
    pub start_line: i64,
    pub end_line: i64,
}

/// A record the user adds (`propose = false`: approved at once) or proposes
/// from a review finding / task (`propose = true`: pending).
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MemoryInput {
    #[serde(default)]
    pub repo_id: Option<String>,
    pub kind: MemoryKind,
    pub body: String,
    #[serde(default)]
    pub files: Vec<SourceFileInput>,
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub review_run_id: Option<String>,
    #[serde(default)]
    pub propose: bool,
    #[serde(default)]
    pub expires_ms: Option<i64>,
}

/// A record plus the approved records it may contradict (same kind and an
/// overlapping source range); the UI offers "Supersede".
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MemoryWithConflicts {
    pub memory: Memory,
    pub conflicts: Vec<Memory>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotRestore {
    pub checkpoint: Option<Memory>,
    /// What changed since the checkpoint (regenerate that evidence).
    pub stale_items: Vec<String>,
}

/// Repository id -> canonical root, resolved by the caller.
pub type Roots = HashMap<String, PathBuf>;

// ---------------------------------------------------------------------------
// Validation

fn check_id(kind: &str, id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > MAX_ID_CHARS
        || id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput(format!("Invalid {kind} id")));
    }
    Ok(())
}

/// Trimmed, secret-checked, redacted, bounded body.
pub fn clean_text(text: &str, max: usize, what: &str) -> Result<String, AppError> {
    let t = text.trim();
    if contains_likely_secret(t) {
        return Err(AppError::InvalidInput(format!(
            "The {what} looks like it contains a secret; it was not stored"
        )));
    }
    let t = redact_secrets(t);
    if t.len() > max {
        return Err(AppError::InvalidInput(format!(
            "The {what} must be at most {max} bytes"
        )));
    }
    Ok(t)
}

fn clean_body(body: &str) -> Result<String, AppError> {
    let b = clean_text(body, MAX_BODY_BYTES, "memory")?;
    if b.is_empty() {
        return Err(AppError::InvalidInput("Memory text is empty".into()));
    }
    Ok(b)
}

fn valid_rel(path: &str) -> bool {
    !path.is_empty()
        && path.chars().count() <= MAX_PATH_CHARS
        && !path.starts_with('/')
        && !path.starts_with('\\')
        && !path.contains('\0')
        && !path.contains(':')
        && !path.split(['/', '\\']).any(|c| c == "..")
}

type HashKey = (PathBuf, String, i64, i64);
type HashEntry = (u64, Option<std::time::SystemTime>, String);
const MAX_HASH_CACHE: usize = 10_000;

/// Line-range hashes keyed by file, valid while size and mtime match.
fn hash_cache() -> &'static Mutex<HashMap<HashKey, HashEntry>> {
    static C: OnceLock<Mutex<HashMap<HashKey, HashEntry>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// SHA-256 of the lines as on disk now (cached by file size and mtime).
fn hash_lines(roots: &Roots, f: &SourceFileRef) -> Result<String, String> {
    let root = roots
        .get(&f.repo_id)
        .ok_or_else(|| "repository not in the workspace".to_string())?;
    let stat = std::fs::symlink_metadata(root.join(&f.path))
        .ok()
        .filter(|m| m.is_file())
        .map(|m| (m.len(), m.modified().ok()));
    let key: HashKey = (root.clone(), f.path.clone(), f.start_line, f.end_line);
    if let Some((len, mtime)) = stat {
        let cache = hash_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((l, m, h)) = cache.get(&key) {
            if *l == len && *m == mtime && mtime.is_some() {
                return Ok(h.clone());
            }
        }
    }
    let h = hash_lines_uncached(root, f)?;
    if let Some((len, mtime)) = stat {
        let mut cache = hash_cache().lock().unwrap_or_else(|e| e.into_inner());
        if cache.len() >= MAX_HASH_CACHE {
            cache.clear();
        }
        cache.insert(key, (len, mtime, h.clone()));
    }
    Ok(h)
}

fn hash_lines_uncached(root: &std::path::Path, f: &SourceFileRef) -> Result<String, String> {
    let text = read_text_checked(root, &f.path).map_err(|_| "file unreadable".to_string())?;
    let lines = slice_lines(&text, f.start_line, f.end_line)
        .ok_or_else(|| "line range no longer exists".to_string())?;
    Ok(sha256_hex(lines.as_bytes()))
}

fn build_refs(inputs: &[SourceFileInput], roots: &Roots) -> Result<Vec<SourceFileRef>, AppError> {
    if inputs.len() > MAX_REFS {
        return Err(AppError::InvalidInput(format!(
            "At most {MAX_REFS} source references"
        )));
    }
    let mut out = Vec::with_capacity(inputs.len());
    for i in inputs {
        check_id("repository", &i.repo_id)?;
        if !valid_rel(&i.path) || is_denied(&i.path) {
            return Err(AppError::InvalidInput(format!(
                "Invalid source path {}",
                i.path.chars().take(80).collect::<String>()
            )));
        }
        if i.start_line < 1 || i.end_line < i.start_line {
            return Err(AppError::InvalidInput("Invalid source line range".into()));
        }
        let mut f = SourceFileRef {
            repo_id: i.repo_id.clone(),
            path: i.path.clone(),
            start_line: i.start_line,
            end_line: i.end_line,
            content_hash: String::new(),
        };
        f.content_hash = hash_lines(roots, &f)
            .map_err(|e| AppError::InvalidInput(format!("{}: {e}", f.path)))?;
        out.push(f);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Rows

const COLS: &str = "id, workspace_id, repo_id, kind, body, source_refs, origin, status, \
                    status_reason, supersedes_id, created_ms, updated_ms, expires_ms";

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Memory> {
    let refs: String = r.get(5)?;
    Ok(Memory {
        id: r.get(0)?,
        workspace_id: r.get(1)?,
        repo_id: r.get(2)?,
        kind: MemoryKind::parse(&r.get::<_, String>(3)?),
        body: r.get(4)?,
        source_refs: serde_json::from_str(&refs).unwrap_or_default(),
        origin: MemoryOrigin::parse(&r.get::<_, String>(6)?),
        status: MemoryStatus::parse(&r.get::<_, String>(7)?),
        status_reason: r.get(8)?,
        supersedes_id: r.get(9)?,
        created_ms: r.get(10)?,
        updated_ms: r.get(11)?,
        expires_ms: r.get(12)?,
    })
}

fn refs_json(r: &SourceRefs) -> String {
    serde_json::to_string(r).unwrap_or_else(|_| "{}".into())
}

fn insert(db: &ContextDb, m: &Memory) -> Result<(), AppError> {
    let conn = db.lock()?;
    conn.execute(
        &format!("INSERT INTO context_memory ({COLS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)"),
        params![
            m.id,
            m.workspace_id,
            m.repo_id,
            m.kind.as_str(),
            m.body,
            refs_json(&m.source_refs),
            m.origin.as_str(),
            m.status.as_str(),
            m.status_reason,
            m.supersedes_id,
            m.created_ms,
            m.updated_ms,
            m.expires_ms,
        ],
    )
    .map_err(db_err)?;
    Ok(())
}

fn set_status(
    db: &ContextDb,
    id: &str,
    status: MemoryStatus,
    reason: Option<&str>,
) -> Result<(), AppError> {
    let conn = db.lock()?;
    conn.execute(
        "UPDATE context_memory SET status = ?2, status_reason = ?3, updated_ms = ?4 WHERE id = ?1",
        params![id, status.as_str(), reason, now_ms()],
    )
    .map_err(db_err)?;
    Ok(())
}

pub fn get(db: &ContextDb, workspace_id: &str, id: &str) -> Result<Memory, AppError> {
    check_id("memory", id)?;
    let conn = db.lock()?;
    conn.query_row(
        &format!("SELECT {COLS} FROM context_memory WHERE id = ?1 AND workspace_id = ?2"),
        params![id, workspace_id],
        from_row,
    )
    .optional()
    .map_err(db_err)?
    .ok_or_else(|| AppError::NotFound(format!("Memory {id}")))
}

/// Records of a workspace, newest first. `filter` is a fixed SQL fragment
/// (never user input); `limit` only bounds the UI list.
fn query(
    db: &ContextDb,
    workspace_id: &str,
    filter: &str,
    limit: Option<usize>,
) -> Result<Vec<Memory>, AppError> {
    let conn = db.lock()?;
    let limit = limit.map(|n| format!(" LIMIT {n}")).unwrap_or_default();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT {COLS} FROM context_memory WHERE workspace_id = ?1{filter}
             ORDER BY updated_ms DESC, id{limit}"
        ))
        .map_err(db_err)?;
    let rows = stmt
        .query_map(params![workspace_id], from_row)
        .map_err(db_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(db_err)?;
    Ok(rows)
}

/// The UI list (bounded).
fn all(db: &ContextDb, workspace_id: &str) -> Result<Vec<Memory>, AppError> {
    query(db, workspace_id, "", Some(MAX_LIST))
}

/// Every pending / approved record (unbounded): staleness, retrieval,
/// conflicts and blockers.
fn live(db: &ContextDb, workspace_id: &str) -> Result<Vec<Memory>, AppError> {
    query(
        db,
        workspace_id,
        " AND status IN ('pending', 'approved')",
        None,
    )
}

fn overlaps(a: &SourceFileRef, b: &SourceFileRef) -> bool {
    a.repo_id == b.repo_id
        && a.path == b.path
        && a.start_line <= b.end_line
        && b.start_line <= a.end_line
}

/// Approved records with the same kind and an overlapping source range.
fn conflicts_of(db: &ContextDb, m: &Memory) -> Result<Vec<Memory>, AppError> {
    if m.source_refs.files.is_empty() || m.kind == MemoryKind::Checkpoint {
        return Ok(Vec::new());
    }
    Ok(live(db, &m.workspace_id)?
        .into_iter()
        .filter(|o| {
            o.id != m.id
                && o.kind == m.kind
                && o.status == MemoryStatus::Approved
                && o.source_refs
                    .files
                    .iter()
                    .any(|f| m.source_refs.files.iter().any(|g| overlaps(f, g)))
        })
        .collect())
}

// ---------------------------------------------------------------------------
// Lifecycle

pub fn create(
    db: &ContextDb,
    workspace_id: &str,
    input: &MemoryInput,
    roots: &Roots,
) -> Result<MemoryWithConflicts, AppError> {
    check_id("workspace", workspace_id)?;
    if input.kind == MemoryKind::Checkpoint {
        return Err(AppError::InvalidInput(
            "Checkpoints are created from a task snapshot".into(),
        ));
    }
    if let Some(r) = &input.repo_id {
        check_id("repository", r)?;
        if !roots.contains_key(r) {
            return Err(AppError::NotFound(format!(
                "Repository {r} in this workspace"
            )));
        }
    }
    for id in [&input.task_id, &input.review_run_id].into_iter().flatten() {
        check_id("source", id)?;
    }
    let body = clean_body(&input.body)?;
    let files = build_refs(&input.files, roots)?;
    let now = now_ms();
    let m = Memory {
        id: uuid::Uuid::new_v4().to_string(),
        workspace_id: workspace_id.into(),
        repo_id: input.repo_id.clone(),
        kind: input.kind,
        body,
        source_refs: SourceRefs {
            files,
            task_id: input.task_id.clone(),
            review_run_id: input.review_run_id.clone(),
            checkpoint: None,
        },
        origin: if input.review_run_id.is_some() {
            MemoryOrigin::Review
        } else if input.propose && input.task_id.is_some() {
            MemoryOrigin::Task
        } else {
            MemoryOrigin::User
        },
        status: if input.propose {
            MemoryStatus::Pending
        } else {
            MemoryStatus::Approved
        },
        status_reason: None,
        supersedes_id: None,
        created_ms: now,
        updated_ms: now,
        expires_ms: input.expires_ms,
    };
    insert(db, &m)?;
    let conflicts = if m.status == MemoryStatus::Approved {
        conflicts_of(db, &m)?
    } else {
        Vec::new()
    };
    Ok(MemoryWithConflicts {
        memory: m,
        conflicts,
    })
}

/// Pending or stale -> approved. Source hashes are taken again from disk
/// (the user approves the record against the source as it is now).
pub fn approve(
    db: &ContextDb,
    workspace_id: &str,
    id: &str,
    roots: &Roots,
) -> Result<MemoryWithConflicts, AppError> {
    let mut m = get(db, workspace_id, id)?;
    if !matches!(m.status, MemoryStatus::Pending | MemoryStatus::Stale) {
        return Err(AppError::Conflict(format!(
            "Only pending or stale memory can be approved (is {})",
            m.status.as_str()
        )));
    }
    for f in &mut m.source_refs.files {
        f.content_hash =
            hash_lines(roots, f).map_err(|e| AppError::Conflict(format!("{}: {e}", f.path)))?;
    }
    if m.expires_ms.is_some_and(|e| e <= now_ms()) {
        return Err(AppError::Conflict("The memory has expired".into()));
    }
    {
        let conn = db.lock()?;
        conn.execute(
            "UPDATE context_memory SET status = 'approved', status_reason = NULL,
             source_refs = ?2, updated_ms = ?3 WHERE id = ?1",
            params![m.id, refs_json(&m.source_refs), now_ms()],
        )
        .map_err(db_err)?;
    }
    let m = get(db, workspace_id, id)?;
    let conflicts = conflicts_of(db, &m)?;
    Ok(MemoryWithConflicts {
        memory: m,
        conflicts,
    })
}

pub fn reject(db: &ContextDb, workspace_id: &str, id: &str) -> Result<Memory, AppError> {
    let m = get(db, workspace_id, id)?;
    if m.status != MemoryStatus::Pending {
        return Err(AppError::Conflict(
            "Only pending memory can be rejected".into(),
        ));
    }
    set_status(db, id, MemoryStatus::Rejected, None)?;
    get(db, workspace_id, id)
}

/// New text (and kind) for a record; its status is unchanged.
pub fn edit(
    db: &ContextDb,
    workspace_id: &str,
    id: &str,
    body: &str,
    kind: Option<MemoryKind>,
) -> Result<MemoryWithConflicts, AppError> {
    let m = get(db, workspace_id, id)?;
    let kind = kind.unwrap_or(m.kind);
    if (kind == MemoryKind::Checkpoint) != (m.kind == MemoryKind::Checkpoint) {
        return Err(AppError::InvalidInput(
            "A checkpoint stays a checkpoint".into(),
        ));
    }
    let body = clean_body(body)?;
    let conn = db.lock()?;
    conn.execute(
        "UPDATE context_memory SET body = ?2, kind = ?3, updated_ms = ?4 WHERE id = ?1",
        params![id, body, kind.as_str(), now_ms()],
    )
    .map_err(db_err)?;
    drop(conn);
    let m = get(db, workspace_id, id)?;
    // An edited approved record may now contradict another one.
    let conflicts = if m.status == MemoryStatus::Approved {
        conflicts_of(db, &m)?
    } else {
        Vec::new()
    };
    Ok(MemoryWithConflicts {
        memory: m,
        conflicts,
    })
}

/// `new_id` (approved) replaces `old_id` (approved or stale): the old one
/// becomes `superseded` and the new one records what it supersedes.
pub fn supersede(
    db: &ContextDb,
    workspace_id: &str,
    new_id: &str,
    old_id: &str,
) -> Result<Memory, AppError> {
    if new_id == old_id {
        return Err(AppError::InvalidInput(
            "A memory cannot supersede itself".into(),
        ));
    }
    let new = get(db, workspace_id, new_id)?;
    let old = get(db, workspace_id, old_id)?;
    if new.status != MemoryStatus::Approved {
        return Err(AppError::Conflict(
            "Only approved memory can supersede".into(),
        ));
    }
    if !matches!(old.status, MemoryStatus::Approved | MemoryStatus::Stale) {
        return Err(AppError::Conflict(format!(
            "That memory is {} and cannot be superseded",
            old.status.as_str()
        )));
    }
    let now = now_ms();
    let mut conn = db.lock()?;
    let tx = conn.transaction().map_err(db_err)?;
    tx.execute(
        "UPDATE context_memory SET status = 'superseded', status_reason = ?2, updated_ms = ?3
         WHERE id = ?1",
        params![old_id, format!("superseded by {new_id}"), now],
    )
    .map_err(db_err)?;
    tx.execute(
        "UPDATE context_memory SET supersedes_id = ?2, updated_ms = ?3 WHERE id = ?1",
        params![new_id, old_id, now],
    )
    .map_err(db_err)?;
    tx.commit().map_err(db_err)?;
    drop(conn);
    get(db, workspace_id, new_id)
}

pub fn delete(db: &ContextDb, workspace_id: &str, id: &str) -> Result<(), AppError> {
    get(db, workspace_id, id)?;
    let conn = db.lock()?;
    conn.execute(
        "UPDATE context_memory SET supersedes_id = NULL WHERE supersedes_id = ?1",
        params![id],
    )
    .map_err(db_err)?;
    conn.execute("DELETE FROM context_memory WHERE id = ?1", params![id])
        .map_err(db_err)?;
    Ok(())
}

/// Deletes every record of the workspace; returns how many.
pub fn delete_all(db: &ContextDb, workspace_id: &str) -> Result<usize, AppError> {
    let conn = db.lock()?;
    conn.execute(
        "UPDATE context_memory SET supersedes_id = NULL WHERE workspace_id = ?1",
        params![workspace_id],
    )
    .map_err(db_err)?;
    conn.execute(
        "DELETE FROM context_memory WHERE workspace_id = ?1",
        params![workspace_id],
    )
    .map_err(db_err)
}

/// Approved / pending records whose source changed (or that expired)
/// become `stale` with a reason. Records with a source in a repository not
/// in `roots` are skipped unless `missing_is_stale`.
fn refresh(
    db: &ContextDb,
    workspace_id: &str,
    roots: &Roots,
    missing_is_stale: bool,
) -> Result<(), AppError> {
    let now = now_ms();
    for m in live(db, workspace_id)? {
        if !matches!(m.status, MemoryStatus::Approved | MemoryStatus::Pending) {
            continue;
        }
        let mut reason: Option<String> = None;
        if m.expires_ms.is_some_and(|e| e <= now) {
            reason = Some("expired".into());
        }
        for f in &m.source_refs.files {
            if reason.is_some() {
                break;
            }
            if !roots.contains_key(&f.repo_id) && !missing_is_stale {
                continue;
            }
            match hash_lines(roots, f) {
                Ok(h) if h == f.content_hash => {}
                Ok(_) => {
                    reason = Some(format!(
                        "source changed: {}:{}-{}",
                        f.path, f.start_line, f.end_line
                    ))
                }
                Err(e) => reason = Some(format!("{}: {e}", f.path)),
            }
        }
        if let Some(r) = reason {
            set_status(db, &m.id, MemoryStatus::Stale, Some(&r))?;
        }
    }
    Ok(())
}

/// Every record of the workspace (newest first), staleness checked first.
/// `roots` = every repository of the workspace.
pub fn list(db: &ContextDb, workspace_id: &str, roots: &Roots) -> Result<Vec<Memory>, AppError> {
    refresh(db, workspace_id, roots, true)?;
    all(db, workspace_id)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportRecord<'a> {
    id: &'a str,
    repo_id: Option<&'a str>,
    kind: MemoryKind,
    body: &'a str,
    source_refs: &'a SourceRefs,
    origin: MemoryOrigin,
    status: MemoryStatus,
    status_reason: Option<&'a str>,
    supersedes_id: Option<&'a str>,
    created_ms: i64,
    updated_ms: i64,
    expires_ms: Option<i64>,
}

/// JSON export of the workspace's memory. Paths are repository-relative;
/// no absolute path or workspace root is included.
pub fn export(db: &ContextDb, workspace_id: &str) -> Result<String, AppError> {
    let rows = query(db, workspace_id, "", None)?;
    let records: Vec<ExportRecord<'_>> = rows
        .iter()
        .map(|m| ExportRecord {
            id: &m.id,
            repo_id: m.repo_id.as_deref(),
            kind: m.kind,
            body: &m.body,
            source_refs: &m.source_refs,
            origin: m.origin,
            status: m.status,
            status_reason: m.status_reason.as_deref(),
            supersedes_id: m.supersedes_id.as_deref(),
            created_ms: m.created_ms,
            updated_ms: m.updated_ms,
            expires_ms: m.expires_ms,
        })
        .collect();
    let doc = serde_json::json!({
        "format": "nostd-memory",
        "version": 1,
        "memories": records,
    });
    serde_json::to_string_pretty(&doc)
        .map_err(|e| AppError::StorageError(format!("memory export: {e}")))
}

// ---------------------------------------------------------------------------
// Retrieval

/// The text a package carries for a record.
pub fn render_body(m: &Memory) -> String {
    format!("[{}] {}", m.kind.as_str(), m.body)
}

fn evidence_for(m: &Memory, repo_id: &str) -> ContextEvidence {
    let text = render_body(m);
    ContextEvidence {
        repo_id: repo_id.to_string(),
        relative_path: format!("{MEMORY_PATH_PREFIX}{}", m.id),
        start_line: 1,
        end_line: text.lines().count().max(1) as i64,
        content_hash: sha256_hex(text.as_bytes()),
        reason_codes: vec![reason::APPROVED_MEMORY.into()],
        estimated_tokens: estimate_tokens(text.chars().count()),
        stale: false,
        kind: EvidenceKind::Memory,
        category: category::MEMORY.into(),
    }
}

/// Approved, non-stale records for a request scope (`roots` = the
/// request's repositories): repository-less records and those of an
/// in-scope repository whose sources all lie in scope; checkpoints only
/// for `task_id` (its newest one). Staleness is checked first.
pub fn retrieval_items(
    db: &ContextDb,
    workspace_id: &str,
    repo_ids: &[String],
    task_id: Option<&str>,
    roots: &Roots,
) -> Result<Vec<ContextEvidence>, AppError> {
    let Some(first) = repo_ids.first() else {
        return Ok(Vec::new());
    };
    refresh(db, workspace_id, roots, false)?;
    let mut out = Vec::new();
    let mut checkpoint_taken = false;
    for m in live(db, workspace_id)? {
        if m.status != MemoryStatus::Approved {
            continue;
        }
        if let Some(r) = &m.repo_id {
            if !repo_ids.contains(r) {
                continue;
            }
        }
        if m.source_refs
            .files
            .iter()
            .any(|f| !repo_ids.contains(&f.repo_id))
        {
            continue;
        }
        if m.kind == MemoryKind::Checkpoint {
            if checkpoint_taken || task_id.is_none() || m.source_refs.task_id.as_deref() != task_id
            {
                continue;
            }
            checkpoint_taken = true;
        }
        out.push(evidence_for(&m, m.repo_id.as_deref().unwrap_or(first)));
    }
    Ok(out)
}

/// Body of a memory evidence item at preview time: only while the record
/// is still approved (a stale, rejected or deleted record has none).
pub fn preview_body(db: &ContextDb, workspace_id: &str, rel: &str) -> Option<String> {
    let id = rel.strip_prefix(MEMORY_PATH_PREFIX)?;
    let m = get(db, workspace_id, id).ok()?;
    (m.status == MemoryStatus::Approved).then(|| render_body(&m))
}

// ---------------------------------------------------------------------------
// Checkpoints

fn join_limited(items: &[String], max: usize) -> String {
    if items.is_empty() {
        return "none".into();
    }
    let mut s: String = items
        .iter()
        .take(max)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if items.len() > max {
        s.push_str(&format!(" (+{} more)", items.len() - max));
    }
    s
}

/// The human-readable checkpoint text (bounded to [`MAX_BODY_BYTES`]).
pub fn checkpoint_body(f: &CheckpointFacts) -> String {
    let trees: Vec<String> = f
        .change_set
        .iter()
        .map(|c| {
            format!(
                "{} {}",
                c.repo_id,
                c.tree_id
                    .as_deref()
                    .map(|t| &t[..t.len().min(12)])
                    .unwrap_or("unknown")
            )
        })
        .collect();
    let checks: Vec<String> = f
        .validation
        .iter()
        .map(|v| format!("{} {}", v.label, v.result))
        .collect();
    let mut s =
        format!(
        "Task: {}\nRequirements: {}\nChange set: {}\nValidation: {}\nBlockers: {}\nNext steps: {}",
        f.task_title,
        join_limited(&f.requirement_keys, 40),
        join_limited(&trees, 8),
        join_limited(&checks, 20),
        join_limited(&f.blockers, 10),
        if f.next_steps.is_empty() { "none" } else { &f.next_steps },
    );
    if s.len() > MAX_BODY_BYTES {
        let mut cut = MAX_BODY_BYTES - 3;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push_str("...");
    }
    s
}

/// Records a checkpoint for `task_id` (user action: approved at once).
pub fn create_checkpoint(
    db: &ContextDb,
    workspace_id: &str,
    repo_id: Option<String>,
    task_id: &str,
    mut facts: CheckpointFacts,
) -> Result<Memory, AppError> {
    check_id("workspace", workspace_id)?;
    check_id("task", task_id)?;
    facts.next_steps = clean_text(&facts.next_steps, MAX_NOTE_BYTES, "next steps note")?;
    facts.task_title = redact_secrets(&facts.task_title);
    let now = now_ms();
    let m = Memory {
        id: uuid::Uuid::new_v4().to_string(),
        workspace_id: workspace_id.into(),
        repo_id,
        kind: MemoryKind::Checkpoint,
        body: checkpoint_body(&facts),
        source_refs: SourceRefs {
            files: Vec::new(),
            task_id: Some(task_id.into()),
            review_run_id: None,
            checkpoint: Some(facts),
        },
        origin: MemoryOrigin::User,
        status: MemoryStatus::Approved,
        status_reason: None,
        supersedes_id: None,
        created_ms: now,
        updated_ms: now,
        expires_ms: None,
    };
    insert(db, &m)?;
    Ok(m)
}

/// Approved, non-stale `blocker` records linked to `task_id`.
pub fn open_blockers(
    db: &ContextDb,
    workspace_id: &str,
    task_id: &str,
) -> Result<Vec<String>, AppError> {
    Ok(live(db, workspace_id)?
        .into_iter()
        .filter(|m| {
            m.kind == MemoryKind::Blocker
                && m.status == MemoryStatus::Approved
                && m.source_refs.task_id.as_deref() == Some(task_id)
        })
        .map(|m| m.body.chars().take(200).collect())
        .collect())
}

/// What differs between a checkpoint and the current facts.
pub fn checkpoint_drift(then: &CheckpointFacts, now: &CheckpointFacts) -> Vec<String> {
    let mut out = Vec::new();
    if then.requirement_keys != now.requirement_keys {
        out.push("Linked requirements changed".to_string());
    }
    let trees_now: BTreeMap<&str, &Option<String>> = now
        .change_set
        .iter()
        .map(|c| (c.repo_id.as_str(), &c.tree_id))
        .collect();
    for c in &then.change_set {
        match trees_now.get(c.repo_id.as_str()) {
            Some(t) if **t == c.tree_id && c.tree_id.is_some() => {}
            _ => out.push(format!(
                "Change set in {} differs from the checkpoint",
                c.repo_id
            )),
        }
    }
    let results_now: BTreeMap<&str, &str> = now
        .validation
        .iter()
        .map(|v| (v.label.as_str(), v.result.as_str()))
        .collect();
    for v in &then.validation {
        if results_now.get(v.label.as_str()) != Some(&v.result.as_str()) {
            out.push(format!(
                "Validation {} is no longer {}; re-run it",
                v.label, v.result
            ));
        }
    }
    for b in &then.blockers {
        if !now.blockers.contains(b) {
            out.push(format!("Blocker no longer open: {b}"));
        }
    }
    out
}

/// The newest checkpoint of `task_id` and what changed since (stale items).
pub fn restore(
    db: &ContextDb,
    workspace_id: &str,
    task_id: &str,
    current: &CheckpointFacts,
) -> Result<SnapshotRestore, AppError> {
    check_id("task", task_id)?;
    let checkpoint = query(
        db,
        workspace_id,
        " AND kind = 'checkpoint' AND status IN ('approved', 'stale')",
        None,
    )?
    .into_iter()
    .find(|m| {
        m.kind == MemoryKind::Checkpoint
            && m.source_refs.task_id.as_deref() == Some(task_id)
            && matches!(m.status, MemoryStatus::Approved | MemoryStatus::Stale)
    });
    let stale_items = checkpoint
        .as_ref()
        .and_then(|c| c.source_refs.checkpoint.as_ref())
        .map(|f| checkpoint_drift(f, current))
        .unwrap_or_default();
    Ok(SnapshotRestore {
        checkpoint,
        stale_items,
    })
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
