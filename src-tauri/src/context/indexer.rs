//! Incremental indexer: plain functions over a [`ContextDb`] and a
//! canonical root, with a cancellation flag checked per file.

use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::context::chunk::chunk_text;
use crate::context::db::{ContextDb, FileOp, FileRow};
use crate::context::policy::{
    is_binary, is_denied, is_generated_name, language_for, looks_minified, MAX_INDEX_FILE_BYTES,
};
use crate::context::sha256_hex;
use crate::error::AppError;

/// Most files enumerated per root.
pub const MAX_FILES_PER_ROOT: usize = 50_000;
/// Indexed source bytes per root (CE §14 default storage cap).
pub const MAX_BYTES_PER_ROOT: u64 = 512 * 1024 * 1024;
const BATCH_FILES: usize = 64;
const BATCH_CHUNKS: usize = 512;
/// A watcher batch larger than this is handled as a reconcile scan.
pub const MAX_PATHS_PER_UPDATE: usize = 1_000;

/// Directories the walk fallback never enters (as `workspace/search.rs`).
const WALK_SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    ".pnpm-store",
    "vendor",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanStats {
    pub files_total: usize,
    pub files_done: usize,
    pub files_indexed: usize,
    pub files_unchanged: usize,
    pub files_skipped: usize,
    pub files_deleted: usize,
    pub chunks_written: usize,
    /// The file-count or byte cap stopped the scan from covering every file.
    pub capped: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanOutcome {
    Completed(ScanStats),
    Canceled(ScanStats),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateOutcome {
    Applied(ScanStats),
    /// A directory changed (or similar): only a reconcile scan is reliable.
    NeedsFullScan,
    Canceled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    Denied,
    Escape,
    NotFile,
    Missing,
    TooLarge,
    Binary,
    Generated,
}

enum Candidate {
    Skip(SkipReason),
    File {
        path: PathBuf,
        size: u64,
        mtime_ms: i64,
    },
}

/// Lists candidate files (relative, `/`-separated) under `root`, honouring
/// `.gitignore`. Uses the allowlisted ripgrep (`rg --files`, the same binary
/// and ignore semantics as workspace search), else `git ls-files`, else a
/// plain walk that skips hidden entries and the search ignore list. The
/// mandatory deny list is applied afterwards regardless of the source.
pub fn enumerate_files(root: &Path, cancel: &AtomicBool) -> Result<(Vec<String>, bool), AppError> {
    enumerate_with(root, cancel, Lister::Auto)
}

/// File listing source. `Auto` is ripgrep, then Git, then the walk; the
/// others exist so tests can pin one source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lister {
    Auto,
    Git,
    /// The Git listing as used by `Auto` when ripgrep is missing (hidden
    /// paths filtered); lets tests cover that fallback on machines with rg.
    GitFallback,
    Walk,
}

pub fn enumerate_with(
    root: &Path,
    cancel: &AtomicBool,
    lister: Lister,
) -> Result<(Vec<String>, bool), AppError> {
    let rg = (lister == Lister::Auto)
        .then(crate::platform::resolve_rg_binary)
        .flatten();
    if let Some(rg) = rg {
        if let Ok(r) = list_with(
            Command::new(rg).current_dir(root).args([
                "--files",
                "--null",
                "--no-messages",
                "--no-config",
                "--max-filesize",
                "512K",
                "--glob",
                "!.git",
                "--glob",
                "!node_modules",
                "--glob",
                "!target",
                "--glob",
                "!dist",
                "--glob",
                "!.pnpm-store",
                "--glob",
                "!vendor",
                ".",
            ]),
            cancel,
            true,
        ) {
            return Ok(r);
        }
    }
    if lister == Lister::Walk {
        let mut out = Vec::new();
        let mut capped = false;
        walk(root, root, &mut out, &mut capped, cancel);
        out.sort();
        return Ok((out, capped));
    }
    if let Ok(r) = list_with(
        Command::new(crate::platform::resolve_git_binary())
            .current_dir(root)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ]),
        cancel,
        false,
    ) {
        let (mut files, capped) = r;
        // `git ls-files` lists hidden paths that ripgrep skips; when it is the
        // automatic fallback (no ripgrep), keep the same "no hidden paths"
        // semantics. A pinned `Lister::Git` stays raw so tests can feed hidden
        // files to the deny list.
        if lister != Lister::Git {
            files.retain(|p| !has_hidden_component(p));
        }
        return Ok((files, capped));
    }
    let mut out = Vec::new();
    let mut capped = false;
    walk(root, root, &mut out, &mut capped, cancel);
    out.sort();
    Ok((out, capped))
}

/// True when any path component is hidden (starts with `.`), as ripgrep's
/// default listing treats it.
fn has_hidden_component(rel: &str) -> bool {
    rel.split('/').any(|p| p.starts_with('.'))
}

/// Runs a NUL-separated file lister. `rg` exits 1 when nothing matched.
fn list_with(
    cmd: &mut Command,
    cancel: &AtomicBool,
    exit_one_ok: bool,
) -> Result<(Vec<String>, bool), AppError> {
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| AppError::Io(format!("file listing: {e}")))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| AppError::Io("file listing: no stdout".into()))?;
    let mut reader = BufReader::new(stdout);
    let mut out = Vec::new();
    let mut capped = false;
    let mut buf = Vec::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok((out, false));
        }
        buf.clear();
        let n = reader
            .read_until(0, &mut buf)
            .map_err(|e| AppError::Io(format!("file listing: {e}")))?;
        if n == 0 {
            break;
        }
        if buf.last() == Some(&0) {
            buf.pop();
        }
        let Ok(s) = std::str::from_utf8(&buf) else {
            continue;
        };
        let rel = s.strip_prefix("./").unwrap_or(s);
        if rel.is_empty() {
            continue;
        }
        if out.len() >= MAX_FILES_PER_ROOT {
            capped = true;
            let _ = child.kill();
            break;
        }
        out.push(rel.replace('\\', "/"));
    }
    let status = child
        .wait()
        .map_err(|e| AppError::Io(format!("file listing: {e}")))?;
    if !capped && !(status.success() || (exit_one_ok && status.code() == Some(1))) {
        return Err(AppError::Io("file listing failed".into()));
    }
    out.sort();
    out.dedup();
    Ok((out, capped))
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>, capped: &mut bool, cancel: &AtomicBool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if *capped || cancel.load(Ordering::Relaxed) {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with('.') || WALK_SKIP_DIRS.contains(&name.as_str()) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        // Never follow directory symlinks (loops, escapes).
        if meta.is_dir() {
            walk(root, &path, out, capped, cancel);
        } else if let Some(rel) = relative_slash(root, &path) {
            if out.len() >= MAX_FILES_PER_ROOT {
                *capped = true;
                return;
            }
            out.push(rel);
        }
    }
}

fn relative_slash(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(p) => parts.push(p.to_str()?.to_string()),
            _ => return None,
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Applies the mandatory policy and resolves the file without reading it.
/// The canonical target must stay inside `root` and must itself not be a
/// denied path (a symlink named `notes.txt` pointing at `.env` is denied).
fn classify(root: &Path, rel: &str) -> Candidate {
    if is_denied(rel) {
        return Candidate::Skip(SkipReason::Denied);
    }
    if is_generated_name(rel) {
        return Candidate::Skip(SkipReason::Generated);
    }
    let joined = root.join(rel);
    let Ok(canonical) = fs::canonicalize(&joined) else {
        return Candidate::Skip(SkipReason::Missing);
    };
    if !canonical.starts_with(root) {
        return Candidate::Skip(SkipReason::Escape);
    }
    if canonical != joined {
        match relative_slash(root, &canonical) {
            Some(target_rel) if !is_denied(&target_rel) && !is_generated_name(&target_rel) => {}
            _ => return Candidate::Skip(SkipReason::Denied),
        }
    }
    let Ok(meta) = fs::metadata(&canonical) else {
        return Candidate::Skip(SkipReason::Missing);
    };
    if !meta.is_file() {
        return Candidate::Skip(SkipReason::NotFile);
    }
    if meta.len() > MAX_INDEX_FILE_BYTES {
        return Candidate::Skip(SkipReason::TooLarge);
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    Candidate::File {
        path: canonical,
        size: meta.len(),
        mtime_ms,
    }
}

/// Reads, filters and chunks one file. `None` when it must be skipped.
fn build_op(
    rel: &str,
    path: &Path,
    mtime_ms: i64,
    existing: Option<&FileRow>,
) -> Result<Option<FileOp>, SkipReason> {
    let mut bytes = Vec::new();
    let read = fs::File::open(path)
        .and_then(|f| f.take(MAX_INDEX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| SkipReason::Missing)?;
    if read as u64 > MAX_INDEX_FILE_BYTES {
        return Err(SkipReason::TooLarge);
    }
    if is_binary(&bytes) {
        return Err(SkipReason::Binary);
    }
    let size = bytes.len() as i64;
    let hash = sha256_hex(&bytes);
    if let Some(old) = existing {
        if old.content_hash == hash {
            return Ok(Some(FileOp::Touch {
                rel: rel.to_string(),
                size,
                mtime_ms,
            }));
        }
    }
    let text = String::from_utf8(bytes).map_err(|_| SkipReason::Binary)?;
    if looks_minified(&text) {
        return Err(SkipReason::Generated);
    }
    Ok(Some(FileOp::Upsert {
        rel: rel.to_string(),
        content_hash: hash,
        size,
        mtime_ms,
        language: language_for(rel),
        chunks: chunk_text(&text),
    }))
}

struct Batch<'a> {
    db: &'a ContextDb,
    root_id: i64,
    ops: Vec<FileOp>,
    chunks: usize,
}

impl Batch<'_> {
    fn push(&mut self, op: FileOp, stats: &mut ScanStats) -> Result<(), AppError> {
        match &op {
            FileOp::Upsert { chunks, .. } => {
                stats.files_indexed += 1;
                stats.chunks_written += chunks.len();
                self.chunks += chunks.len();
            }
            FileOp::Touch { .. } => stats.files_unchanged += 1,
            FileOp::Delete { .. } => stats.files_deleted += 1,
        }
        self.ops.push(op);
        if self.ops.len() >= BATCH_FILES || self.chunks >= BATCH_CHUNKS {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), AppError> {
        self.db.apply_batch(self.root_id, &self.ops)?;
        self.ops.clear();
        self.chunks = 0;
        Ok(())
    }
}

/// Full (reconcile) scan. Unchanged size+mtime files are not re-read
/// unless `force`; a changed mtime with the same hash only touches the row.
/// Files no longer present (or no longer allowed) are deleted at the end,
/// and only when the scan was not canceled, so the previous index stays
/// readable until the scan commits.
pub fn full_scan(
    db: &ContextDb,
    root_id: i64,
    root: &Path,
    cancel: &AtomicBool,
    force: bool,
    progress: &mut dyn FnMut(&ScanStats),
) -> Result<ScanOutcome, AppError> {
    let listed = enumerate_files(root, cancel)?;
    scan_listed(db, root_id, root, listed, cancel, force, progress)
}

/// [`full_scan`] over an already enumerated `(files, capped)` listing.
pub fn scan_listed(
    db: &ContextDb,
    root_id: i64,
    root: &Path,
    (files, capped): (Vec<String>, bool),
    cancel: &AtomicBool,
    force: bool,
    progress: &mut dyn FnMut(&ScanStats),
) -> Result<ScanOutcome, AppError> {
    let mut stats = ScanStats {
        capped,
        files_total: files.len(),
        ..Default::default()
    };
    progress(&stats);
    let existing = db.file_index(root_id)?;
    let mut seen: HashSet<&str> = HashSet::with_capacity(files.len());
    let mut bytes_total = 0u64;
    let mut batch = Batch {
        db,
        root_id,
        ops: Vec::new(),
        chunks: 0,
    };

    for rel in &files {
        if cancel.load(Ordering::Relaxed) {
            // Uncommitted work is dropped; committed batches stay valid.
            return Ok(ScanOutcome::Canceled(stats));
        }
        stats.files_done += 1;
        match classify(root, rel) {
            Candidate::Skip(_) => stats.files_skipped += 1,
            Candidate::File {
                path,
                size,
                mtime_ms,
            } => {
                if bytes_total + size > MAX_BYTES_PER_ROOT {
                    stats.capped = true;
                    stats.files_skipped += 1;
                } else {
                    bytes_total += size;
                    let old = existing.get(rel.as_str());
                    if !force
                        && old.is_some_and(|o| o.size == size as i64 && o.mtime_ms == mtime_ms)
                    {
                        seen.insert(rel);
                        stats.files_unchanged += 1;
                    } else {
                        match build_op(rel, &path, mtime_ms, old) {
                            Ok(Some(op)) => {
                                seen.insert(rel);
                                batch.push(op, &mut stats)?;
                            }
                            Ok(None) => {}
                            Err(_) => stats.files_skipped += 1,
                        }
                    }
                }
            }
        }
        progress(&stats);
    }
    batch.flush()?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(ScanOutcome::Canceled(stats));
    }
    let mut stale: Vec<&String> = existing
        .keys()
        .filter(|k| !seen.contains(k.as_str()))
        .collect();
    stale.sort();
    for rel in stale {
        batch.push(FileOp::Delete { rel: rel.clone() }, &mut stats)?;
    }
    batch.flush()?;
    progress(&stats);
    Ok(ScanOutcome::Completed(stats))
}

/// Re-checks only the given paths (watcher events): edits and deletions of
/// indexed files are applied directly. A new file or a path that is now a
/// directory makes the caller run a reconcile scan (after the direct
/// updates are committed).
pub fn update_paths(
    db: &ContextDb,
    root_id: i64,
    root: &Path,
    rels: &[String],
    cancel: &AtomicBool,
) -> Result<UpdateOutcome, AppError> {
    if rels.len() > MAX_PATHS_PER_UPDATE {
        return Ok(UpdateOutcome::NeedsFullScan);
    }
    let mut needs_full = false;
    let mut new_paths: Vec<String> = Vec::new();
    let mut stats = ScanStats {
        files_total: rels.len(),
        ..Default::default()
    };
    let mut batch = Batch {
        db,
        root_id,
        ops: Vec::new(),
        chunks: 0,
    };
    for rel in rels {
        if cancel.load(Ordering::Relaxed) {
            return Ok(UpdateOutcome::Canceled);
        }
        stats.files_done += 1;
        let old = db.file(root_id, rel)?;
        match classify(root, rel) {
            Candidate::Skip(SkipReason::NotFile) if root.join(rel).is_dir() => {
                return Ok(UpdateOutcome::NeedsFullScan);
            }
            Candidate::Skip(reason) => {
                stats.files_skipped += 1;
                if old.is_some() {
                    batch.push(FileOp::Delete { rel: rel.clone() }, &mut stats)?;
                } else if reason == SkipReason::Missing {
                    // A removed (or renamed) directory: drop the rows under it.
                    for under in db.files_under(root_id, rel)? {
                        batch.push(FileOp::Delete { rel: under }, &mut stats)?;
                    }
                }
            }
            Candidate::File { .. } if old.is_none() => {
                // A new path has not been through the ignore-aware listing:
                // hidden paths are skipped as that listing does; the rest are
                // checked against the ignore rules below.
                if has_hidden_component(rel) {
                    stats.files_skipped += 1;
                } else {
                    new_paths.push(rel.clone());
                }
            }
            Candidate::File { path, mtime_ms, .. } => {
                match build_op(rel, &path, mtime_ms, old.as_ref()) {
                    Ok(Some(op)) => batch.push(op, &mut stats)?,
                    Ok(None) => {}
                    Err(_) => {
                        stats.files_skipped += 1;
                        if old.is_some() {
                            batch.push(FileOp::Delete { rel: rel.clone() }, &mut stats)?;
                        }
                    }
                }
            }
        }
    }
    batch.flush()?;
    if !new_paths.is_empty() {
        let ignored = git_ignored(root, &new_paths);
        stats.files_skipped += ignored.len();
        // Only a reconcile scan indexes new files (one listing, same rules).
        needs_full = new_paths.iter().any(|p| !ignored.contains(p));
    }
    if needs_full {
        return Ok(UpdateOutcome::NeedsFullScan);
    }
    Ok(UpdateOutcome::Applied(stats))
}

/// Paths of `rels` that Git ignores (`git check-ignore -z --stdin`, one
/// batched call through the allowlisted git). Empty outside a Git work tree
/// or if git fails, in which case the reconcile scan decides.
pub fn git_ignored(root: &Path, rels: &[String]) -> HashSet<String> {
    use std::io::Write;
    let mut out = HashSet::new();
    let Ok(mut child) = Command::new(crate::platform::resolve_git_binary())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["check-ignore", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return out;
    };
    let mut input = Vec::new();
    for r in rels {
        input.extend_from_slice(r.as_bytes());
        input.push(0);
    }
    let writer = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        })
    });
    let Ok(result) = child.wait_with_output() else {
        return out;
    };
    if let Some(w) = writer {
        let _ = w.join();
    }
    // 0: some ignored, 1: none ignored, 128: not a repository / error.
    if result.status.code() != Some(0) {
        return out;
    }
    for part in result.stdout.split(|b| *b == 0) {
        if let Ok(s) = std::str::from_utf8(part) {
            if !s.is_empty() {
                out.insert(s.to_string());
            }
        }
    }
    out
}

/// `git rev-parse --verify HEAD`, or `None` outside Git / on an unborn branch.
pub fn head_oid(root: &Path) -> Option<String> {
    let out = Command::new(crate::platform::resolve_git_binary())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["rev-parse", "--verify", "--quiet", "HEAD"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let oid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !oid.is_empty() && oid.len() <= 64).then_some(oid)
}

/// Re-reads one file for packaging (SC-08 guard) under the same policy as
/// indexing: deny list (also on the symlink target), root containment,
/// size cap, binary and UTF-8 checks. Never reads a denied path.
pub fn read_text_checked(root: &Path, rel: &str) -> Result<String, SkipReason> {
    let path = match classify(root, rel) {
        Candidate::Skip(reason) => return Err(reason),
        Candidate::File { path, .. } => path,
    };
    let mut bytes = Vec::new();
    let read = fs::File::open(&path)
        .and_then(|f| f.take(MAX_INDEX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| SkipReason::Missing)?;
    if read as u64 > MAX_INDEX_FILE_BYTES {
        return Err(SkipReason::TooLarge);
    }
    if is_binary(&bytes) {
        return Err(SkipReason::Binary);
    }
    String::from_utf8(bytes).map_err(|_| SkipReason::Binary)
}
