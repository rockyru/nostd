//! Optional Spec Kit CLI actions (SC-13, SDD-012): `specify init --here`,
//! `specify integration upgrade <key>` and `specify integration status`.
//!
//! Two steps: a preview resolves the binary through the allowlist, builds
//! the exact argv, lists the documented paths the action may change and
//! their `git status` state, and blocks when any of them is dirty. Running
//! re-validates the preview (5-minute expiry, unchanged dirty state), runs
//! the argv with no shell under the validation subprocess supervisor
//! (timeout, process-group kill on cancel, bounded redacted output), then
//! diffs `git status`, re-runs discovery and checks that the expected
//! artifacts exist: exit code 0 alone is never success. `--force` is never
//! passed and extensions are never installed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::speckit::{self, LayoutVerdict};
use super::validation;
use crate::error::AppError;
use crate::storage::StorageService;

/// How long a preview stays runnable.
pub const PREVIEW_TTL: Duration = Duration::from_secs(5 * 60);
/// Run timeout for a CLI action.
pub const RUN_TIMEOUT: Duration = Duration::from_secs(120);
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// Integration command directories an `init` / `upgrade` may write.
pub const INTEGRATION_DIRS: [&str; 6] = [
    ".claude/skills/",
    ".github/agents/",
    ".github/prompts/",
    ".gemini/commands/",
    ".cursor/skills/",
    ".agents/skills/",
];
const CONSTITUTION: &str = ".specify/memory/constitution.md";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SpeckitAction {
    InitHere {
        integration: String,
        /// Rejected when `true`; accepted only so a request can be refused.
        #[serde(default)]
        force: bool,
    },
    IntegrationUpgrade {
        integration: String,
        #[serde(default)]
        force: bool,
    },
    IntegrationStatus,
}

impl SpeckitAction {
    fn label(&self) -> &'static str {
        match self {
            Self::InitHere { .. } => "init_here",
            Self::IntegrationUpgrade { .. } => "integration_upgrade",
            Self::IntegrationStatus => "integration_status",
        }
    }
}

/// `^[a-z0-9-]{1,32}$`, and not starting with `-` so the key can never be
/// read as an option (`--force`, `-f`).
pub fn valid_integration_key(key: &str) -> bool {
    !key.is_empty()
        && !key.starts_with('-')
        && key.len() <= 32
        && key
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The exact argv (after the program). Never contains `--force`.
pub fn build_argv(action: &SpeckitAction) -> Result<Vec<String>, AppError> {
    let key_of = |k: &str, force: bool| -> Result<String, AppError> {
        if force || k.contains("--force") {
            return Err(AppError::InvalidInput(
                "--force is never passed to specify".into(),
            ));
        }
        if !valid_integration_key(k) {
            return Err(AppError::InvalidInput(
                "Integration key must match ^[a-z0-9-]{1,32}$".into(),
            ));
        }
        Ok(k.to_string())
    };
    let argv: Vec<String> = match action {
        SpeckitAction::InitHere { integration, force } => {
            let k = key_of(integration, *force)?;
            vec!["init".into(), "--here".into(), "--integration".into(), k]
        }
        SpeckitAction::IntegrationUpgrade { integration, force } => {
            let k = key_of(integration, *force)?;
            vec!["integration".into(), "upgrade".into(), k]
        }
        SpeckitAction::IntegrationStatus => vec!["integration".into(), "status".into()],
    };
    debug_assert!(!argv.iter().any(|a| a == "--force"));
    Ok(argv)
}

/// Documented paths the action may change (relative; dirs end with `/`).
/// `.specify/` covers the constitution, init options and any other file
/// already there.
pub fn affected_paths(action: &SpeckitAction, root: &Path) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    match action {
        SpeckitAction::IntegrationStatus => {}
        SpeckitAction::InitHere { .. } | SpeckitAction::IntegrationUpgrade { .. } => {
            out.push(".specify/".into());
            out.push(".specify/scripts/".into());
            out.push(".specify/templates/".into());
            if matches!(action, SpeckitAction::InitHere { .. })
                && std::fs::symlink_metadata(root.join(CONSTITUTION)).is_err()
            {
                out.push(CONSTITUTION.into());
            }
            out.extend(INTEGRATION_DIRS.iter().map(|s| s.to_string()));
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AffectedPath {
    pub path: String,
    pub exists: bool,
    /// `git status` lists a change at or under this path.
    pub dirty: bool,
    /// Ignored by git: changes would not show in `git status`, so its
    /// contents are hashed and the run needs an explicit acknowledgement.
    pub ignored: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActionPreview {
    pub preview_id: String,
    pub action: String,
    /// Program name + arguments, exactly as run.
    pub argv: Vec<String>,
    /// Resolved binary path; `None` = not installed (Run disabled).
    pub binary: Option<String>,
    pub paths: Vec<AffectedPath>,
    /// Existing gitignored documented paths; Run needs `acknowledge_ignored`.
    pub requires_ack: bool,
    pub blocked: bool,
    /// Why Run is disabled, when it is.
    pub block_reason: Option<String>,
    pub expires_ms: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActionResult {
    pub argv: Vec<String>,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub canceled: bool,
    /// Bounded, redacted stdout + stderr.
    pub output: String,
    /// Files whose content hash differs before / after (documented paths,
    /// files dirty before the run) plus new `git status` entries.
    pub changed_paths: Vec<String>,
    /// Changed paths outside the documented list.
    pub unexpected_paths: Vec<String>,
    pub verdict: LayoutVerdict,
    /// Expected artifacts exist (and the process exited 0).
    pub success: bool,
    pub message: String,
}

/// Size and modification time of the binary at preview time.
#[derive(Debug, Clone, PartialEq, Eq)]
struct BinIdentity {
    path: PathBuf,
    len: u64,
    mtime: Option<std::time::SystemTime>,
}

fn identity(path: &Path) -> Option<BinIdentity> {
    let md = std::fs::metadata(path).ok()?;
    Some(BinIdentity {
        path: path.to_path_buf(),
        len: md.len(),
        mtime: md.modified().ok(),
    })
}

struct Pending {
    workspace_id: String,
    repo_id: String,
    root: PathBuf,
    action: SpeckitAction,
    bin: BinIdentity,
    argv: Vec<String>,
    paths: Vec<AffectedPath>,
    requires_ack: bool,
    /// Hashes of every file under the documented paths and of the files
    /// dirty at preview time.
    snapshot: Snapshot,
    created: Instant,
}

fn previews() -> &'static Mutex<HashMap<String, Pending>> {
    static P: OnceLock<Mutex<HashMap<String, Pending>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Repositories with an action running.
fn running() -> &'static Mutex<HashSet<PathBuf>> {
    static R: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Per-repository lock held while an action runs.
struct RepoLock(PathBuf);

impl RepoLock {
    fn acquire(root: &Path) -> Result<Self, AppError> {
        let mut set = running().lock().unwrap_or_else(|e| e.into_inner());
        if !set.insert(root.to_path_buf()) {
            return Err(AppError::Conflict(
                "A Spec Kit action is already running in this repository".into(),
            ));
        }
        Ok(Self(root.to_path_buf()))
    }
}

impl Drop for RepoLock {
    fn drop(&mut self) {
        running()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `git status` entries as `"<xy> <path>"` (`None` when not a repository).
fn status_entries(root: &Path) -> Result<Option<BTreeSet<String>>, AppError> {
    let st = crate::git::git_status(root)?;
    if !st.is_repo {
        return Ok(None);
    }
    Ok(Some(
        st.entries
            .into_iter()
            .map(|e| {
                format!(
                    "{}{} {}",
                    e.index_status, e.worktree_status, e.relative_path
                )
            })
            .collect(),
    ))
}

fn entry_path(entry: &str) -> &str {
    entry.split_once(' ').map(|(_, p)| p).unwrap_or(entry)
}

/// `entry` (a status path; untracked dirs end with `/`) is at or under
/// `path`, or `path` is inside an untracked directory entry.
fn path_touches(path: &str, entry: &str) -> bool {
    if path.ends_with('/') {
        entry.starts_with(path) || (entry.ends_with('/') && path.starts_with(entry))
    } else {
        entry == path || (entry.ends_with('/') && path.starts_with(entry))
    }
}

/// `git check-ignore` for an existing path (no shell).
fn is_ignored(root: &Path, rel: &str) -> bool {
    std::process::Command::new(crate::platform::resolve_git_binary())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["check-ignore", "-q", "--", rel.trim_end_matches('/')])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn path_state(root: &Path, paths: &[String], status: &BTreeSet<String>) -> Vec<AffectedPath> {
    paths
        .iter()
        .map(|p| {
            let exists = std::fs::symlink_metadata(root.join(p.trim_end_matches('/'))).is_ok();
            AffectedPath {
                path: p.clone(),
                exists,
                dirty: status.iter().any(|e| path_touches(p, entry_path(e))),
                ignored: exists && is_ignored(root, p),
            }
        })
        .collect()
}

/// Relative file path -> content hash (`symlink:<target>` for links,
/// `large:<len>` past [`MAX_HASH_BYTES`]). Bounded by [`MAX_SNAPSHOT_FILES`].
type Snapshot = BTreeMap<String, String>;
const MAX_SNAPSHOT_FILES: usize = 5_000;
const MAX_HASH_BYTES: u64 = 16 * 1024 * 1024;

fn snap_file(root: &Path, rel: &str, out: &mut Snapshot) {
    if out.len() >= MAX_SNAPSHOT_FILES || out.contains_key(rel) {
        return;
    }
    let full = root.join(rel);
    let Ok(md) = std::fs::symlink_metadata(&full) else {
        return;
    };
    if md.file_type().is_symlink() {
        let target = std::fs::read_link(&full)
            .map(|t| t.to_string_lossy().into_owned())
            .unwrap_or_default();
        out.insert(rel.to_string(), format!("symlink:{target}"));
    } else if md.is_dir() {
        let Ok(rd) = std::fs::read_dir(&full) else {
            return;
        };
        let mut names: Vec<String> = rd
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for n in names {
            if n == ".git" {
                continue;
            }
            let child = if rel.is_empty() {
                n
            } else {
                format!("{}/{n}", rel.trim_end_matches('/'))
            };
            snap_file(root, &child, out);
        }
    } else if md.len() > MAX_HASH_BYTES {
        out.insert(rel.to_string(), format!("large:{}", md.len()));
    } else if let Ok(bytes) = std::fs::read(&full) {
        out.insert(rel.to_string(), crate::context::sha256_hex(&bytes));
    }
}

/// Hashes everything under `paths` and the files of `status` entries.
fn snapshot(root: &Path, paths: &[String], status: &BTreeSet<String>) -> Snapshot {
    let mut out = Snapshot::new();
    for p in paths {
        snap_file(root, p.trim_end_matches('/'), &mut out);
    }
    for e in status {
        let p = entry_path(e);
        // Renames are "new\told" in some formats; keep the first path.
        let p = p.split('\t').next().unwrap_or(p);
        snap_file(root, p.trim_end_matches('/'), &mut out);
    }
    out
}

/// Files added, removed or changed between two snapshots.
fn snapshot_diff(before: &Snapshot, after: &Snapshot) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for (k, v) in before {
        if after.get(k) != Some(v) {
            out.insert(k.clone());
        }
    }
    for k in after.keys() {
        if !before.contains_key(k) {
            out.insert(k.clone());
        }
    }
    out
}

/// Preview of one canonical root. `bin` is the resolved binary (tests
/// inject the fake double here; production passes the allowlist result).
pub fn preview_root(
    workspace_id: &str,
    repo_id: &str,
    root: &Path,
    action: SpeckitAction,
    bin: Option<PathBuf>,
) -> Result<ActionPreview, AppError> {
    let args = build_argv(&action)?;
    let status = status_entries(root)?.ok_or_else(|| {
        AppError::InvalidInput("Spec Kit actions need a git repository (dirty check)".into())
    })?;
    let documented = affected_paths(&action, root);
    let paths = path_state(root, &documented, &status);
    let mut argv = vec!["specify".to_string()];
    argv.extend(args.iter().cloned());
    let dirty: Vec<&str> = paths
        .iter()
        .filter(|p| p.dirty)
        .map(|p| p.path.as_str())
        .collect();
    let requires_ack = paths.iter().any(|p| p.ignored);
    let bin_id = bin.as_deref().and_then(identity);
    let block_reason = if bin_id.is_none() {
        Some(
            "Install Spec Kit yourself (`uv tool install specify-cli`); nostd never installs it"
                .to_string(),
        )
    } else if !dirty.is_empty() {
        Some(format!(
            "Commit or stash changes first: {}",
            dirty.join(", ")
        ))
    } else {
        None
    };
    let preview_id = uuid::Uuid::new_v4().to_string();
    let out = ActionPreview {
        preview_id: preview_id.clone(),
        action: action.label().into(),
        argv,
        binary: bin.as_ref().map(|b| b.to_string_lossy().into_owned()),
        paths: paths.clone(),
        requires_ack,
        blocked: block_reason.is_some(),
        block_reason,
        expires_ms: now_ms() + PREVIEW_TTL.as_millis() as i64,
    };
    if let (Some(bin), false) = (bin_id, out.blocked) {
        let snap = snapshot(root, &documented, &status);
        let mut map = previews().lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, p| p.created.elapsed() < PREVIEW_TTL);
        map.insert(
            preview_id,
            Pending {
                workspace_id: workspace_id.into(),
                repo_id: repo_id.into(),
                root: root.to_path_buf(),
                action,
                bin,
                argv: args,
                paths,
                requires_ack,
                snapshot: snap,
                created: Instant::now(),
            },
        );
    }
    Ok(out)
}

pub fn preview(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
    action: SpeckitAction,
) -> Result<ActionPreview, AppError> {
    let home = super::resolve_home(storage, workspace_id, repo_id)?;
    preview_root(
        workspace_id,
        repo_id,
        &home.root,
        action,
        crate::platform::resolve_specify_binary(),
    )
}

/// Runs a stored preview. `workspace_id` must match the preview's;
/// `acknowledge_ignored` is required when the preview found gitignored
/// documented paths. `resolve` re-resolves the binary (production: the
/// allowlist), which must still be the previewed file (path, size, mtime).
pub fn run(
    workspace_id: &str,
    preview_id: &str,
    acknowledge_ignored: bool,
    resolve: &dyn Fn() -> Option<PathBuf>,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ActionResult, AppError> {
    let p = {
        let mut map = previews().lock().unwrap_or_else(|e| e.into_inner());
        let Some(p) = map.get(preview_id) else {
            return Err(AppError::NotFound(
                "Spec Kit action preview (expired or used)".into(),
            ));
        };
        if p.workspace_id != workspace_id {
            return Err(AppError::NotFound("Spec Kit action preview".into()));
        }
        if p.requires_ack && !acknowledge_ignored {
            return Err(AppError::InvalidInput(
                "Acknowledge the gitignored paths this action may change first".into(),
            ));
        }
        map.remove(preview_id).expect("present")
    };
    if p.created.elapsed() >= PREVIEW_TTL {
        return Err(AppError::Conflict(
            "The preview expired; preview again".into(),
        ));
    }
    // The argv is rebuilt from the action, never taken from the caller.
    if build_argv(&p.action)? != p.argv {
        return Err(AppError::Conflict("Preview argv mismatch".into()));
    }
    if resolve().as_deref().and_then(identity) != Some(p.bin.clone()) {
        return Err(AppError::Conflict(
            "The specify binary changed since the preview (path, size or mtime); preview again"
                .into(),
        ));
    }
    let _lock = RepoLock::acquire(&p.root)?;
    let before = status_entries(&p.root)?
        .ok_or_else(|| AppError::Conflict("The repository is no longer a git repository".into()))?;
    let documented: Vec<String> = p.paths.iter().map(|x| x.path.clone()).collect();
    let now = path_state(&p.root, &documented, &before);
    let before_snap = snapshot(&p.root, &documented, &before);
    if now != p.paths || now.iter().any(|x| x.dirty) || before_snap != p.snapshot {
        return Err(AppError::Conflict(
            "The affected paths changed since the preview; preview again".into(),
        ));
    }
    let out = validation::run_argv(
        &p.bin.path,
        &p.argv,
        &p.root,
        &validation::child_path(&p.bin.path),
        timeout,
        cancel,
    )?;
    let after = status_entries(&p.root)?.unwrap_or_default();
    let mut changed: BTreeSet<String> = after
        .difference(&before)
        .map(|e| entry_path(e).trim_end_matches('/').to_string())
        .collect();
    // Content comparison: documented paths (including ignored ones), files
    // dirty before, and anything git now reports.
    let after_snap = snapshot(
        &p.root,
        &documented,
        &before.union(&after).cloned().collect(),
    );
    changed.extend(snapshot_diff(&before_snap, &after_snap));
    // A directory entry is redundant when its files are listed.
    let changed_paths: Vec<String> = changed
        .iter()
        .filter(|c| {
            !changed
                .iter()
                .any(|o| o != *c && o.starts_with(&format!("{c}/")))
        })
        .cloned()
        .collect();
    let unexpected_paths: Vec<String> = changed_paths
        .iter()
        .filter(|c| {
            !documented
                .iter()
                .any(|d| path_touches(d, c) || d.trim_end_matches('/') == c.as_str())
        })
        .cloned()
        .collect();
    let cli = speckit::detect_cli(Some(p.bin.path.clone()), VERSION_TIMEOUT);
    let disc = speckit::discover_root(&p.root, &p.repo_id, cli)?;
    let artifacts_ok = match p.action {
        SpeckitAction::InitHere { .. } | SpeckitAction::IntegrationUpgrade { .. } => {
            disc.specify_dir && disc.scripts_dir && disc.templates_dir
        }
        // Read-only: nothing may change.
        SpeckitAction::IntegrationStatus => changed_paths.is_empty(),
    };
    let exited_ok = out.exit_code == Some(0);
    let success = exited_ok && artifacts_ok;
    let message = if out.canceled {
        "Canceled".to_string()
    } else if out.timed_out {
        "Timed out; the process group was killed".to_string()
    } else if !exited_ok {
        format!("specify exited with {:?}", out.exit_code)
    } else if !artifacts_ok {
        match p.action {
            SpeckitAction::IntegrationStatus => {
                "specify exited 0 but changed files during a status check".to_string()
            }
            _ => "specify exited 0 but the expected .specify/scripts and .specify/templates are missing".to_string(),
        }
    } else {
        "Done; expected artifacts found".to_string()
    };
    let mut argv = vec!["specify".to_string()];
    argv.extend(p.argv);
    Ok(ActionResult {
        argv,
        exit_code: out.exit_code,
        timed_out: out.timed_out,
        canceled: out.canceled,
        output: out.output,
        changed_paths,
        unexpected_paths,
        verdict: disc.verdict,
        success,
        message,
    })
}

#[cfg(all(test, unix))]
#[path = "speckit_actions_tests.rs"]
mod tests;
