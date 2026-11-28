//! Evidence rows and waivers (SC-10, spec-driven §11).
//!
//! Evidence is an observed result bound to a fingerprint: the repository's
//! tree id at the time (`git::review_tree_id`) plus the spec.md hash. It is
//! append-only except for linking an unlinked row to acceptance criteria
//! after the fact. Coverage is computed from these rows by
//! `specs::traceability`, never stored.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{map_sqlite_err, now_ms, StorageService};
use crate::agents::redaction::redact_secrets;
use crate::error::AppError;

/// Inline output excerpt kept per row.
pub const MAX_OUTPUT_REF_BYTES: usize = 16 * 1024;
pub const MAX_EVIDENCE_NOTE_CHARS: usize = 2_000;
const MAX_EVIDENCE_RETURNED: i64 = 1_000;
const MAX_CRITERIA_PER_ROW: usize = 100;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceKind {
    ValidationCommand,
    Manual,
    Review,
    Ci,
}

impl EvidenceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ValidationCommand => "validation_command",
            Self::Manual => "manual",
            Self::Review => "review",
            Self::Ci => "ci",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "validation_command" => Self::ValidationCommand,
            "review" => Self::Review,
            "ci" => Self::Ci,
            _ => Self::Manual,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceResult {
    Pass,
    Fail,
    Error,
}

impl EvidenceResult {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Error => "error",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "pass" => Self::Pass,
            "fail" => Self::Fail,
            _ => Self::Error,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaiverKind {
    Waived,
    NotApplicable,
}

impl WaiverKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Waived => "waived",
            Self::NotApplicable => "not_applicable",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRow {
    pub id: String,
    pub spec_id: String,
    pub task_id: Option<String>,
    pub criterion_key: Option<String>,
    pub requirement_key: Option<String>,
    pub repo_id: String,
    pub run_id: Option<String>,
    pub kind: EvidenceKind,
    pub command_id: Option<String>,
    pub result: EvidenceResult,
    /// Tree id of the directory at run time (`None` outside Git).
    pub tree_id: Option<String>,
    pub spec_revision_hash: String,
    pub observed_ms: i64,
    /// Bounded, redacted output excerpt.
    pub output_ref: Option<String>,
    pub note: Option<String>,
    pub recorded_by: String,
    /// Canonical path of the linked worktree the observation ran in
    /// (`None` = the repository root).
    pub location: Option<String>,
    /// Why this row can never verify (e.g. no tree id could be computed).
    pub unverified_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WaiverRow {
    pub id: String,
    pub spec_id: String,
    pub requirement_key: Option<String>,
    pub criterion_key: Option<String>,
    pub kind: WaiverKind,
    pub reason: String,
    pub spec_revision_hash: String,
    pub created_ms: i64,
}

/// One observation; `criterion_keys` empty = an unlinked row (it verifies
/// nothing until linked).
#[derive(Debug, Clone)]
pub struct EvidenceInput {
    pub spec_id: String,
    pub task_id: Option<String>,
    pub criterion_keys: Vec<String>,
    pub requirement_key: Option<String>,
    pub repo_id: String,
    pub run_id: Option<String>,
    pub kind: EvidenceKind,
    pub command_id: Option<String>,
    pub result: EvidenceResult,
    pub tree_id: Option<String>,
    pub spec_revision_hash: String,
    pub output: Option<String>,
    pub note: Option<String>,
    pub recorded_by: String,
    pub location: Option<String>,
}

/// `PREFIX-` + 3..=6 digits (the spec parser's key format).
pub fn validate_spec_key(prefix: &str, key: &str) -> Result<(), AppError> {
    let ok = key
        .strip_prefix(prefix)
        .is_some_and(|d| (3..=6).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()));
    if !ok {
        return Err(AppError::InvalidInput(format!(
            "Invalid key {}",
            key.chars().take(32).collect::<String>()
        )));
    }
    Ok(())
}

/// Last `max` bytes of `s`, redacted before it is cut (the cut lands on a
/// line boundary when there is one).
pub fn bounded_tail(s: &str, max: usize) -> String {
    let red = redact_secrets(s);
    if red.len() > max {
        let mut start = red.len() - max;
        while !red.is_char_boundary(start) {
            start += 1;
        }
        if let Some(nl) = red[start..].find('\n') {
            if nl + 1 < red.len() - start {
                return red[start + nl + 1..].to_string();
            }
        }
    }
    if red.len() <= max {
        return red;
    }
    let mut start = red.len() - max;
    while !red.is_char_boundary(start) {
        start += 1;
    }
    red[start..].to_string()
}

fn clean_note(note: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(n) = note.map(str::trim).filter(|n| !n.is_empty()) else {
        return Ok(None);
    };
    if n.chars().count() > MAX_EVIDENCE_NOTE_CHARS {
        return Err(AppError::InvalidInput(format!(
            "A note is at most {MAX_EVIDENCE_NOTE_CHARS} characters"
        )));
    }
    Ok(Some(redact_secrets(n)))
}

const EVIDENCE_COLUMNS: &str = "id, spec_id, task_id, criterion_key, requirement_key, repo_id, \
    run_id, kind, command_id, result, tree_id, spec_revision_hash, observed_ms, output_ref, note, \
    recorded_by, location, unverified_reason";

fn row_to_evidence(r: &Row<'_>) -> rusqlite::Result<EvidenceRow> {
    Ok(EvidenceRow {
        id: r.get(0)?,
        spec_id: r.get(1)?,
        task_id: r.get(2)?,
        criterion_key: r.get(3)?,
        requirement_key: r.get(4)?,
        repo_id: r.get(5)?,
        run_id: r.get(6)?,
        kind: EvidenceKind::parse(&r.get::<_, String>(7)?),
        command_id: r.get(8)?,
        result: EvidenceResult::parse(&r.get::<_, String>(9)?),
        tree_id: r.get(10)?,
        spec_revision_hash: r.get(11)?,
        observed_ms: r.get(12)?,
        output_ref: r.get(13)?,
        note: r.get(14)?,
        recorded_by: r.get(15)?,
        location: r.get(16)?,
        unverified_reason: r.get(17)?,
    })
}

impl StorageService {
    /// Records one observation (one row per criterion key, or one unlinked
    /// row). Manual evidence needs a note.
    pub fn insert_evidence(&self, input: &EvidenceInput) -> Result<Vec<EvidenceRow>, AppError> {
        if input.criterion_keys.len() > MAX_CRITERIA_PER_ROW {
            return Err(AppError::InvalidInput(
                "Too many acceptance criteria".into(),
            ));
        }
        for k in &input.criterion_keys {
            validate_spec_key("AC-", k)?;
        }
        if let Some(r) = &input.requirement_key {
            validate_spec_key("REQ-", r)?;
        }
        let note = clean_note(input.note.as_deref())?;
        if input.kind == EvidenceKind::Manual && note.is_none() {
            return Err(AppError::InvalidInput(
                "Manual evidence needs a note saying what was checked".into(),
            ));
        }
        let output = input
            .output
            .as_deref()
            .map(|o| bounded_tail(o, MAX_OUTPUT_REF_BYTES));
        let observed = now_ms() as i64;
        // Without a tree id the observation cannot be tied to the files it
        // saw: it is kept for the record but never verifies anything.
        let unverified_reason: Option<&str> = input
            .tree_id
            .is_none()
            .then_some("No Git tree id could be computed for the files at run time");
        let keys: Vec<Option<&String>> = if input.criterion_keys.is_empty() {
            vec![None]
        } else {
            input.criterion_keys.iter().map(Some).collect()
        };
        let mut ids = Vec::new();
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            for k in keys {
                let id = Uuid::new_v4().to_string();
                tx.execute(
                    &format!(
                        "INSERT INTO evidence ({EVIDENCE_COLUMNS}) VALUES
                         (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)"
                    ),
                    params![
                        id,
                        input.spec_id,
                        input.task_id,
                        k,
                        input.requirement_key,
                        input.repo_id,
                        input.run_id,
                        input.kind.as_str(),
                        input.command_id,
                        input.result.as_str(),
                        input.tree_id,
                        input.spec_revision_hash,
                        observed,
                        output,
                        note,
                        input.recorded_by,
                        input.location,
                        unverified_reason,
                    ],
                )
                .map_err(map_sqlite_err)?;
                ids.push(id);
            }
            tx.commit().map_err(map_sqlite_err)?;
        }
        let all = self.list_all_evidence(&input.spec_id)?;
        Ok(all.into_iter().filter(|e| ids.contains(&e.id)).collect())
    }

    /// Newest first, capped for display.
    pub fn list_evidence(&self, spec_id: &str) -> Result<Vec<EvidenceRow>, AppError> {
        self.query_evidence(spec_id, MAX_EVIDENCE_RETURNED)
    }

    /// Every row of a spec (coverage is computed over all of them).
    pub fn list_all_evidence(&self, spec_id: &str) -> Result<Vec<EvidenceRow>, AppError> {
        self.query_evidence(spec_id, -1)
    }

    fn query_evidence(&self, spec_id: &str, limit: i64) -> Result<Vec<EvidenceRow>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {EVIDENCE_COLUMNS} FROM evidence WHERE spec_id = ?1
                 ORDER BY observed_ms DESC, rowid DESC LIMIT ?2"
            ))
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id, limit], row_to_evidence)
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err);
        rows
    }

    /// Links an unlinked row to acceptance criteria (the first key goes on
    /// the row, further keys get copies with the same observation). Only a
    /// passing validation row can be linked after the fact.
    pub fn link_evidence(
        &self,
        spec_id: &str,
        evidence_id: &str,
        criterion_keys: &[String],
    ) -> Result<Vec<EvidenceRow>, AppError> {
        if criterion_keys.is_empty() || criterion_keys.len() > MAX_CRITERIA_PER_ROW {
            return Err(AppError::InvalidInput(
                "Pick at least one acceptance criterion".into(),
            ));
        }
        for k in criterion_keys {
            validate_spec_key("AC-", k)?;
        }
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let row = tx
                .query_row(
                    &format!(
                        "SELECT {EVIDENCE_COLUMNS} FROM evidence WHERE id = ?1 AND spec_id = ?2"
                    ),
                    params![evidence_id, spec_id],
                    row_to_evidence,
                )
                .optional()
                .map_err(map_sqlite_err)?
                .ok_or_else(|| AppError::NotFound(format!("Evidence {evidence_id}")))?;
            if row.criterion_key.is_some() {
                return Err(AppError::InvalidInput(
                    "This evidence is already linked".into(),
                ));
            }
            if row.kind != EvidenceKind::ValidationCommand {
                return Err(AppError::InvalidInput(
                    "Only validation command results can be linked afterwards".into(),
                ));
            }
            if row.result != EvidenceResult::Pass {
                return Err(AppError::InvalidInput(
                    "Only a passing result can be linked afterwards".into(),
                ));
            }
            tx.execute(
                "UPDATE evidence SET criterion_key = ?2 WHERE id = ?1",
                params![evidence_id, criterion_keys[0]],
            )
            .map_err(map_sqlite_err)?;
            for k in &criterion_keys[1..] {
                tx.execute(
                    &format!(
                        "INSERT INTO evidence ({EVIDENCE_COLUMNS})
                         SELECT ?2, spec_id, task_id, ?3, requirement_key, repo_id, run_id, kind,
                            command_id, result, tree_id, spec_revision_hash, observed_ms,
                            output_ref, note, recorded_by, location, unverified_reason
                         FROM evidence WHERE id = ?1"
                    ),
                    params![evidence_id, Uuid::new_v4().to_string(), k],
                )
                .map_err(map_sqlite_err)?;
            }
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.list_evidence(spec_id)
    }

    /// A waiver (or not-applicable mark) of one requirement or criterion,
    /// bound to the spec.md hash it was made for. A reason is required.
    pub fn add_waiver(
        &self,
        spec_id: &str,
        requirement_key: Option<&str>,
        criterion_key: Option<&str>,
        kind: WaiverKind,
        reason: &str,
        spec_revision_hash: &str,
    ) -> Result<WaiverRow, AppError> {
        match (requirement_key, criterion_key) {
            (Some(r), None) => validate_spec_key("REQ-", r)?,
            (None, Some(c)) => validate_spec_key("AC-", c)?,
            _ => {
                return Err(AppError::InvalidInput(
                    "Waive exactly one requirement or acceptance criterion".into(),
                ))
            }
        }
        let reason = clean_note(Some(reason))?
            .ok_or_else(|| AppError::InvalidInput("A waiver needs a reason".into()))?;
        let id = Uuid::new_v4().to_string();
        let created = now_ms() as i64;
        self.lock_conn()?
            .execute(
                "INSERT INTO evidence_waivers (id, spec_id, requirement_key, criterion_key, kind,
                    reason, spec_revision_hash, created_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    id,
                    spec_id,
                    requirement_key,
                    criterion_key,
                    kind.as_str(),
                    reason,
                    spec_revision_hash,
                    created
                ],
            )
            .map_err(map_sqlite_err)?;
        Ok(WaiverRow {
            id,
            spec_id: spec_id.into(),
            requirement_key: requirement_key.map(str::to_string),
            criterion_key: criterion_key.map(str::to_string),
            kind,
            reason,
            spec_revision_hash: spec_revision_hash.into(),
            created_ms: created,
        })
    }

    pub fn list_waivers(&self, spec_id: &str) -> Result<Vec<WaiverRow>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, spec_id, requirement_key, criterion_key, kind, reason,
                    spec_revision_hash, created_ms
                 FROM evidence_waivers WHERE spec_id = ?1 ORDER BY created_ms DESC, rowid DESC",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![spec_id], |r| {
                Ok(WaiverRow {
                    id: r.get(0)?,
                    spec_id: r.get(1)?,
                    requirement_key: r.get(2)?,
                    criterion_key: r.get(3)?,
                    kind: if r.get::<_, String>(4)? == "not_applicable" {
                        WaiverKind::NotApplicable
                    } else {
                        WaiverKind::Waived
                    },
                    reason: r.get(5)?,
                    spec_revision_hash: r.get(6)?,
                    created_ms: r.get(7)?,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err);
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_bounded_and_redacted() {
        let secret = ["gh", "p_", "abcdefghijklmnop", "qrstuvwxyz0123456789"].concat();
        let long = format!("{}\ntoken={secret}\n", "x".repeat(40_000));
        let t = bounded_tail(&long, MAX_OUTPUT_REF_BYTES);
        assert!(t.len() <= MAX_OUTPUT_REF_BYTES);
        assert!(!t.contains(&secret));
        assert_eq!(bounded_tail("short", 10), "short");
        // Multi-byte boundary.
        assert!(bounded_tail(&"é".repeat(100), 51).len() <= 51);
    }

    #[test]
    fn upgrades_a_v18_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("v18.db");
        {
            let mut conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            super::super::apply_migrations_through(&mut conn, 18).unwrap();
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('evidence', 'evidence_waivers')",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0);
        }
        let s = StorageService::open_path(&db).unwrap();
        assert!(s.list_evidence("nope").unwrap().is_empty());
        assert!(s.list_waivers("nope").unwrap().is_empty());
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
