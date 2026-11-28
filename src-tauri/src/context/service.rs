//! Index jobs, workers and watchers. No Tauri types: progress goes to an
//! injected callback (ADR 0003 §9).
//!
//! - Jobs run on at most [`DEFAULT_WORKERS`] plain threads, spawned on
//!   demand and exiting when the queue is empty (no idle work).
//! - A root never has two jobs: a second request while one is queued or
//!   running is coalesced (start returns the existing operation; watcher
//!   events schedule one reconcile scan after it).
//! - Every job has its own cancellation flag, checked per file.
//! - Watchers exist only for enabled roots that completed a scan in this
//!   session; they are dropped on disable, clear, removal and shutdown.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::context::db::{status, ContextDb};
use crate::context::indexer::{self, ScanOutcome, ScanStats, UpdateOutcome};
use crate::context::search::{self, ContextSearchHit};
use crate::context::watch::{spawn_root_watcher, RootWatcher, WatchBatch};
use crate::error::AppError;

pub const DEFAULT_WORKERS: usize = 2;
/// At most about five progress events per second per job.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// Longest wait for a running job to stop before clearing/removing its root.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// A repository root already resolved by the caller (`resolve_scope`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootRef {
    pub workspace_id: String,
    pub repo_id: String,
    pub canonical_root: PathBuf,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextProgress {
    pub op_id: String,
    /// Increases per operation; consumers drop out-of-order events.
    pub sequence: u64,
    pub workspace_id: String,
    pub repo_id: String,
    /// `indexing | updated | ready | canceled | failed`.
    pub phase: String,
    pub files_done: usize,
    pub files_total: usize,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextRepoStatus {
    pub repo_id: String,
    pub name: String,
    pub enabled: bool,
    /// `not_indexed | indexing | ready | stale | failed | canceled`.
    pub status: String,
    pub file_count: i64,
    pub chunk_count: i64,
    pub generation: i64,
    pub last_scan_ms: Option<i64>,
    pub message: Option<String>,
    /// Operation of the queued or running job, if any.
    pub op_id: Option<String>,
    pub queued: bool,
    pub files_done: usize,
    pub files_total: usize,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ContextIndexStatus {
    pub workspace_id: String,
    pub repos: Vec<ContextRepoStatus>,
    /// Set when `context.db` could not be opened and an in-memory index is
    /// used for this session instead.
    pub storage_warning: Option<String>,
}

pub type ProgressSink = Arc<dyn Fn(ContextProgress) + Send + Sync>;

#[derive(Debug, Clone)]
enum JobKind {
    Full { force: bool },
    Paths(Vec<String>),
}

struct Job {
    op_id: String,
    root_id: i64,
    workspace_id: String,
    repo_id: String,
    root: PathBuf,
    kind: JobKind,
    cancel: Arc<AtomicBool>,
    seq: Arc<AtomicU64>,
}

struct Running {
    op_id: String,
    cancel: Arc<AtomicBool>,
    done: usize,
    total: usize,
}

struct Op {
    cancels: Vec<Arc<AtomicBool>>,
    jobs_left: usize,
}

#[derive(Default)]
struct Inner {
    queue: VecDeque<Job>,
    running: HashMap<i64, Running>,
    ops: HashMap<String, Op>,
    workers: usize,
    rescan: HashSet<i64>,
    watchers: HashMap<i64, RootWatcher>,
    shutdown: bool,
}

struct Shared {
    db: ContextDb,
    inner: Mutex<Inner>,
    changed: Condvar,
    sink: ProgressSink,
    max_workers: usize,
    storage_warning: Option<String>,
}

#[derive(Clone)]
pub struct ContextService {
    shared: Arc<Shared>,
}

#[derive(Debug, PartialEq, Eq)]
enum JobEnd {
    Completed,
    Canceled,
    Failed,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panicking worker must not wedge the index; the state stays usable.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn new_op_id(prefix: &str) -> String {
    format!("{prefix}{}", uuid::Uuid::new_v4())
}

impl ContextService {
    pub fn new(db: ContextDb, sink: ProgressSink) -> Self {
        Self::with_options(db, sink, DEFAULT_WORKERS, None)
    }

    fn with_options(
        db: ContextDb,
        sink: ProgressSink,
        max_workers: usize,
        storage_warning: Option<String>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                db,
                inner: Mutex::new(Inner::default()),
                changed: Condvar::new(),
                sink,
                max_workers: max_workers.max(1),
                storage_warning,
            }),
        }
    }

    /// Opens `context.db`; if that fails the app still starts, with an
    /// in-memory index and a warning in every status response.
    pub fn open(path: &std::path::Path, sink: ProgressSink) -> Self {
        match ContextDb::open_path(path) {
            Ok(db) => Self::new(db, sink),
            Err(e) => {
                let db = ContextDb::open_in_memory().expect("in-memory SQLite");
                Self::with_options(
                    db,
                    sink,
                    DEFAULT_WORKERS,
                    Some(format!("context.db unavailable, index is not kept: {e}")),
                )
            }
        }
    }

    pub fn db(&self) -> &ContextDb {
        &self.shared.db
    }

    /// Status of `members` (`(repo_id, name)` of the workspace, in order).
    /// Rows of repositories no longer in the workspace are deleted first
    /// (lazy cleanup backing up the removal hooks).
    pub fn status(
        &self,
        workspace_id: &str,
        members: &[(String, String)],
    ) -> Result<ContextIndexStatus, AppError> {
        let keep: HashSet<&str> = members.iter().map(|(id, _)| id.as_str()).collect();
        let orphaned: Vec<i64> = self
            .shared
            .db
            .roots_for_workspace(workspace_id)?
            .into_iter()
            .filter(|r| !keep.contains(r.repo_id.as_str()))
            .map(|r| r.id)
            .collect();
        self.remove_root_ids(&orphaned)?;

        let mut repos = Vec::with_capacity(members.len());
        for (repo_id, name) in members {
            let row = self.shared.db.root(workspace_id, repo_id)?;
            let (file_count, chunk_count) = match &row {
                Some(r) => self.shared.db.counts(r.id)?,
                None => (0, 0),
            };
            let mut st = ContextRepoStatus {
                repo_id: repo_id.clone(),
                name: name.clone(),
                enabled: row.as_ref().is_some_and(|r| r.enabled),
                status: row
                    .as_ref()
                    .map(|r| r.status.clone())
                    .unwrap_or_else(|| status::NOT_INDEXED.into()),
                file_count,
                chunk_count,
                generation: row.as_ref().map(|r| r.generation).unwrap_or(0),
                last_scan_ms: row.as_ref().and_then(|r| r.last_scan_ms),
                message: row.as_ref().and_then(|r| r.message.clone()),
                op_id: None,
                queued: false,
                files_done: 0,
                files_total: 0,
            };
            if let Some(r) = &row {
                let inner = self.shared.lock();
                if let Some(run) = inner.running.get(&r.id) {
                    st.op_id = Some(run.op_id.clone());
                    st.files_done = run.done;
                    st.files_total = run.total;
                } else if let Some(job) = inner.queue.iter().find(|j| j.root_id == r.id) {
                    st.op_id = Some(job.op_id.clone());
                    st.queued = true;
                }
            }
            repos.push(st);
        }
        Ok(ContextIndexStatus {
            workspace_id: workspace_id.to_string(),
            repos,
            storage_warning: self.shared.storage_warning.clone(),
        })
    }

    /// Deletes roots whose `(workspace_id, repo_id)` is not in `valid`
    /// (startup cleanup after removals made while a hook failed).
    pub fn prune(&self, valid: &HashSet<(String, String)>) -> Result<(), AppError> {
        let orphaned: Vec<i64> = self
            .shared
            .db
            .all_roots()?
            .into_iter()
            .filter(|r| !valid.contains(&(r.workspace_id.clone(), r.repo_id.clone())))
            .map(|r| r.id)
            .collect();
        self.remove_root_ids(&orphaned)
    }

    /// Opt in (creates the root) or out. Opting in does not start indexing;
    /// opting out stops its job and watcher and excludes it from search but
    /// keeps rows until cleared.
    pub fn set_enabled(&self, root: &RootRef, enabled: bool) -> Result<(), AppError> {
        if enabled {
            let row = self.shared.db.ensure_root(
                &root.workspace_id,
                &root.repo_id,
                &root.canonical_root.to_string_lossy(),
            )?;
            return self.shared.db.set_enabled(row.id, true);
        }
        self.disable(&root.workspace_id, &root.repo_id)
    }

    pub fn disable(&self, workspace_id: &str, repo_id: &str) -> Result<(), AppError> {
        if let Some(row) = self.shared.db.root(workspace_id, repo_id)? {
            self.shared.db.set_enabled(row.id, false)?;
            self.stop_root(row.id);
            if row.status == status::INDEXING {
                self.shared.db.set_status(row.id, status::CANCELED, None)?;
            }
        }
        Ok(())
    }

    /// Queues a reconcile scan (a rebuild when `force`) of each root, which
    /// must be enabled. Returns the operation id.
    pub fn start(&self, roots: &[RootRef], force: bool) -> Result<String, AppError> {
        let mut rows = Vec::with_capacity(roots.len());
        for root in roots {
            let enabled = self
                .shared
                .db
                .root(&root.workspace_id, &root.repo_id)?
                .is_some_and(|r| r.enabled);
            if !enabled {
                return Err(AppError::InvalidInput(
                    "Context index is not enabled for this repository".into(),
                ));
            }
            let row = self.shared.db.ensure_root(
                &root.workspace_id,
                &root.repo_id,
                &root.canonical_root.to_string_lossy(),
            )?;
            rows.push((row.id, root.clone()));
        }
        let op_id = new_op_id("");
        let seq = Arc::new(AtomicU64::new(0));
        let mut inner = self.shared.lock();
        if inner.shutdown {
            return Err(AppError::Canceled);
        }
        let mut existing: Option<String> = None;
        let mut op = Op {
            cancels: Vec::new(),
            jobs_left: 0,
        };
        for (root_id, root) in rows {
            if let Some(run) = inner.running.get(&root_id) {
                existing.get_or_insert(run.op_id.clone());
                continue;
            }
            if let Some(j) = inner.queue.iter().find(|j| j.root_id == root_id) {
                existing.get_or_insert(j.op_id.clone());
                continue;
            }
            let cancel = Arc::new(AtomicBool::new(false));
            op.cancels.push(Arc::clone(&cancel));
            op.jobs_left += 1;
            inner.queue.push_back(Job {
                op_id: op_id.clone(),
                root_id,
                workspace_id: root.workspace_id,
                repo_id: root.repo_id,
                root: root.canonical_root,
                kind: JobKind::Full { force },
                cancel,
                seq: Arc::clone(&seq),
            });
        }
        if op.jobs_left == 0 {
            return existing.ok_or_else(|| AppError::InvalidInput("Nothing to index".into()));
        }
        inner.ops.insert(op_id.clone(), op);
        self.spawn_workers(&mut inner);
        Ok(op_id)
    }

    /// Cancels every job of the operation. `false` if it is unknown or done.
    pub fn cancel(&self, op_id: &str) -> bool {
        let inner = self.shared.lock();
        let Some(op) = inner.ops.get(op_id) else {
            return false;
        };
        // Queued jobs never start; workers report them as canceled.
        for c in &op.cancels {
            c.store(true, Ordering::SeqCst);
        }
        self.shared.changed.notify_all();
        true
    }

    /// Deletes the root's files and chunks (keeping the opt-in), then
    /// checkpoints the WAL.
    pub fn clear(&self, workspace_id: &str, repo_id: &str) -> Result<(), AppError> {
        if let Some(row) = self.shared.db.root(workspace_id, repo_id)? {
            self.stop_root(row.id);
            self.shared.db.clear_root(row.id)?;
        }
        Ok(())
    }

    /// Repository removed from a workspace: delete its root entirely.
    pub fn remove_repo(&self, workspace_id: &str, repo_id: &str) -> Result<(), AppError> {
        match self.shared.db.root(workspace_id, repo_id)? {
            Some(row) => self.remove_root_ids(&[row.id]),
            None => Ok(()),
        }
    }

    /// Workspace deleted: delete all of its roots.
    pub fn remove_workspace(&self, workspace_id: &str) -> Result<(), AppError> {
        let ids: Vec<i64> = self
            .shared
            .db
            .roots_for_workspace(workspace_id)?
            .into_iter()
            .map(|r| r.id)
            .collect();
        self.remove_root_ids(&ids)
    }

    fn remove_root_ids(&self, ids: &[i64]) -> Result<(), AppError> {
        for id in ids {
            self.stop_root(*id);
        }
        self.shared.db.delete_roots(ids)
    }

    /// Lexical search over the enabled roots of `repo_ids` in `workspace_id`.
    pub fn search(
        &self,
        workspace_id: &str,
        repo_ids: &[String],
        query: &str,
        limit: usize,
    ) -> Result<Vec<ContextSearchHit>, AppError> {
        let terms = search::query_terms(query);
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let mut root_ids = Vec::new();
        for repo in repo_ids {
            if let Some(r) = self.shared.db.root(workspace_id, repo)? {
                if r.enabled {
                    root_ids.push(r.id);
                }
            }
        }
        let rows = self.shared.db.search(
            workspace_id,
            &root_ids,
            &search::fts_expression(&terms),
            limit.clamp(1, search::MAX_SEARCH_LIMIT),
        )?;
        Ok(rows
            .into_iter()
            .map(|r| search::to_hit(r, &terms))
            .collect())
    }

    /// Waits until no job is queued or running. Returns `false` on timeout.
    pub fn wait_idle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut inner = self.shared.lock();
        while !(inner.queue.is_empty() && inner.running.is_empty() && inner.workers == 0) {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            inner = self
                .shared
                .changed
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        true
    }

    /// Whether a watcher is attached to the root (tests and diagnostics).
    pub fn is_watching(&self, workspace_id: &str, repo_id: &str) -> bool {
        let Ok(Some(row)) = self.shared.db.root(workspace_id, repo_id) else {
            return false;
        };
        self.shared.lock().watchers.contains_key(&row.id)
    }

    /// Cancels everything and drops watchers (app exit).
    pub fn shutdown(&self) {
        let watchers = {
            let mut inner = self.shared.lock();
            inner.shutdown = true;
            for job in &inner.queue {
                job.cancel.store(true, Ordering::SeqCst);
            }
            for run in inner.running.values() {
                run.cancel.store(true, Ordering::SeqCst);
            }
            std::mem::take(&mut inner.watchers)
        };
        drop(watchers);
        self.wait_idle(Duration::from_secs(2));
    }

    /// Cancels the root's queued or running job, drops its watcher and waits
    /// (bounded) for the job to stop.
    fn stop_root(&self, root_id: i64) {
        let watcher = {
            let mut inner = self.shared.lock();
            inner.rescan.remove(&root_id);
            for job in inner.queue.iter().filter(|j| j.root_id == root_id) {
                job.cancel.store(true, Ordering::SeqCst);
            }
            if let Some(run) = inner.running.get(&root_id) {
                run.cancel.store(true, Ordering::SeqCst);
            }
            inner.watchers.remove(&root_id)
        };
        // Dropped outside the lock: its thread may be waiting for it.
        drop(watcher);
        let deadline = Instant::now() + STOP_WAIT;
        let mut inner = self.shared.lock();
        while inner.running.contains_key(&root_id)
            || inner.queue.iter().any(|j| j.root_id == root_id)
        {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            inner = self
                .shared
                .changed
                .wait_timeout(inner, deadline - now)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    fn spawn_workers(&self, inner: &mut Inner) {
        while inner.workers < self.shared.max_workers && inner.workers < inner.queue.len() {
            let shared = Arc::clone(&self.shared);
            let spawned = thread::Builder::new()
                .name("nostd-context-index".into())
                .spawn(move || worker(shared));
            match spawned {
                Ok(_) => inner.workers += 1,
                Err(_) => break,
            }
        }
    }
}

fn worker(shared: Arc<Shared>) {
    loop {
        let job = {
            let mut inner = shared.lock();
            match inner.queue.pop_front() {
                Some(job) => {
                    inner.running.insert(
                        job.root_id,
                        Running {
                            op_id: job.op_id.clone(),
                            cancel: Arc::clone(&job.cancel),
                            done: 0,
                            total: 0,
                        },
                    );
                    job
                }
                None => {
                    inner.workers -= 1;
                    shared.changed.notify_all();
                    return;
                }
            }
        };

        let end = run_job(&shared, &job);

        let mut inner = shared.lock();
        inner.running.remove(&job.root_id);
        if let Some(op) = inner.ops.get_mut(&job.op_id) {
            op.jobs_left = op.jobs_left.saturating_sub(1);
            if op.jobs_left == 0 {
                inner.ops.remove(&job.op_id);
            }
        }
        let enabled = shared
            .db
            .root_by_id(job.root_id)
            .ok()
            .flatten()
            .is_some_and(|r| r.enabled);
        let rescan = inner.rescan.remove(&job.root_id);
        if end == JobEnd::Completed
            && enabled
            && !inner.shutdown
            && !inner.watchers.contains_key(&job.root_id)
        {
            let weak = Arc::downgrade(&shared);
            let (root_id, root) = (job.root_id, job.root.clone());
            let (ws, repo) = (job.workspace_id.clone(), job.repo_id.clone());
            let w_root = root.clone();
            if let Ok(w) = spawn_root_watcher(root, move |batch| {
                on_watch(&weak, root_id, &ws, &repo, &w_root, batch)
            }) {
                inner.watchers.insert(job.root_id, w);
            }
        }
        if rescan && enabled && end != JobEnd::Canceled && !inner.shutdown {
            enqueue_watch_job(&mut inner, &job, JobKind::Full { force: false });
        }
        shared.changed.notify_all();
    }
}

fn enqueue_watch_job(inner: &mut Inner, like: &Job, kind: JobKind) {
    let op_id = new_op_id("watch-");
    let cancel = Arc::new(AtomicBool::new(false));
    inner.ops.insert(
        op_id.clone(),
        Op {
            cancels: vec![Arc::clone(&cancel)],
            jobs_left: 1,
        },
    );
    inner.queue.push_back(Job {
        op_id,
        root_id: like.root_id,
        workspace_id: like.workspace_id.clone(),
        repo_id: like.repo_id.clone(),
        root: like.root.clone(),
        kind,
        cancel,
        seq: Arc::new(AtomicU64::new(0)),
    });
}

fn on_watch(
    weak: &Weak<Shared>,
    root_id: i64,
    workspace_id: &str,
    repo_id: &str,
    root: &std::path::Path,
    batch: WatchBatch,
) {
    let Some(shared) = weak.upgrade() else {
        return;
    };
    let enabled = shared
        .db
        .root_by_id(root_id)
        .ok()
        .flatten()
        .is_some_and(|r| r.enabled);
    if !enabled {
        return;
    }
    let mut inner = shared.lock();
    if inner.shutdown {
        return;
    }
    if inner.running.contains_key(&root_id) || inner.queue.iter().any(|j| j.root_id == root_id) {
        inner.rescan.insert(root_id);
        return;
    }
    let kind = match batch {
        WatchBatch::Paths(p) => JobKind::Paths(p),
        WatchBatch::Reconcile => JobKind::Full { force: false },
    };
    let like = Job {
        op_id: String::new(),
        root_id,
        workspace_id: workspace_id.to_string(),
        repo_id: repo_id.to_string(),
        root: root.to_path_buf(),
        kind: JobKind::Full { force: false },
        cancel: Arc::new(AtomicBool::new(false)),
        seq: Arc::new(AtomicU64::new(0)),
    };
    enqueue_watch_job(&mut inner, &like, kind);
    let svc = ContextService {
        shared: Arc::clone(&shared),
    };
    svc.spawn_workers(&mut inner);
}

fn run_job(shared: &Arc<Shared>, job: &Job) -> JobEnd {
    let mut last_emit: Option<Instant> = None;
    let mut emit = |phase: &str, stats: &ScanStats, message: Option<String>, force: bool| {
        if !force && last_emit.is_some_and(|t| t.elapsed() < PROGRESS_INTERVAL) {
            return;
        }
        last_emit = Some(Instant::now());
        if let Some(run) = shared.lock().running.get_mut(&job.root_id) {
            run.done = stats.files_done;
            run.total = stats.files_total;
        }
        (shared.sink)(ContextProgress {
            op_id: job.op_id.clone(),
            sequence: job.seq.fetch_add(1, Ordering::SeqCst) + 1,
            workspace_id: job.workspace_id.clone(),
            repo_id: job.repo_id.clone(),
            phase: phase.to_string(),
            files_done: stats.files_done,
            files_total: stats.files_total,
            message,
        });
    };
    let empty = ScanStats::default();
    let db = &shared.db;

    if job.cancel.load(Ordering::SeqCst) {
        if matches!(job.kind, JobKind::Full { .. }) {
            let _ = db.set_status(job.root_id, status::CANCELED, None);
        }
        emit("canceled", &empty, None, true);
        return JobEnd::Canceled;
    }
    // The folder must still be where it was resolved (moved or swapped for a
    // symlink since then: refuse).
    if std::fs::canonicalize(&job.root).ok().as_deref() != Some(job.root.as_path()) {
        let msg = "Repository folder moved or is unavailable".to_string();
        let _ = db.set_status(job.root_id, status::FAILED, Some(&msg));
        emit("failed", &empty, Some(msg), true);
        return JobEnd::Failed;
    }

    let force = match &job.kind {
        JobKind::Full { force } => *force,
        JobKind::Paths(rels) => {
            match indexer::update_paths(db, job.root_id, &job.root, rels, &job.cancel) {
                Ok(UpdateOutcome::Applied(stats)) => {
                    emit("updated", &stats, None, true);
                    return JobEnd::Completed;
                }
                Ok(UpdateOutcome::Canceled) => {
                    emit("canceled", &empty, None, true);
                    return JobEnd::Canceled;
                }
                Ok(UpdateOutcome::NeedsFullScan) => false,
                Err(e) => {
                    let msg = e.to_string();
                    let _ = db.set_status(job.root_id, status::STALE, Some(&msg));
                    emit("failed", &empty, Some(msg), true);
                    return JobEnd::Failed;
                }
            }
        }
    };

    let _ = db.set_status(job.root_id, status::INDEXING, None);
    emit("indexing", &empty, None, true);
    let head = indexer::head_oid(&job.root);
    let mut progress = |s: &ScanStats| emit("indexing", s, None, false);
    let outcome = indexer::full_scan(
        db,
        job.root_id,
        &job.root,
        &job.cancel,
        force,
        &mut progress,
    );
    match outcome {
        Ok(ScanOutcome::Completed(stats)) => {
            let note = stats
                .capped
                .then(|| "Index cap reached: some files were not indexed".to_string());
            if let Err(e) = db.finish_scan(job.root_id, head.as_deref(), note.as_deref()) {
                let msg = e.to_string();
                let _ = db.set_status(job.root_id, status::FAILED, Some(&msg));
                emit("failed", &stats, Some(msg), true);
                return JobEnd::Failed;
            }
            emit("ready", &stats, note, true);
            JobEnd::Completed
        }
        Ok(ScanOutcome::Canceled(stats)) => {
            let _ = db.set_status(job.root_id, status::CANCELED, None);
            emit("canceled", &stats, None, true);
            JobEnd::Canceled
        }
        Err(e) => {
            let msg = e.to_string();
            let _ = db.set_status(job.root_id, status::FAILED, Some(&msg));
            emit("failed", &empty, Some(msg), true);
            JobEnd::Failed
        }
    }
}
