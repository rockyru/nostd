//! Read-only Spec Kit discovery and import (SC-05, ADR 0003 decision 5).
//!
//! Only layout facts stated in the official Spec Kit docs are relied on:
//! `.specify/memory/constitution.md`, `.specify/{scripts,templates}/`,
//! `.specify/feature.json` (the active feature folder),
//! `.specify/integration.json`, optional `.specify/{bugs,assessments}/<slug>/`
//! and feature folders `specs/<feature>/` holding `spec.md`, `plan.md`,
//! `tasks.md` and optionally `checklists/requirements.md`. The docs do not
//! define requirement or task id syntax, so id extraction is configurable and
//! the non-native defaults are labelled as unverified conventions.
//!
//! Nothing here writes into the repository: discovery and preview only read,
//! and import writes SQLite rows (`source_kind = 'speckit'`) that point at
//! the external files, which stay the source of truth. Every path is built
//! from the canonical repository root and fixed or validated names; every
//! component is checked with `symlink_metadata`, so symlinks are reported and
//! never followed, and nothing outside the repository is read.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::files::{self, SpecFileKind};
use super::parser::{AcceptanceCriterion, Diagnostic, ParsedSpec, Requirement, Severity};
use super::{diag, resolve_home, SpecDetail, SpecFileContent};
use crate::error::AppError;
use crate::storage::{
    spec_manual_targets, SpecSourceKind, SpecSummary, SpeckitIndexFile, SpeckitIndexInput,
    StorageService,
};

pub const SPECIFY_DIR: &str = ".specify";
pub const SPECS_DIR: &str = "specs";
/// Most feature folders looked at per repository.
pub const MAX_FEATURE_DIRS: usize = 200;
/// Largest file read (Markdown or JSON).
pub const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// Other entries listed per feature folder.
const MAX_OTHER_FILES: usize = 100;
/// Slugs listed under `.specify/bugs` and `.specify/assessments`.
const MAX_SLUGS: usize = 100;
const MAX_JSON_KEYS: usize = 50;
const MAX_RAW_CHARS: usize = 500;
const MAX_ID_TEXT_CHARS: usize = 2_000;
const MAX_PATTERNS: usize = 16;
const MAX_CLI_OUTPUT: usize = 4 * 1024;
const CLI_TIMEOUT: Duration = Duration::from_secs(5);
/// The `.specify/feature.json` key read as the active feature folder. The
/// docs say the file records it (override: `SPECIFY_FEATURE_DIRECTORY`)
/// but do not show the JSON shape; any other key is kept as raw text.
pub const FEATURE_DIR_KEY: &str = "feature_directory";
const UNVERIFIED: &str = "unverified convention; not stated in official docs";

/// Spec Kit files of a feature folder that are hashed and bound on import.
pub const FEATURE_FILES: [&str; 4] = [
    "spec.md",
    "plan.md",
    "tasks.md",
    "checklists/requirements.md",
];

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LayoutVerdict {
    Supported,
    Partial,
    Unsupported,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FileStatus {
    Ok,
    TooLarge,
    Symlink,
    NotAFile,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeckitFile {
    /// Within the feature folder (`checklists/requirements.md`).
    pub name: String,
    /// Relative to the repository root, `/`-separated.
    pub rel_path: String,
    pub size_bytes: u64,
    /// SHA-256 of the bytes; `None` unless `status` is `ok`.
    pub sha256: Option<String>,
    pub status: FileStatus,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeckitFeature {
    pub name: String,
    /// `specs/<name>`.
    pub rel_dir: String,
    pub verdict: LayoutVerdict,
    /// The known files that exist.
    pub files: Vec<SpeckitFile>,
    /// Other entries (names only, not read), bounded.
    pub other_files: Vec<String>,
    /// `feature.json` names this folder.
    pub active: bool,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RawField {
    pub key: String,
    /// The JSON value as text, truncated.
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FeatureJsonInfo {
    pub size_bytes: u64,
    /// A JSON object within the size limit.
    pub valid: bool,
    /// The recorded folder, verbatim (truncated).
    pub feature_directory: Option<String>,
    /// That folder, relative to the root, when it resolves inside the
    /// repository to a folder. It is reported, never followed.
    pub resolved_rel_dir: Option<String>,
    pub feature_directory_valid: bool,
    pub unknown_fields: Vec<RawField>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct JsonFileInfo {
    pub size_bytes: u64,
    pub valid: bool,
    /// Top-level keys of an object (not interpreted).
    pub top_level_keys: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConstitutionInfo {
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub status: FileStatus,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CliStatus {
    NotInstalled,
    /// `specify --version` exited successfully.
    Ok,
    /// It ran but failed (the flag may be unsupported); see the raw output.
    Failed,
    Timeout,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeckitCli {
    pub status: CliStatus,
    /// Bounded raw stdout + stderr of `specify --version`, never parsed.
    pub output: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeckitDiscovery {
    pub repo_id: String,
    pub specify_dir: bool,
    pub scripts_dir: bool,
    pub templates_dir: bool,
    pub constitution: Option<ConstitutionInfo>,
    pub feature_json: Option<FeatureJsonInfo>,
    pub integration_json: Option<JsonFileInfo>,
    pub bugs: Vec<String>,
    pub assessments: Vec<String>,
    pub specs_dir: bool,
    pub features: Vec<SpeckitFeature>,
    /// Symlinks found and not followed (relative paths).
    pub skipped_symlinks: Vec<String>,
    /// More than [`MAX_FEATURE_DIRS`] feature folders exist.
    pub truncated: bool,
    pub cli: SpeckitCli,
    pub verdict: LayoutVerdict,
    pub diagnostics: Vec<Diagnostic>,
}

// ---------------------------------------------------------------------------
// Id patterns

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum IdKind {
    /// Indexed as a requirement (from `spec.md`).
    Requirement,
    /// Indexed as an acceptance criterion (from `spec.md`).
    Acceptance,
    /// Counted in `tasks.md`; not indexed.
    Task,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PatternOrigin {
    /// nostd's own `REQ-` / `AC-` ids.
    Native,
    /// Commonly seen in Spec Kit projects; not in the official docs.
    Convention,
    #[default]
    Custom,
}

/// `<prefix>` followed by at least `min_digits` ASCII digits, at word
/// boundaries (`FR-\d{3,}` is `{ prefix: "FR-", min_digits: 3 }`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct IdPattern {
    pub prefix: String,
    pub min_digits: u8,
    pub kind: IdKind,
    /// Recomputed by [`validate_patterns`]; input values are ignored.
    #[serde(default)]
    pub origin: PatternOrigin,
}

fn pattern(prefix: &str, min_digits: u8, kind: IdKind, origin: PatternOrigin) -> IdPattern {
    IdPattern {
        prefix: prefix.into(),
        min_digits,
        kind,
        origin,
    }
}

pub fn default_patterns() -> Vec<IdPattern> {
    use IdKind::*;
    use PatternOrigin::*;
    vec![
        pattern("REQ-", 3, Requirement, Native),
        pattern("AC-", 3, Acceptance, Native),
        pattern("FR-", 3, Requirement, Convention),
        pattern("SC-", 3, Acceptance, Convention),
        pattern("T", 3, Task, Convention),
    ]
}

/// Checks caller patterns (or returns the defaults for `None`) and sets
/// each origin from the defaults.
pub fn validate_patterns(input: Option<Vec<IdPattern>>) -> Result<Vec<IdPattern>, AppError> {
    let defaults = default_patterns();
    let Some(list) = input else {
        return Ok(defaults);
    };
    if list.is_empty() || list.len() > MAX_PATTERNS {
        return Err(AppError::InvalidInput(format!(
            "Give 1-{MAX_PATTERNS} id patterns"
        )));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for mut p in list {
        let ok_prefix = !p.prefix.is_empty()
            && p.prefix.len() <= 10
            && p.prefix.starts_with(|c: char| c.is_ascii_alphabetic())
            && p.prefix
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            && !p.prefix.ends_with(|c: char| c.is_ascii_digit());
        if !ok_prefix || !(1..=9).contains(&p.min_digits) {
            return Err(AppError::InvalidInput(format!(
                "Invalid id pattern: {}",
                p.prefix.chars().take(20).collect::<String>()
            )));
        }
        if !seen.insert(p.prefix.clone()) {
            return Err(AppError::InvalidInput(format!(
                "Duplicate id pattern: {}",
                p.prefix
            )));
        }
        p.origin = defaults
            .iter()
            .find(|d| d.prefix == p.prefix && d.min_digits == p.min_digits && d.kind == p.kind)
            .map(|d| d.origin)
            .unwrap_or(PatternOrigin::Custom);
        out.push(p);
    }
    Ok(out)
}

/// One id occurrence. The id is kept verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdMatch {
    pub pattern: usize,
    pub id: String,
    /// 1-based.
    pub line: u32,
    pub text: String,
}

fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Every id in `text` matching one of `patterns`. Lines that match nothing
/// are left alone (they stay in the raw Markdown).
pub fn extract_ids(text: &str, patterns: &[IdPattern]) -> Vec<IdMatch> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let bytes = line.as_bytes();
        let mut found: Vec<(usize, usize, String)> = Vec::new();
        for (pi, p) in patterns.iter().enumerate() {
            let pre = p.prefix.as_bytes();
            let mut i = 0;
            while i + pre.len() <= bytes.len() {
                if &bytes[i..i + pre.len()] == pre && (i == 0 || !is_word(bytes[i - 1])) {
                    let start = i + pre.len();
                    let mut j = start;
                    while j < bytes.len() && bytes[j].is_ascii_digit() {
                        j += 1;
                    }
                    let boundary = j == bytes.len() || !is_word(bytes[j]);
                    if j - start >= p.min_digits as usize && boundary {
                        // ASCII-only span, so the slice is on char boundaries.
                        found.push((i, pi, line[i..j].to_string()));
                        i = j;
                        continue;
                    }
                }
                i += 1;
            }
        }
        found.sort_by_key(|(pos, _, _)| *pos);
        let trimmed: String = line.trim().chars().take(MAX_ID_TEXT_CHARS).collect();
        for (_, pi, id) in found {
            out.push(IdMatch {
                pattern: pi,
                id,
                line: n as u32 + 1,
                text: trimmed.clone(),
            });
        }
    }
    out
}

/// Title (first `# ` heading) and indexed ids of a feature's `spec.md`.
/// The first occurrence of an id defines it; later ones are references.
pub fn parse_imported(spec_md: &str, patterns: &[IdPattern]) -> ParsedSpec {
    let title = spec_md
        .lines()
        .find_map(|l| l.strip_prefix("# "))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let mut parsed = ParsedSpec {
        title,
        ..Default::default()
    };
    let mut seen = HashSet::new();
    for m in extract_ids(spec_md, patterns) {
        if !seen.insert(m.id.clone()) {
            continue;
        }
        match patterns[m.pattern].kind {
            IdKind::Requirement => parsed.requirements.push(Requirement {
                key: m.id,
                text: m.text,
                line: m.line,
            }),
            IdKind::Acceptance => parsed.acceptance.push(AcceptanceCriterion {
                key: m.id,
                requirement_key: None,
                text: m.text,
                mandatory: true,
                line: m.line,
            }),
            IdKind::Task => {}
        }
    }
    parsed
}

// ---------------------------------------------------------------------------
// Filesystem (read-only, no symlinks)

enum Entry {
    Missing,
    Dir,
    File(u64),
    Symlink,
    Other,
}

fn entry(path: &Path) -> Result<Entry, AppError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Ok(Entry::Symlink),
        Ok(m) if m.is_dir() => Ok(Entry::Dir),
        Ok(m) if m.is_file() => Ok(Entry::File(m.len())),
        Ok(_) => Ok(Entry::Other),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Entry::Missing),
        Err(e) => Err(AppError::Io(e.to_string())),
    }
}

struct Scan<'a> {
    root: &'a Path,
    symlinks: Vec<String>,
}

impl Scan<'_> {
    /// `rel` (fixed or validated `/`-separated names) as a real folder.
    fn dir(&mut self, rel: &str) -> Result<Option<PathBuf>, AppError> {
        let path = self.root.join(rel);
        match entry(&path)? {
            Entry::Dir => Ok(Some(path)),
            Entry::Symlink => {
                self.symlinks.push(rel.to_string());
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    /// A known file: stat, and read + hash when it is a bounded regular file.
    fn file(
        &mut self,
        dir: &Path,
        rel_dir: &str,
        name: &str,
    ) -> Result<Option<(SpeckitFile, Option<files::FileRead>)>, AppError> {
        let (sub, leaf) = match name.rsplit_once('/') {
            Some((s, l)) => (Some(s), l),
            None => (None, name),
        };
        let mut parent = dir.to_path_buf();
        if let Some(s) = sub {
            let rel = format!("{rel_dir}/{s}");
            match self.dir(&rel)? {
                Some(p) => parent = p,
                None => return Ok(None),
            }
        }
        let rel_path = format!("{rel_dir}/{name}");
        let mk = |size, sha256, status| SpeckitFile {
            name: name.to_string(),
            rel_path: rel_path.clone(),
            size_bytes: size,
            sha256,
            status,
        };
        match entry(&parent.join(leaf))? {
            Entry::Missing => Ok(None),
            Entry::Symlink => {
                self.symlinks.push(rel_path.clone());
                Ok(Some((mk(0, None, FileStatus::Symlink), None)))
            }
            Entry::Dir | Entry::Other => Ok(Some((mk(0, None, FileStatus::NotAFile), None))),
            Entry::File(size) if size > MAX_FILE_BYTES => {
                Ok(Some((mk(size, None, FileStatus::TooLarge), None)))
            }
            Entry::File(_) => match files::read_file(&parent, leaf, MAX_FILE_BYTES) {
                Ok(Some(read)) => Ok(Some((
                    mk(read.size, Some(read.hash.clone()), FileStatus::Ok),
                    Some(read),
                ))),
                Ok(None) => Ok(None),
                Err(AppError::FileTooLarge { actual_bytes, .. }) => {
                    Ok(Some((mk(actual_bytes, None, FileStatus::TooLarge), None)))
                }
                Err(AppError::PathEscape(_)) => {
                    self.symlinks.push(rel_path.clone());
                    Ok(Some((mk(0, None, FileStatus::Symlink), None)))
                }
                Err(e) => Err(e),
            },
        }
    }

    /// Sorted entry names of a real folder (bounded), symlinks reported.
    fn names(
        &mut self,
        dir: &Path,
        rel: &str,
        max: usize,
    ) -> Result<(Vec<(String, Entry)>, bool), AppError> {
        let mut out = Vec::new();
        let rd = fs::read_dir(dir).map_err(|e| AppError::Io(e.to_string()))?;
        let mut all = Vec::new();
        for e in rd.take(10_000) {
            let e = e.map_err(|e| AppError::Io(e.to_string()))?;
            if let Some(n) = e.file_name().to_str() {
                all.push(n.to_string());
            }
        }
        all.sort();
        let truncated = all.len() > max;
        for n in all.into_iter() {
            let kind = entry(&dir.join(&n))?;
            if matches!(kind, Entry::Symlink) {
                self.symlinks.push(format!("{rel}/{n}"));
                continue;
            }
            if out.len() < max {
                out.push((n, kind));
            }
        }
        Ok((out, truncated))
    }
}

fn truncate(s: &str, max: usize) -> String {
    let t: String = s.chars().filter(|c| !c.is_control()).take(max).collect();
    if s.chars().count() > max {
        format!("{t}…")
    } else {
        t
    }
}

fn top_keys(v: &serde_json::Value) -> Vec<String> {
    v.as_object()
        .map(|o| {
            o.keys()
                .take(MAX_JSON_KEYS)
                .map(|k| truncate(k, 100))
                .collect()
        })
        .unwrap_or_default()
}

fn read_json(
    scan: &mut Scan<'_>,
    dir: &Path,
    name: &str,
    diags: &mut Vec<Diagnostic>,
) -> Result<Option<(u64, Option<serde_json::Value>)>, AppError> {
    let Some((info, read)) = scan.file(dir, SPECIFY_DIR, name)? else {
        return Ok(None);
    };
    let Some(read) = read else {
        diags.push(diag(
            Severity::Warning,
            "json_unreadable",
            format!(".specify/{name} is not a readable file within {MAX_FILE_BYTES} bytes"),
        ));
        return Ok(Some((info.size_bytes, None)));
    };
    match serde_json::from_slice::<serde_json::Value>(&read.bytes) {
        Ok(v) if v.is_object() => Ok(Some((read.size, Some(v)))),
        Ok(_) => {
            diags.push(diag(
                Severity::Warning,
                "json_not_object",
                format!(".specify/{name} is not a JSON object"),
            ));
            Ok(Some((read.size, None)))
        }
        Err(e) => {
            diags.push(diag(
                Severity::Warning,
                "json_invalid",
                format!(
                    ".specify/{name} is not valid JSON: {}",
                    truncate(&e.to_string(), 200)
                ),
            ));
            Ok(Some((read.size, None)))
        }
    }
}

/// Where the recorded feature folder points, relative to `root`, if it is
/// a folder inside the repository. It is resolved only to be reported.
fn resolve_feature_dir(root: &Path, value: &str) -> Option<String> {
    if value.trim().is_empty() || value.contains('\0') {
        return None;
    }
    let candidate = Path::new(value);
    // Relative paths without `..` only; checked before touching the disk.
    if candidate.is_absolute()
        || value.starts_with(['/', '\\'])
        || candidate.components().any(|c| {
            !matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return None;
    }
    let canonical = fs::canonicalize(root.join(candidate)).ok()?;
    if !canonical.starts_with(root) || !canonical.is_dir() {
        return None;
    }
    let rel = canonical.strip_prefix(root).ok()?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Some(parts.join("/"))
}

fn feature_json(
    root: &Path,
    size: u64,
    value: Option<serde_json::Value>,
    diags: &mut Vec<Diagnostic>,
) -> FeatureJsonInfo {
    let mut info = FeatureJsonInfo {
        size_bytes: size,
        valid: value.is_some(),
        feature_directory: None,
        resolved_rel_dir: None,
        feature_directory_valid: false,
        unknown_fields: Vec::new(),
    };
    let Some(serde_json::Value::Object(map)) = value else {
        return info;
    };
    for (k, v) in map.iter().take(MAX_JSON_KEYS) {
        if k == FEATURE_DIR_KEY {
            if let Some(s) = v.as_str() {
                info.feature_directory = Some(truncate(s, 500));
                info.resolved_rel_dir = resolve_feature_dir(root, s);
                info.feature_directory_valid = info.resolved_rel_dir.is_some();
                if !info.feature_directory_valid {
                    diags.push(diag(
                        Severity::Warning,
                        "feature_dir_invalid",
                        format!(
                            "feature.json names {} which is not a folder inside the repository; it is not followed",
                            truncate(s, 200)
                        ),
                    ));
                }
                continue;
            }
        }
        info.unknown_fields.push(RawField {
            key: truncate(k, 100),
            raw: truncate(&v.to_string(), MAX_RAW_CHARS),
        });
    }
    if info.feature_directory.is_none() {
        diags.push(diag(
            Severity::Info,
            "feature_dir_unknown",
            format!("feature.json has no \"{FEATURE_DIR_KEY}\" string; its fields are shown as raw text"),
        ));
    }
    info
}

fn scan_feature(scan: &mut Scan<'_>, dir: &Path, name: &str) -> Result<SpeckitFeature, AppError> {
    let rel_dir = format!("{SPECS_DIR}/{name}");
    let mut files_out = Vec::new();
    let mut diagnostics = Vec::new();
    for f in FEATURE_FILES {
        if let Some((info, _)) = scan.file(dir, &rel_dir, f)? {
            match info.status {
                FileStatus::Ok => {}
                FileStatus::TooLarge => diagnostics.push(diag(
                    Severity::Warning,
                    "file_too_large",
                    format!("{f} is larger than {MAX_FILE_BYTES} bytes and is not read"),
                )),
                FileStatus::Symlink => diagnostics.push(diag(
                    Severity::Warning,
                    "symlink_skipped",
                    format!("{f} is a symlink and is not followed"),
                )),
                FileStatus::NotAFile => diagnostics.push(diag(
                    Severity::Warning,
                    "not_a_file",
                    format!("{f} is not a regular file"),
                )),
            }
            files_out.push(info);
        }
    }
    let known: HashSet<&str> = ["spec.md", "plan.md", "tasks.md", "checklists"].into();
    let mut other = Vec::new();
    let (entries, truncated) = scan.names(dir, &rel_dir, MAX_OTHER_FILES)?;
    for (n, kind) in entries {
        if !known.contains(n.as_str()) {
            other.push(if matches!(kind, Entry::Dir) {
                format!("{n}/")
            } else {
                n
            });
        }
    }
    if let Some(cl) = scan.dir(&format!("{rel_dir}/checklists"))? {
        let (entries, _) = scan.names(&cl, &format!("{rel_dir}/checklists"), MAX_OTHER_FILES)?;
        for (n, _) in entries {
            if n != "requirements.md" && other.len() < MAX_OTHER_FILES {
                other.push(format!("checklists/{n}"));
            }
        }
    }
    if truncated {
        diagnostics.push(diag(
            Severity::Info,
            "other_files_truncated",
            format!("Only the first {MAX_OTHER_FILES} other entries are listed"),
        ));
    }
    let ok = |n: &str| {
        files_out
            .iter()
            .any(|f| f.name == n && f.status == FileStatus::Ok)
    };
    let verdict = if ok("spec.md") {
        LayoutVerdict::Supported
    } else if FEATURE_FILES.iter().any(|n| ok(n)) {
        diagnostics.push(diag(
            Severity::Warning,
            "spec_missing",
            "spec.md is missing or unreadable, so this feature cannot be imported".into(),
        ));
        LayoutVerdict::Partial
    } else {
        LayoutVerdict::Unsupported
    };
    Ok(SpeckitFeature {
        name: name.to_string(),
        rel_dir,
        verdict,
        files: files_out,
        other_files: other,
        active: false,
        diagnostics,
    })
}

fn valid_feature_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 200
        && !n.starts_with('.')
        && !n.contains(['/', '\\', '\0'])
        && !n.chars().any(char::is_control)
}

fn slugs(scan: &mut Scan<'_>, rel: &str) -> Result<Vec<String>, AppError> {
    let Some(dir) = scan.dir(rel)? else {
        return Ok(Vec::new());
    };
    let (entries, _) = scan.names(&dir, rel, MAX_SLUGS)?;
    Ok(entries
        .into_iter()
        .filter(|(_, k)| matches!(k, Entry::Dir))
        .map(|(n, _)| truncate(&n, 100))
        .collect())
}

/// Discovery of one canonical repository root. `cli` is the already
/// detected CLI status (see [`detect_cli`]).
pub fn discover_root(
    root: &Path,
    repo_id: &str,
    cli: SpeckitCli,
) -> Result<SpeckitDiscovery, AppError> {
    let mut scan = Scan {
        root,
        symlinks: Vec::new(),
    };
    let mut diagnostics = Vec::new();
    let specify = scan.dir(SPECIFY_DIR)?;
    let mut out = SpeckitDiscovery {
        repo_id: repo_id.to_string(),
        specify_dir: specify.is_some(),
        scripts_dir: false,
        templates_dir: false,
        constitution: None,
        feature_json: None,
        integration_json: None,
        bugs: Vec::new(),
        assessments: Vec::new(),
        specs_dir: false,
        features: Vec::new(),
        skipped_symlinks: Vec::new(),
        truncated: false,
        cli,
        verdict: LayoutVerdict::Unsupported,
        diagnostics: Vec::new(),
    };
    let mut invalid_config = false;
    if let Some(sd) = &specify {
        out.scripts_dir = scan.dir(".specify/scripts")?.is_some();
        out.templates_dir = scan.dir(".specify/templates")?.is_some();
        if let Some(mem) = scan.dir(".specify/memory")? {
            if let Some((info, _)) = scan.file(&mem, ".specify/memory", "constitution.md")? {
                out.constitution = Some(ConstitutionInfo {
                    size_bytes: info.size_bytes,
                    sha256: info.sha256,
                    status: info.status,
                });
            }
        }
        if out.constitution.is_none() {
            diagnostics.push(diag(
                Severity::Info,
                "constitution_missing",
                ".specify/memory/constitution.md was not found".into(),
            ));
        }
        match read_json(&mut scan, sd, "feature.json", &mut diagnostics)? {
            Some((size, v)) => {
                invalid_config |= v.is_none();
                let fj = feature_json(root, size, v, &mut diagnostics);
                invalid_config |= fj.feature_directory.is_some() && !fj.feature_directory_valid;
                out.feature_json = Some(fj);
            }
            None => diagnostics.push(diag(
                Severity::Info,
                "feature_json_missing",
                ".specify/feature.json was not found; no active feature is recorded".into(),
            )),
        }
        if let Some((size, v)) = read_json(&mut scan, sd, "integration.json", &mut diagnostics)? {
            out.integration_json = Some(JsonFileInfo {
                size_bytes: size,
                valid: v.is_some(),
                top_level_keys: v.as_ref().map(top_keys).unwrap_or_default(),
            });
        }
        out.bugs = slugs(&mut scan, ".specify/bugs")?;
        out.assessments = slugs(&mut scan, ".specify/assessments")?;
    } else if scan.symlinks.iter().any(|s| s == SPECIFY_DIR) {
        diagnostics.push(diag(
            Severity::Warning,
            "specify_symlink",
            ".specify is a symlink and is not followed".into(),
        ));
    }

    if let Some(specs) = scan.dir(SPECS_DIR)? {
        out.specs_dir = true;
        let (entries, _) = scan.names(&specs, SPECS_DIR, usize::MAX)?;
        let dirs: Vec<String> = entries
            .into_iter()
            .filter(|(n, k)| matches!(k, Entry::Dir) && valid_feature_name(n))
            .map(|(n, _)| n)
            .collect();
        out.truncated = dirs.len() > MAX_FEATURE_DIRS;
        if out.truncated {
            diagnostics.push(diag(
                Severity::Warning,
                "features_truncated",
                format!(
                    "Only the first {MAX_FEATURE_DIRS} of {} feature folders are shown",
                    dirs.len()
                ),
            ));
        }
        for n in dirs.into_iter().take(MAX_FEATURE_DIRS) {
            let dir = specs.join(&n);
            out.features.push(scan_feature(&mut scan, &dir, &n)?);
        }
    } else if scan.symlinks.iter().any(|s| s == SPECS_DIR) {
        diagnostics.push(diag(
            Severity::Warning,
            "specs_symlink",
            "specs is a symlink and is not followed".into(),
        ));
    }
    if let Some(active) = out
        .feature_json
        .as_ref()
        .and_then(|f| f.resolved_rel_dir.clone())
    {
        for f in &mut out.features {
            f.active = f.rel_dir == active;
        }
    }
    for s in &scan.symlinks {
        if s != SPECIFY_DIR
            && s != SPECS_DIR
            && s.starts_with(&format!("{SPECS_DIR}/"))
            && s.matches('/').count() == 1
        {
            diagnostics.push(diag(
                Severity::Warning,
                "symlink_skipped",
                format!("{s} is a symlink and is not followed"),
            ));
        }
    }
    let supported = out
        .features
        .iter()
        .any(|f| f.verdict == LayoutVerdict::Supported);
    out.verdict = if !out.specify_dir && out.features.is_empty() {
        LayoutVerdict::Unsupported
    } else if supported && out.specify_dir && !invalid_config {
        LayoutVerdict::Supported
    } else {
        LayoutVerdict::Partial
    };
    if out.specify_dir && out.features.is_empty() {
        diagnostics.push(diag(
            Severity::Info,
            "no_features",
            "No feature folders were found under specs/".into(),
        ));
    }
    if !out.specify_dir && !out.features.is_empty() {
        diagnostics.push(diag(
            Severity::Info,
            "specify_missing",
            "specs/ has feature folders but .specify/ was not found".into(),
        ));
    }
    out.skipped_symlinks = scan.symlinks;
    out.diagnostics = diagnostics;
    Ok(out)
}

// ---------------------------------------------------------------------------
// CLI detection

/// Runs `<bin> --version` (argument array, no shell, stdin closed) with a
/// timeout and returns its bounded raw output. `None` = not installed. No
/// other `specify` subcommand is ever run.
pub fn detect_cli(bin: Option<PathBuf>, timeout: Duration) -> SpeckitCli {
    let Some(bin) = bin else {
        return SpeckitCli {
            status: CliStatus::NotInstalled,
            output: None,
        };
    };
    let mut cmd = Command::new(&bin);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Own process group, so a timeout kills anything it started too.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let child = cmd.spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => {
            return SpeckitCli {
                status: CliStatus::Failed,
                output: Some(truncate(&e.to_string(), 200)),
            }
        }
    };
    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.take(MAX_CLI_OUTPUT as u64).read_to_end(&mut buf);
            let _ = tx.send(buf);
        });
    }
    drop(tx);
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if Instant::now() >= deadline => break None,
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break None,
        }
    };
    if status.is_none() {
        crate::platform::terminate_process_group(child.id(), true);
        let _ = child.kill();
        let _ = child.wait();
    }
    let mut bytes = Vec::new();
    for _ in 0..2 {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(b) => bytes.extend(b),
            Err(_) => break,
        }
    }
    bytes.truncate(MAX_CLI_OUTPUT);
    let text: String = String::from_utf8_lossy(&bytes)
        .chars()
        .filter(|c| !c.is_control() || *c == '\n')
        .collect();
    let text = text.trim().to_string();
    SpeckitCli {
        status: match status {
            None => CliStatus::Timeout,
            Some(st) if st.success() => CliStatus::Ok,
            Some(_) => CliStatus::Failed,
        },
        output: (!text.is_empty()).then_some(text),
    }
}

// ---------------------------------------------------------------------------
// Service entry points

pub fn discover(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
) -> Result<SpeckitDiscovery, AppError> {
    let home = resolve_home(storage, workspace_id, repo_id)?;
    let cli = detect_cli(crate::platform::resolve_specify_binary(), CLI_TIMEOUT);
    discover_root(&home.root, repo_id, cli)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PatternCount {
    pub prefix: String,
    pub kind: IdKind,
    pub origin: PatternOrigin,
    /// Distinct ids found (`spec.md` for requirement / acceptance kinds,
    /// `tasks.md` for tasks).
    pub count: u32,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HashConflict {
    pub rel_path: String,
    pub indexed_hash: String,
    /// `None` when the file is gone.
    pub current_hash: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImportStatus {
    New,
    Unchanged,
    Changed,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FeaturePreview {
    pub rel_dir: String,
    pub title: String,
    pub importable: bool,
    pub status: ImportStatus,
    pub existing_spec_id: Option<String>,
    pub counts: Vec<PatternCount>,
    /// Files that would be bound, with the hashes to pass to import.
    pub files: Vec<SpeckitFile>,
    /// Existing bindings whose hash differs (they would be replaced).
    pub conflicts: Vec<HashConflict>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
    pub features: Vec<FeaturePreview>,
    pub patterns: Vec<IdPattern>,
    /// Pass back to import with the same patterns.
    pub patterns_digest: String,
}

/// SHA-256 of the validated patterns (prefix, digits, kind, origin).
pub fn patterns_digest(patterns: &[IdPattern]) -> String {
    let json = serde_json::to_string(patterns).unwrap_or_default();
    files::sha256_hex(json.as_bytes())
}

/// Validated `specs/<name>` list.
fn check_dirs(dirs: &[String]) -> Result<Vec<(String, String)>, AppError> {
    if dirs.is_empty() || dirs.len() > MAX_FEATURE_DIRS {
        return Err(AppError::InvalidInput(format!(
            "Choose 1-{MAX_FEATURE_DIRS} feature folders"
        )));
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for d in dirs {
        let name = d
            .strip_prefix(&format!("{SPECS_DIR}/"))
            .filter(|n| valid_feature_name(n) && *n != "..")
            .ok_or_else(|| {
                AppError::InvalidPath(format!(
                    "Not a Spec Kit feature folder: {}",
                    truncate(d, 200)
                ))
            })?;
        if seen.insert(d.clone()) {
            out.push((d.clone(), name.to_string()));
        }
    }
    Ok(out)
}

/// One feature folder as read for preview / import.
struct FeatureRead {
    rel_dir: String,
    name: String,
    files: Vec<SpeckitFile>,
    index_files: Vec<SpeckitIndexFile>,
    /// Text (lossy) and UTF-8 validity of each readable known file.
    texts: BTreeMap<&'static str, (String, bool)>,
    diagnostics: Vec<Diagnostic>,
}

impl FeatureRead {
    fn text(&self, name: &str) -> Option<&str> {
        self.texts.get(name).map(|(t, _)| t.as_str())
    }

    fn hash(&self, name: &str) -> Option<&str> {
        let rel = format!("{}/{name}", self.rel_dir);
        self.index_files
            .iter()
            .find(|f| f.rel_path == rel)
            .map(|f| f.hash.as_str())
    }
}

fn read_feature(root: &Path, rel_dir: &str, name: &str) -> Result<FeatureRead, AppError> {
    let mut scan = Scan {
        root,
        symlinks: Vec::new(),
    };
    let mut out = FeatureRead {
        rel_dir: rel_dir.to_string(),
        name: name.to_string(),
        files: Vec::new(),
        index_files: Vec::new(),
        texts: BTreeMap::new(),
        diagnostics: Vec::new(),
    };
    if scan.dir(SPECS_DIR)?.is_none() {
        return Err(AppError::NotFound(format!(
            "{SPECS_DIR}/ (or it is a symlink)"
        )));
    }
    let Some(dir) = scan.dir(rel_dir)? else {
        return Err(AppError::NotFound(format!(
            "{rel_dir} (or it is a symlink)"
        )));
    };
    // Re-canonicalize right before reading: it must still be this folder.
    let canonical = fs::canonicalize(&dir).map_err(|e| AppError::Io(e.to_string()))?;
    if canonical != dir || !canonical.starts_with(root) {
        return Err(AppError::PathEscape(format!(
            "{rel_dir} does not resolve inside the repository"
        )));
    }
    let dir = canonical;
    for f in FEATURE_FILES {
        let Some((info, read)) = scan.file(&dir, rel_dir, f)? else {
            continue;
        };
        if let Some(read) = read {
            let utf8 = std::str::from_utf8(&read.bytes).is_ok();
            let text = String::from_utf8_lossy(&read.bytes).into_owned();
            out.texts.insert(f, (text, utf8));
            out.index_files.push(SpeckitIndexFile {
                rel_path: info.rel_path.clone(),
                hash: read.hash,
                size: read.size,
                modified_ms: read.modified_ms,
            });
        } else {
            out.diagnostics.push(diag(
                Severity::Warning,
                "file_skipped",
                format!("{f} is not read ({:?})", info.status).to_lowercase(),
            ));
        }
        out.files.push(info);
    }
    Ok(out)
}

fn preview_one(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    read: &FeatureRead,
    patterns: &[IdPattern],
) -> Result<(FeaturePreview, ParsedSpec), AppError> {
    let mut diagnostics = read.diagnostics.clone();
    let parsed = read
        .text("spec.md")
        .map(|t| parse_imported(t, patterns))
        .unwrap_or_default();
    let mut counts = Vec::new();
    let spec_ids: Vec<IdMatch> = read
        .text("spec.md")
        .map(|t| extract_ids(t, patterns))
        .unwrap_or_default();
    let task_ids: Vec<IdMatch> = read
        .text("tasks.md")
        .map(|t| extract_ids(t, patterns))
        .unwrap_or_default();
    for (i, p) in patterns.iter().enumerate() {
        let source = if p.kind == IdKind::Task {
            &task_ids
        } else {
            &spec_ids
        };
        let distinct: HashSet<&str> = source
            .iter()
            .filter(|m| m.pattern == i)
            .map(|m| m.id.as_str())
            .collect();
        let count = distinct.len() as u32;
        if count > 0 && p.origin == PatternOrigin::Convention {
            diagnostics.push(diag(
                Severity::Info,
                "unverified_convention",
                format!("{}… ids: {UNVERIFIED}", p.prefix),
            ));
        }
        counts.push(PatternCount {
            prefix: p.prefix.clone(),
            kind: p.kind,
            origin: p.origin,
            count,
        });
    }
    if read.texts.get("spec.md").is_some_and(|(_, utf8)| !utf8) {
        diagnostics.push(diag(
            Severity::Warning,
            "invalid_utf8",
            "spec.md is not valid UTF-8; invalid bytes are shown as replacement characters".into(),
        ));
    }
    let importable = read.texts.contains_key("spec.md");
    if !importable {
        diagnostics.push(diag(
            Severity::Warning,
            "spec_missing",
            "spec.md is missing or unreadable, so this feature cannot be imported".into(),
        ));
    }
    let (existing, bindings) = storage.speckit_bindings(workspace_id, repo_id, &read.rel_dir)?;
    if existing
        .as_ref()
        .is_some_and(|(_, k)| *k != SpecSourceKind::Speckit)
    {
        return Err(AppError::Conflict(format!(
            "{} is already indexed as a native specification",
            read.rel_dir
        )));
    }
    let current: HashMap<&str, &str> = read
        .index_files
        .iter()
        .map(|f| (f.rel_path.as_str(), f.hash.as_str()))
        .collect();
    let mut conflicts = Vec::new();
    for b in &bindings {
        let now = current.get(b.rel_path.as_str()).copied();
        if now != Some(b.hash.as_str()) {
            conflicts.push(HashConflict {
                rel_path: b.rel_path.clone(),
                indexed_hash: b.hash.clone(),
                current_hash: now.map(str::to_string),
            });
        }
    }
    let bound: HashSet<&str> = bindings.iter().map(|b| b.rel_path.as_str()).collect();
    let added = read
        .index_files
        .iter()
        .any(|f| !bound.contains(f.rel_path.as_str()));
    let status = match &existing {
        None => ImportStatus::New,
        Some(_)
            if conflicts.is_empty()
                && !added
                && bindings
                    .iter()
                    .all(|b| b.parser_version == super::parser::PARSER_VERSION) =>
        {
            ImportStatus::Unchanged
        }
        Some(_) => ImportStatus::Changed,
    };
    let title = parsed.title.clone().unwrap_or_else(|| read.name.clone());
    Ok((
        FeaturePreview {
            rel_dir: read.rel_dir.clone(),
            title: crate::storage::index_title(&title),
            importable,
            status,
            existing_spec_id: existing.map(|(id, _)| id),
            counts,
            files: read.files.clone(),
            conflicts,
            diagnostics,
        },
        parsed,
    ))
}

pub fn import_preview(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    feature_dirs: &[String],
    patterns: Option<Vec<IdPattern>>,
) -> Result<ImportPreview, AppError> {
    let patterns = validate_patterns(patterns)?;
    let dirs = check_dirs(feature_dirs)?;
    let home = resolve_home(storage, workspace_id, repo_id)?;
    let mut features = Vec::new();
    for (rel, name) in dirs {
        let read = read_feature(&home.root, &rel, &name)?;
        features.push(preview_one(storage, workspace_id, repo_id, &read, &patterns)?.0);
    }
    Ok(ImportPreview {
        features,
        patterns_digest: patterns_digest(&patterns),
        patterns,
    })
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImportedFeature {
    pub rel_dir: String,
    pub spec_id: String,
    /// `false` when the hashes were unchanged (no-op).
    pub changed: bool,
}

/// Indexes the chosen features in place. Refuses (Conflict) when any file's
/// hash differs from `expected_hashes` (relative path -> hash from the
/// preview), before anything is written. Writes nothing in the repository.
pub fn import(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    feature_dirs: &[String],
    expected_hashes: &BTreeMap<String, String>,
    patterns: Option<Vec<IdPattern>>,
    expected_patterns_digest: &str,
) -> Result<Vec<ImportedFeature>, AppError> {
    let patterns = validate_patterns(patterns)?;
    if patterns_digest(&patterns) != expected_patterns_digest {
        return Err(AppError::Conflict(
            "The id patterns differ from the preview; preview again before importing".into(),
        ));
    }
    let dirs = check_dirs(feature_dirs)?;
    let home = resolve_home(storage, workspace_id, repo_id)?;
    let mut reads = Vec::new();
    for (rel, name) in dirs {
        let read = read_feature(&home.root, &rel, &name)?;
        if !read.texts.contains_key("spec.md") {
            return Err(AppError::InvalidInput(format!(
                "{rel} has no readable spec.md and cannot be imported"
            )));
        }
        let prefix = format!("{rel}/");
        let expected: BTreeMap<&str, &str> = expected_hashes
            .iter()
            .filter(|(k, _)| k.starts_with(&prefix))
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let current: BTreeMap<&str, &str> = read
            .index_files
            .iter()
            .map(|f| (f.rel_path.as_str(), f.hash.as_str()))
            .collect();
        if expected != current {
            return Err(AppError::Conflict(format!(
                "Files in {rel} changed since the preview; preview again before importing"
            )));
        }
        reads.push(read);
    }
    let mut out = Vec::new();
    for read in &reads {
        let (_, parsed) = preview_one(storage, workspace_id, repo_id, read, &patterns)?;
        let spec_hash = read.hash("spec.md").unwrap_or_default();
        let title = parsed.title.clone().unwrap_or_else(|| read.name.clone());
        let (spec_id, changed) = storage.index_speckit(&SpeckitIndexInput {
            workspace_id,
            repo_id,
            rel_dir: &read.rel_dir,
            spec_key: &read.name,
            title: &title,
            spec_hash,
            files: &read.index_files,
            parsed: &parsed,
        })?;
        out.push(ImportedFeature {
            rel_dir: read.rel_dir.clone(),
            spec_id,
            changed,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeckitFileState {
    pub rel_path: String,
    pub current_hash: Option<String>,
    pub indexed_hash: Option<String>,
}

/// Source details of an imported spec, rechecked on every get.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpeckitSpecInfo {
    /// Some file differs from what was imported: re-import to refresh.
    pub changed_on_disk: bool,
    pub files: Vec<SpeckitFileState>,
}

/// Hashes of an imported feature's spec.md and plan.md as on disk now
/// (read-only; `None` = missing). Errors when the folder cannot be read.
pub(crate) fn disk_hashes(
    storage: &StorageService,
    workspace_id: &str,
    summary: &SpecSummary,
) -> Result<(Option<String>, Option<String>), AppError> {
    let home = resolve_home(storage, workspace_id, &summary.home_repo_id)?;
    let name = summary
        .rel_dir
        .strip_prefix(&format!("{SPECS_DIR}/"))
        .filter(|n| valid_feature_name(n))
        .ok_or_else(|| AppError::PathEscape(format!("Not a feature folder: {}", summary.rel_dir)))?
        .to_string();
    let read = read_feature(&home.root, &summary.rel_dir, &name)?;
    let hash = |file: &str| {
        let rel = format!("{}/{file}", summary.rel_dir);
        read.index_files
            .iter()
            .find(|f| f.rel_path == rel)
            .map(|f| f.hash.clone())
    };
    Ok((hash("spec.md"), hash("plan.md")))
}

/// Detail of an imported spec: raw Markdown read fresh, the indexed ids,
/// and a hash recheck. Read-only (no transitions offered).
pub(crate) fn get_imported(
    storage: &StorageService,
    workspace_id: &str,
    summary: SpecSummary,
) -> Result<SpecDetail, AppError> {
    let mut diagnostics = Vec::new();
    let mut contents = Vec::new();
    let mut home_name = None;
    let (_, bindings) =
        storage.speckit_bindings(workspace_id, &summary.home_repo_id, &summary.rel_dir)?;
    let mut current: HashMap<String, String> = HashMap::new();
    let mut readable = false;
    match resolve_home(storage, workspace_id, &summary.home_repo_id) {
        Err(e) => diagnostics.push(diag(
            Severity::Warning,
            "repository_unavailable",
            format!("The home repository is unavailable: {e}"),
        )),
        Ok(home) => {
            home_name = Some(home.name.clone());
            let name = summary
                .rel_dir
                .strip_prefix(&format!("{SPECS_DIR}/"))
                .filter(|n| valid_feature_name(n))
                .ok_or_else(|| {
                    AppError::PathEscape(format!("Not a feature folder: {}", summary.rel_dir))
                })?
                .to_string();
            match read_feature(&home.root, &summary.rel_dir, &name) {
                Err(AppError::NotFound(_)) => diagnostics.push(diag(
                    Severity::Warning,
                    "folder_missing",
                    format!("{} was not found in the repository", summary.rel_dir),
                )),
                Err(e) => return Err(e),
                Ok(read) => {
                    readable = true;
                    diagnostics.extend(read.diagnostics.clone());
                    for f in &read.index_files {
                        current.insert(f.rel_path.clone(), f.hash.clone());
                    }
                    for kind in [SpecFileKind::Spec, SpecFileKind::Plan, SpecFileKind::Tasks] {
                        let rel = format!("{}/{}", summary.rel_dir, kind.as_str());
                        let (Some((content, utf8)), Some(f)) = (
                            read.texts.get(kind.as_str()),
                            read.index_files.iter().find(|f| f.rel_path == rel),
                        ) else {
                            continue;
                        };
                        contents.push(SpecFileContent {
                            file: kind,
                            content: content.clone(),
                            hash: f.hash.clone(),
                            size_bytes: f.size,
                            utf8: *utf8,
                        });
                    }
                }
            }
        }
    }
    let mut paths: Vec<String> = bindings.iter().map(|b| b.rel_path.clone()).collect();
    for p in current.keys() {
        if !paths.contains(p) {
            paths.push(p.clone());
        }
    }
    paths.sort();
    let states: Vec<SpeckitFileState> = paths
        .into_iter()
        .map(|p| SpeckitFileState {
            current_hash: current.get(&p).cloned(),
            indexed_hash: bindings
                .iter()
                .find(|b| b.rel_path == p)
                .map(|b| b.hash.clone()),
            rel_path: p,
        })
        .collect();
    // On-disk edits supersede approvals bound to other hashes (SC-06).
    let summary = if readable {
        let h = |file: &str| current.get(&format!("{}/{file}", summary.rel_dir)).cloned();
        storage.reconcile_spec_artifacts(
            &summary.id,
            h("spec.md").as_deref(),
            h("plan.md").as_deref(),
        )?;
        storage.spec_summary(workspace_id, &summary.id)?
    } else {
        summary
    };
    let changed = readable && states.iter().any(|s| s.current_hash != s.indexed_hash);
    if changed {
        diagnostics.push(diag(
            Severity::Warning,
            "changed_on_disk",
            "Files changed on disk since the import; re-import to refresh the index".into(),
        ));
    }
    let (requirements, acceptance) = storage.spec_indexed_ids(&summary.id)?;
    diagnostics.push(diag(
        Severity::Info,
        "speckit_read_only",
        "Imported from Spec Kit: the files in the repository stay the source of truth. Edit them in the Editor".into(),
    ));
    Ok(SpecDetail {
        allowed_transitions: if summary.archived {
            spec_manual_targets(summary.state)
        } else {
            vec![crate::storage::SpecState::Archived]
        },
        clarifications: Vec::new(),
        revisions: storage.spec_revisions(&summary.id)?,
        linked_tasks: storage.spec_linked_tasks(&summary.id)?,
        home_repo_name: home_name,
        files: contents,
        sections: Vec::new(),
        requirements,
        acceptance_criteria: acceptance,
        diagnostics,
        speckit: Some(SpeckitSpecInfo {
            changed_on_disk: changed,
            files: states,
        }),
        plan: storage.current_plan(&summary.id)?,
        approvals: storage.spec_approvals(&summary.id)?,
        stale_reason: super::workflow::spec_stale_reason(storage, &summary)?,
        summary,
    })
}

#[cfg(test)]
#[path = "speckit_tests.rs"]
mod tests;
