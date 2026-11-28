//! Native specification artifacts (SC-04, ADR 0003 decision 4).
//!
//! Markdown first: `<repo>/.nostd/specs/SPEC-NNN-slug/{spec.md, …,
//! manifest.json}` are the source of truth; `storage::specs` holds the
//! derived index. Repositories are always resolved through
//! `workspace::scope::resolve_scope`. Changes made outside nostd are picked
//! up lazily: listing compares size/mtime with the indexed bindings and
//! re-reads changed folders; opening a spec always re-hashes its files.
//! The backend writes user Markdown only as the exact bytes the user saved
//! (or the template, on create); it rewrites only its own `manifest.json`.

pub mod ci_evidence;
pub mod drift;
pub mod files;
pub mod parser;
pub mod speckit;
pub mod speckit_actions;
pub mod stage_context;
pub mod traceability;
pub mod validation;
pub mod workflow;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde::Serialize;

use crate::error::AppError;
use crate::storage::{
    check_spec_transition, spec_manual_targets, validate_spec_title, ApprovalRecord,
    ClarificationStatus, IndexedFile, Plan, SpecClarificationRecord, SpecIndexInput,
    SpecListFilter, SpecPage, SpecRevision, SpecSourceKind, SpecState, SpecSummary, SpecTaskRef,
    StorageService,
};
use crate::workspace::portable::looks_secret;
use crate::workspace::scope::{self, RepoScope};
use files::{Manifest, ManifestRepo, SpecFileKind, MAX_MANIFEST_BYTES, MAX_SPEC_FILE_BYTES};
use parser::{AcceptanceCriterion, Diagnostic, Requirement, Section, Severity};

/// Highest spec number (`SPEC-999999`).
const MAX_SPEC_SEQ: u32 = 999_999;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecFileContent {
    pub file: SpecFileKind,
    /// UTF-8 text (invalid bytes replaced; see `utf8`).
    pub content: String,
    /// SHA-256 of the bytes on disk; pass back as `expected_hash`.
    pub hash: String,
    pub size_bytes: u64,
    pub utf8: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecDetail {
    #[serde(flatten)]
    pub summary: SpecSummary,
    /// Name of the home repository (no path).
    pub home_repo_name: Option<String>,
    pub files: Vec<SpecFileContent>,
    pub sections: Vec<Section>,
    pub requirements: Vec<Requirement>,
    pub acceptance_criteria: Vec<AcceptanceCriterion>,
    pub clarifications: Vec<SpecClarificationRecord>,
    pub diagnostics: Vec<Diagnostic>,
    pub revisions: Vec<SpecRevision>,
    pub allowed_transitions: Vec<SpecState>,
    pub linked_tasks: Vec<SpecTaskRef>,
    /// Set for Spec Kit imports (read-only; rechecked on every get).
    pub speckit: Option<speckit::SpeckitSpecInfo>,
    /// Current plan revision (SC-06), when plan.md was ever indexed.
    pub plan: Option<Plan>,
    /// Spec and plan approvals, newest first (superseded ones included).
    pub approvals: Vec<ApprovalRecord>,
    /// Why an earlier approval of this spec no longer applies.
    pub stale_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecExportFile {
    pub name: String,
    pub content: String,
}

/// Portable export: the folder name plus each file (Markdown + manifest).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SpecExport {
    pub dir_name: String,
    pub files: Vec<SpecExportFile>,
}

struct Home {
    root: PathBuf,
    name: String,
}

fn resolve_home(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
) -> Result<Home, AppError> {
    let resolved = scope::resolve_scope(
        storage,
        &RepoScope {
            workspace_id: workspace_id.into(),
            repo_ids: vec![repo_id.into()],
            primary_repo_id: Some(repo_id.into()),
            base_refs: Default::default(),
        },
    )?;
    let repo = resolved
        .repos
        .into_iter()
        .next()
        .ok_or_else(|| AppError::NotFound(format!("Repository {repo_id}")))?;
    Ok(Home {
        root: repo.canonical_root,
        name: repo.name,
    })
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Imported Spec Kit specs are read-only in nostd.
fn ensure_native(summary: &SpecSummary) -> Result<(), AppError> {
    if summary.source_kind == SpecSourceKind::Speckit {
        return Err(AppError::InvalidInput(
            "Spec Kit imports are read-only here; edit the files in the Editor and re-import"
                .into(),
        ));
    }
    Ok(())
}

fn diag(severity: Severity, code: &'static str, message: String) -> Diagnostic {
    Diagnostic {
        severity,
        code,
        message,
        line: None,
    }
}

/// In-process locks serialising work on one repository's spec numbering
/// (`repo:<root>`) or one spec folder (`spec:<root>/<rel_dir>`): number
/// selection + folder creation, and read / hash compare / write / re-index.
/// Other processes are not covered (the hash check still catches them).
fn named_lock(key: String) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let map = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    // Drop entries nobody holds so the map stays bounded.
    if guard.len() > 1_024 {
        guard.retain(|_, v| Arc::strong_count(v) > 1);
    }
    guard.entry(key).or_default().clone()
}

fn repo_lock(root: &Path) -> Arc<Mutex<()>> {
    named_lock(format!("repo:{}", root.display()))
}

fn spec_lock(root: &Path, rel: &str) -> Arc<Mutex<()>> {
    named_lock(format!("spec:{}/{rel}", root.display()))
}

/// Line endings the editor should save with (browsers normalise textarea
/// text to LF).
#[derive(Debug, Clone, Copy, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LineEnding {
    Lf,
    Crlf,
}

/// Converts editor text to `ending`. `Crlf` turns every LF (or existing
/// CRLF) into CRLF; `Lf` leaves the text as sent.
pub fn apply_line_ending(text: &str, ending: LineEnding) -> String {
    match ending {
        LineEnding::Lf => text.to_string(),
        LineEnding::Crlf => text.replace("\r\n", "\n").replace('\n', "\r\n"),
    }
}

/// What one full read of a spec folder produced.
struct FolderRead {
    spec_id: String,
    files: Vec<SpecFileContent>,
    manifest: Option<Result<Manifest, String>>,
}

/// Re-reads and re-indexes one spec folder under its lock, so a scan never
/// applies a read older than a concurrent save. `None` when it is gone.
fn index_folder(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    root: &Path,
    name: &str,
    note: &str,
) -> Result<Option<FolderRead>, AppError> {
    let lock = spec_lock(root, &files::rel_dir(name));
    let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    index_folder_locked(storage, workspace_id, repo_id, root, name, note)
}

/// [`index_folder`] for callers already holding the spec lock.
fn index_folder_locked(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    root: &Path,
    name: &str,
    note: &str,
) -> Result<Option<FolderRead>, AppError> {
    let (seq, key) = files::parse_dir_name(name)
        .ok_or_else(|| AppError::InvalidPath(format!("Not a spec folder: {name}")))?;
    let rel = files::rel_dir(name);
    let Some(dir) = files::spec_dir(root, &rel)? else {
        return Ok(None);
    };
    let manifest = files::read_file(&dir, files::MANIFEST_FILE, MAX_MANIFEST_BYTES)?
        .map(|f| files::parse_manifest(&f.bytes));
    let mut indexed = Vec::new();
    let mut contents = Vec::new();
    let mut parsed = None;
    for kind in SpecFileKind::ALL {
        let Some(f) = files::read_file(&dir, kind.as_str(), MAX_SPEC_FILE_BYTES)? else {
            continue;
        };
        let utf8 = std::str::from_utf8(&f.bytes).is_ok();
        let content = String::from_utf8_lossy(&f.bytes).into_owned();
        if kind == SpecFileKind::Spec {
            parsed = Some(parser::parse_spec(&content));
        }
        indexed.push(IndexedFile {
            kind,
            hash: f.hash.clone(),
            size: f.size,
            modified_ms: f.modified_ms,
        });
        contents.push(SpecFileContent {
            file: kind,
            content,
            hash: f.hash,
            size_bytes: f.size,
            utf8,
        });
    }
    let good = manifest.as_ref().and_then(|m| m.as_ref().ok());
    let title = parsed
        .as_ref()
        .and_then(|p| p.title.clone())
        .or_else(|| good.map(|m| m.title.clone()))
        .unwrap_or_else(|| key.clone());
    let spec_id = storage.index_spec(&SpecIndexInput {
        workspace_id,
        home_repo_id: repo_id,
        rel_dir: &rel,
        seq,
        spec_key: &key,
        title: &title,
        initial_state: good
            .and_then(|m| SpecState::trusted_from_manifest(&m.state))
            .unwrap_or(SpecState::Draft),
        created_ms: good.map(|m| m.created_at).unwrap_or_else(now_ms),
        files: &indexed,
        parsed: parsed.as_ref(),
        note,
    })?;
    Ok(Some(FolderRead {
        spec_id,
        files: contents,
        manifest,
    }))
}

/// Whether the folder's files still match their bindings (size + mtime).
fn unchanged(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    root: &Path,
    name: &str,
) -> Result<bool, AppError> {
    let rel = files::rel_dir(name);
    let (id, stats) = storage.spec_binding_stats(workspace_id, repo_id, &rel)?;
    if id.is_none() {
        return Ok(false);
    }
    let Some(dir) = files::spec_dir(root, &rel)? else {
        return Ok(false);
    };
    for kind in SpecFileKind::ALL {
        let now = files::stat_file(&dir, kind.as_str())?;
        match (now, stats.get(&kind)) {
            (None, None) => {}
            (Some((size, mtime)), Some(b))
                if b.size == size && b.modified_ms == mtime && b.current_parser => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Brings the index of one repository's spec folders up to date.
fn sync_repo(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    root: &Path,
) -> Result<(), AppError> {
    let names = files::list_spec_dirs(root)?;
    let mut present = Vec::with_capacity(names.len());
    for name in &names {
        present.push(files::rel_dir(name));
        let fresh = unchanged(storage, workspace_id, repo_id, root, name).unwrap_or(false);
        if !fresh {
            if let Err(e) = index_folder(
                storage,
                workspace_id,
                repo_id,
                root,
                name,
                "Changed on disk",
            ) {
                eprintln!("nostd: spec index of {name} failed: {e}");
            }
        }
    }
    storage.mark_missing_specs(workspace_id, repo_id, &present)
}

/// Lists a workspace's specs after refreshing every reachable repository.
/// A repository that cannot be resolved (moved folder) keeps its last index.
pub fn list_specs(
    storage: &StorageService,
    workspace_id: &str,
    filter: &SpecListFilter,
    limit: Option<u32>,
    offset: Option<u32>,
) -> Result<SpecPage, AppError> {
    if !storage.workspace_group_exists(workspace_id)? {
        return Err(AppError::NotFound(format!("Workspace {workspace_id}")));
    }
    for repo in storage.workspace_repo_ids(workspace_id)? {
        if filter.home_repo_id.as_ref().is_some_and(|r| r != &repo) {
            continue;
        }
        match resolve_home(storage, workspace_id, &repo) {
            Ok(home) => {
                if let Err(e) = sync_repo(storage, workspace_id, &repo, &home.root) {
                    eprintln!("nostd: spec scan failed: {e}");
                }
            }
            Err(_) => continue,
        }
    }
    storage.list_specs(workspace_id, filter, limit, offset)
}

fn write_manifest(
    storage: &StorageService,
    summary: &SpecSummary,
    home: &Home,
) -> Result<(), AppError> {
    let Some(dir) = files::spec_dir(&home.root, &summary.rel_dir)? else {
        return Err(AppError::NotFound(summary.rel_dir.clone()));
    };
    let role = storage.workspace_repo_role(&summary.workspace_id, &summary.home_repo_id)?;
    let m = Manifest {
        schema: files::MANIFEST_SCHEMA,
        id: summary.spec_key.clone(),
        title: summary.title.clone(),
        state: summary.state.as_str().into(),
        created_at: summary.created_ms as i64,
        revision: summary.current_revision,
        scope: vec![ManifestRepo {
            name: home.name.clone(),
            role: Some(role.unwrap_or_else(|| "home".into())),
        }],
    };
    let json = files::manifest_json(&m)?;
    files::write_file(
        &dir,
        files::MANIFEST_FILE,
        json.as_bytes(),
        MAX_MANIFEST_BYTES,
    )
}

/// Manifest problems as diagnostics (it is ours, but may be edited by hand).
fn manifest_diagnostics(
    summary: &SpecSummary,
    manifest: &Option<Result<Manifest, String>>,
) -> Vec<Diagnostic> {
    match manifest {
        None => vec![diag(
            Severity::Info,
            "manifest_missing",
            "manifest.json is missing; it is written on the next save or state change".into(),
        )],
        Some(Err(e)) => vec![diag(Severity::Warning, "manifest_invalid", e.clone())],
        Some(Ok(m)) => {
            let mut out = Vec::new();
            if m.id != summary.spec_key {
                out.push(diag(
                    Severity::Warning,
                    "manifest_id_mismatch",
                    format!(
                        "manifest.json names {} but the folder is {}",
                        m.id, summary.spec_key
                    ),
                ));
            }
            if m.state != summary.state.as_str() || m.revision != summary.current_revision {
                out.push(diag(
                    Severity::Info,
                    "manifest_stale",
                    "manifest.json differs from the local state or revision; it is rewritten on the next save or state change".into(),
                ));
            }
            out
        }
    }
}

/// Full spec: re-reads and re-indexes its folder first.
pub fn get_spec(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
) -> Result<SpecDetail, AppError> {
    let summary = storage.spec_summary(workspace_id, spec_id)?;
    if summary.source_kind == SpecSourceKind::Speckit {
        return speckit::get_imported(storage, workspace_id, summary);
    }
    let mut diagnostics = Vec::new();
    let mut file_list = Vec::new();
    let mut home_name = None;
    match resolve_home(storage, workspace_id, &summary.home_repo_id) {
        Err(e) => diagnostics.push(diag(
            Severity::Warning,
            "repository_unavailable",
            format!("The home repository is unavailable: {e}"),
        )),
        Ok(home) => {
            home_name = Some(home.name.clone());
            let name = files::name_of_rel_dir(&summary.rel_dir)?.to_string();
            match index_folder(
                storage,
                workspace_id,
                &summary.home_repo_id,
                &home.root,
                &name,
                "Changed on disk",
            )? {
                None => {
                    storage.mark_spec_missing(workspace_id, spec_id)?;
                    diagnostics.push(diag(
                        Severity::Warning,
                        "folder_missing",
                        format!("{} was not found in the repository", summary.rel_dir),
                    ));
                }
                Some(read) => {
                    debug_assert_eq!(read.spec_id, summary.id);
                    let fresh = storage.spec_summary(workspace_id, spec_id)?;
                    diagnostics.extend(manifest_diagnostics(&fresh, &read.manifest));
                    file_list = read.files;
                }
            }
        }
    }
    let summary = storage.spec_summary(workspace_id, spec_id)?;
    let spec_md = file_list.iter().find(|f| f.file == SpecFileKind::Spec);
    let parsed = spec_md.map(|f| parser::parse_spec(&f.content));
    if spec_md.is_none() && !summary.missing {
        diagnostics.push(diag(
            Severity::Warning,
            "spec_missing",
            "spec.md is missing from the folder".into(),
        ));
    }
    if spec_md.is_some_and(|f| !f.utf8) {
        diagnostics.push(diag(
            Severity::Warning,
            "invalid_utf8",
            "spec.md is not valid UTF-8; invalid bytes are shown as replacement characters".into(),
        ));
    }
    let dups = storage.duplicate_spec_dirs(workspace_id, &summary)?;
    if !dups.is_empty() {
        diagnostics.push(diag(
            Severity::Warning,
            "duplicate_spec_id",
            format!(
                "{} is also used by {}; rename one folder to a free number",
                summary.spec_key,
                dups.join(", ")
            ),
        ));
    }
    let parsed = parsed.unwrap_or_default();
    let mut all = parsed.diagnostics.clone();
    all.extend(diagnostics);
    Ok(SpecDetail {
        allowed_transitions: spec_manual_targets(summary.state),
        clarifications: storage.spec_clarifications(spec_id)?,
        revisions: storage.spec_revisions(spec_id)?,
        linked_tasks: storage.spec_linked_tasks(spec_id)?,
        speckit: None,
        home_repo_name: home_name,
        files: file_list,
        sections: parsed.sections,
        requirements: parsed.requirements,
        acceptance_criteria: parsed.acceptance,
        diagnostics: all,
        plan: storage.current_plan(spec_id)?,
        approvals: storage.spec_approvals(spec_id)?,
        stale_reason: workflow::spec_stale_reason(storage, &summary)?,
        summary,
    })
}

/// Creates `SPEC-NNN-<slug>/` from the template in the home repository.
pub fn create_spec(
    storage: &StorageService,
    workspace_id: &str,
    home_repo_id: &str,
    title: &str,
) -> Result<SpecDetail, AppError> {
    let title = validate_spec_title(title)?;
    let home = resolve_home(storage, workspace_id, home_repo_id)?;
    let lock = repo_lock(&home.root);
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let specs = files::specs_root(&home.root, true)?
        .ok_or_else(|| AppError::Io("Could not create .nostd/specs".into()))?;
    // Index what is already there so the number is the true max + 1.
    sync_repo(storage, workspace_id, home_repo_id, &home.root)?;
    let disk_max = files::list_spec_dirs(&home.root)?
        .iter()
        .filter_map(|n| files::parse_dir_name(n).map(|(s, _)| s))
        .max()
        .unwrap_or(0);
    let seq = disk_max.max(storage.max_spec_seq(workspace_id, home_repo_id)?) + 1;
    if seq > MAX_SPEC_SEQ {
        return Err(AppError::InvalidInput(
            "No spec numbers are left in this repository".into(),
        ));
    }
    let name = files::dir_name(seq, &files::slugify(&title));
    let dir = files::create_spec_dir(&specs, &name)?;
    let template = parser::spec_template(&title);
    files::write_file(
        &dir,
        SpecFileKind::Spec.as_str(),
        template.as_bytes(),
        MAX_SPEC_FILE_BYTES,
    )?;
    let read = index_folder(
        storage,
        workspace_id,
        home_repo_id,
        &home.root,
        &name,
        "Created from template",
    )?
    .ok_or_else(|| AppError::NotFound(name.clone()))?;
    let summary = storage.spec_summary(workspace_id, &read.spec_id)?;
    write_manifest(storage, &summary, &home)?;
    drop(guard);
    get_spec(storage, workspace_id, &read.spec_id)
}

/// Saves the whole file the user edited, if the file on disk still has
/// `expected_hash` (`None` = the file must not exist yet).
pub fn save_spec_file(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    file: SpecFileKind,
    content: &str,
    expected_hash: Option<&str>,
    line_ending: Option<LineEnding>,
) -> Result<SpecDetail, AppError> {
    let converted;
    let content = match line_ending {
        Some(e) => {
            converted = apply_line_ending(content, e);
            converted.as_str()
        }
        None => content,
    };
    let summary = storage.spec_summary(workspace_id, spec_id)?;
    ensure_native(&summary)?;
    if summary.archived {
        return Err(AppError::InvalidInput(
            "Restore the specification before editing it".into(),
        ));
    }
    if content.len() as u64 > MAX_SPEC_FILE_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_SPEC_FILE_BYTES,
            actual_bytes: content.len() as u64,
        });
    }
    let home = resolve_home(storage, workspace_id, &summary.home_repo_id)?;
    let lock = spec_lock(&home.root, &summary.rel_dir);
    let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    let dir = files::spec_dir(&home.root, &summary.rel_dir)?
        .ok_or_else(|| AppError::NotFound(summary.rel_dir.clone()))?;
    let current = files::read_file(&dir, file.as_str(), MAX_SPEC_FILE_BYTES)?;
    if current
        .as_ref()
        .is_some_and(|f| std::str::from_utf8(&f.bytes).is_err())
    {
        return Err(AppError::BinaryOrInvalidUtf8(format!(
            "{} is not valid UTF-8; edit it outside nostd",
            file.as_str()
        )));
    }
    let current_hash = current.as_ref().map(|f| f.hash.clone());
    if current_hash.as_deref() != expected_hash {
        return Err(AppError::ArtifactConflict {
            file: file.as_str().into(),
            current_hash,
        });
    }
    if current.as_ref().map(|f| f.bytes.as_slice()) != Some(content.as_bytes()) {
        files::write_file(&dir, file.as_str(), content.as_bytes(), MAX_SPEC_FILE_BYTES)?;
    }
    let name = files::name_of_rel_dir(&summary.rel_dir)?.to_string();
    index_folder_locked(
        storage,
        workspace_id,
        &summary.home_repo_id,
        &home.root,
        &name,
        "Saved in nostd",
    )?;
    let fresh = storage.spec_summary(workspace_id, spec_id)?;
    // The content is saved; a stale manifest is reported on the next load.
    if let Err(e) = write_manifest(storage, &fresh, &home) {
        eprintln!("nostd: manifest update failed: {e}");
    }
    drop(guard);
    get_spec(storage, workspace_id, spec_id)
}

/// State change enforced in Rust; the manifest follows.
pub fn transition_spec(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    to: SpecState,
    expected_revision: i64,
) -> Result<SpecDetail, AppError> {
    let before = storage.spec_summary(workspace_id, spec_id)?;
    // Imports can only be archived and restored (local state, no files).
    let restore = before.state == SpecState::Archived && to == SpecState::Draft;
    if to != SpecState::Archived && !restore {
        ensure_native(&before)?;
    }
    check_spec_transition(before.state, to)?;
    let summary = storage.transition_spec(workspace_id, spec_id, expected_revision, to)?;
    if summary.source_kind == SpecSourceKind::Speckit {
        return get_spec(storage, workspace_id, spec_id);
    }
    if let Ok(home) = resolve_home(storage, workspace_id, &summary.home_repo_id) {
        let lock = spec_lock(&home.root, &summary.rel_dir);
        let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = write_manifest(storage, &summary, &home) {
            eprintln!("nostd: manifest update failed: {e}");
        }
    }
    get_spec(storage, workspace_id, spec_id)
}

pub fn set_clarification(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
    key: &str,
    answer: Option<&str>,
    status: ClarificationStatus,
) -> Result<SpecDetail, AppError> {
    ensure_native(&storage.spec_summary(workspace_id, spec_id)?)?;
    storage.set_spec_clarification(workspace_id, spec_id, key, answer, status)?;
    get_spec(storage, workspace_id, spec_id)
}

/// Portable Markdown + manifest. Refuses content that looks like a secret
/// or contains a local absolute path (the repository root or home folder).
pub fn export_spec(
    storage: &StorageService,
    workspace_id: &str,
    spec_id: &str,
) -> Result<SpecExport, AppError> {
    ensure_native(&storage.spec_summary(workspace_id, spec_id)?)?;
    let detail = get_spec(storage, workspace_id, spec_id)?;
    let home = resolve_home(storage, workspace_id, &detail.summary.home_repo_id)?;
    let s = &detail.summary;
    let manifest = Manifest {
        schema: files::MANIFEST_SCHEMA,
        id: s.spec_key.clone(),
        title: s.title.clone(),
        state: s.state.as_str().into(),
        created_at: s.created_ms as i64,
        revision: s.current_revision,
        scope: vec![ManifestRepo {
            name: home.name.clone(),
            role: Some(
                storage
                    .workspace_repo_role(workspace_id, &s.home_repo_id)?
                    .unwrap_or_else(|| "home".into()),
            ),
        }],
    };
    let mut out = Vec::new();
    for f in &detail.files {
        out.push(SpecExportFile {
            name: f.file.as_str().into(),
            content: f.content.clone(),
        });
    }
    out.push(SpecExportFile {
        name: files::MANIFEST_FILE.into(),
        content: files::manifest_json(&manifest)?,
    });
    let mut local_paths = vec![home.root.to_string_lossy().into_owned()];
    for var in ["HOME", "USERPROFILE"] {
        if let Some(h) = std::env::var_os(var).map(|h| h.to_string_lossy().into_owned()) {
            if h.len() > 3 {
                local_paths.push(h);
            }
        }
    }
    check_export(&out, &local_paths)?;
    Ok(SpecExport {
        dir_name: files::name_of_rel_dir(&s.rel_dir)?.to_string(),
        files: out,
    })
}

fn check_export(files: &[SpecExportFile], local_paths: &[String]) -> Result<(), AppError> {
    for f in files {
        if looks_secret(&f.content) {
            return Err(AppError::InvalidInput(format!(
                "{} looks like it contains a secret; remove it before exporting",
                f.name
            )));
        }
        if contains_absolute_path(&f.content)
            || local_paths.iter().any(|p| f.content.contains(p.as_str()))
        {
            return Err(AppError::InvalidInput(format!(
                "{} contains a local absolute path; remove it before exporting",
                f.name
            )));
        }
    }
    Ok(())
}

/// Unix roots under which local machine paths usually live.
const LOCAL_ROOTS: [&str; 6] = [
    "/Users/",
    "/home/",
    "/Volumes/",
    "/private/",
    "/var/",
    "/tmp/",
];

/// Whether `text` contains something shaped like a local absolute path: a
/// common unix root (`/Users/…`, `/home/…`, `/Volumes/…`, `/private/…`,
/// `/var/…`, `/tmp/…`) at a word boundary (not inside a URL), or a Windows
/// drive path (`C:\…`).
pub fn contains_absolute_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    let boundary = |i: usize| {
        i == 0 || {
            let b = bytes[i - 1];
            !(b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_' | b':' | b'~'))
        }
    };
    for root in LOCAL_ROOTS {
        let mut from = 0;
        while let Some(pos) = text[from..].find(root) {
            let i = from + pos;
            let next = bytes.get(i + root.len());
            if boundary(i) && next.is_some_and(|b| !b.is_ascii_whitespace()) {
                return true;
            }
            from = i + 1;
        }
    }
    bytes
        .windows(3)
        .enumerate()
        .any(|(i, w)| w[0].is_ascii_alphabetic() && w[1] == b':' && w[2] == b'\\' && boundary(i))
}

#[cfg(test)]
mod stage_context_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod traceability_tests;
