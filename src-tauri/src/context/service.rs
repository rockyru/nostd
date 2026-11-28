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
/// Watcher-triggered reconcile scans run at most this often per root;
/// requests in between are merged into one deferred scan.
pub const RECONCILE_INTERVAL: Duration = Duration::from_secs(30);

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
    /// When each root's last full scan started.
    last_reconcile: HashMap<i64, Instant>,
    /// Roots with a deferred reconcile, by timer token.
    deferred: HashMap<i64, u64>,
    next_token: u64,
    shutdown: bool,
    /// SC-08: cancellation flags of running retrievals, by client op id.
    retrievals: HashMap<String, Arc<AtomicBool>>,
}

struct Shared {
    db: ContextDb,
    inner: Mutex<Inner>,
    changed: Condvar,
    sink: ProgressSink,
    max_workers: usize,
    reconcile_interval: Duration,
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
    /// Direct updates applied; a (rate-limited) reconcile scan must follow.
    NeedsReconcile,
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
        Self::with_options(db, sink, DEFAULT_WORKERS, RECONCILE_INTERVAL, None)
    }

    /// As [`Self::new`] with a custom reconcile rate limit (tests).
    pub fn with_reconcile_interval(db: ContextDb, sink: ProgressSink, interval: Duration) -> Self {
        Self::with_options(db, sink, DEFAULT_WORKERS, interval, None)
    }

    fn with_options(
        db: ContextDb,
        sink: ProgressSink,
        max_workers: usize,
        reconcile_interval: Duration,
        storage_warning: Option<String>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                db,
                inner: Mutex::new(Inner::default()),
                changed: Condvar::new(),
                sink,
                max_workers: max_workers.max(1),
                reconcile_interval,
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
                    RECONCILE_INTERVAL,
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
        spawn_workers(&self.shared, &mut inner);
        Ok(op_id)
    }

    /// Cancels every job of the operation. `false` if it is unknown or done.
    pub fn cancel(&self, op_id: &str) -> bool {
        let inner = self.shared.lock();
        if let Some(flag) = inner.retrievals.get(op_id) {
            flag.store(true, Ordering::SeqCst);
            return true;
        }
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
        self.shared.db.delete_packages_for_workspace(workspace_id)?;
        crate::context::memory::delete_all(&self.shared.db, workspace_id)?;
        self.remove_root_ids(&ids)
    }

    /// Registers a retrieval's cancellation flag under `op_id` (SC-08).
    /// A second retrieval with the same id replaces (and cancels) the first.
    pub(crate) fn register_retrieval(&self, op_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        let mut inner = self.shared.lock();
        if inner.shutdown {
            flag.store(true, Ordering::SeqCst);
        }
        if let Some(old) = inner
            .retrievals
            .insert(op_id.to_string(), Arc::clone(&flag))
        {
            old.store(true, Ordering::SeqCst);
        }
        flag
    }

    pub(crate) fn finish_retrieval(&self, op_id: &str, flag: &Arc<AtomicBool>) {
        let mut inner = self.shared.lock();
        if inner
            .retrievals
            .get(op_id)
            .is_some_and(|f| Arc::ptr_eq(f, flag))
        {
            inner.retrievals.remove(op_id);
        }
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

    /// Asks for a watcher-style (rate-limited) reconcile scan of an enabled
    /// root, as a `.gitignore` edit or branch switch would.
    pub fn request_reconcile(&self, workspace_id: &str, repo_id: &str) -> Result<(), AppError> {
        let Some(row) = self.shared.db.root(workspace_id, repo_id)? else {
            return Ok(());
        };
        if !row.enabled {
            return Ok(());
        }
        let info = RootInfo {
            root_id: row.id,
            workspace_id: row.workspace_id,
            repo_id: row.repo_id,
            root: PathBuf::from(row.canonical_root),
        };
        let mut inner = self.shared.lock();
        request_reconcile(&self.shared, &mut inner, &info);
        Ok(())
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
            for flag in inner.retrievals.values() {
                flag.store(true, Ordering::SeqCst);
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
            inner.deferred.remove(&root_id);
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
}

fn spawn_workers(shared: &Arc<Shared>, inner: &mut Inner) {
    while inner.workers < shared.max_workers && inner.workers < inner.queue.len() {
        let sh = Arc::clone(shared);
        let spawned = thread::Builder::new()
            .name("nostd-context-index".into())
            .spawn(move || worker(sh));
        match spawned {
            Ok(_) => inner.workers += 1,
            Err(_) => break,
        }
    }
}

/// Identity of a root for scheduling jobs.
#[derive(Clone)]
struct RootInfo {
    root_id: i64,
    workspace_id: String,
    repo_id: String,
    root: PathBuf,
}

impl RootInfo {
    fn of(job: &Job) -> Self {
        Self {
            root_id: job.root_id,
            workspace_id: job.workspace_id.clone(),
            repo_id: job.repo_id.clone(),
            root: job.root.clone(),
        }
    }
}

fn root_enabled(shared: &Shared, root_id: i64) -> bool {
    shared
        .db
        .root_by_id(root_id)
        .ok()
        .flatten()
        .is_some_and(|r| r.enabled)
}

fn busy(inner: &Inner, root_id: i64) -> bool {
    inner.running.contains_key(&root_id) || inner.queue.iter().any(|j| j.root_id == root_id)
}

fn enqueue_watch_job(inner: &mut Inner, info: &RootInfo, kind: JobKind) {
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
        root_id: info.root_id,
        workspace_id: info.workspace_id.clone(),
        repo_id: info.repo_id.clone(),
        root: info.root.clone(),
        kind,
        cancel,
        seq: Arc::new(AtomicU64::new(0)),
    });
}

/// Queues a reconcile scan now, or defers it until the root's rate limit
/// allows one. Requests while a job runs or a scan is deferred are merged.
fn request_reconcile(shared: &Arc<Shared>, inner: &mut Inner, info: &RootInfo) {
    if inner.shutdown {
        return;
    }
    if busy(inner, info.root_id) {
        inner.rescan.insert(info.root_id);
        return;
    }
    if inner.deferred.contains_key(&info.root_id) {
        return;
    }
    let now = Instant::now();
    let due = inner
        .last_reconcile
        .get(&info.root_id)
        .map(|t| *t + shared.reconcile_interval)
        .filter(|due| *due > now);
    let Some(due) = due else {
        enqueue_watch_job(inner, info, JobKind::Full { force: false });
        spawn_workers(shared, inner);
        return;
    };
    inner.next_token += 1;
    let token = inner.next_token;
    inner.deferred.insert(info.root_id, token);
    let weak = Arc::downgrade(shared);
    let info = info.clone();
    let _ = thread::Builder::new()
        .name("nostd-context-defer".into())
        .spawn(move || {
            thread::sleep(due - now);
            let Some(shared) = weak.upgrade() else {
                return;
            };
            let enabled = root_enabled(&shared, info.root_id);
            let mut inner = shared.lock();
            if inner.deferred.get(&info.root_id) != Some(&token) {
                return;
            }
            inner.deferred.remove(&info.root_id);
            if enabled {
                // The interval has passed, so this enqueues (or merges).
                inner.last_reconcile.remove(&info.root_id);
                request_reconcile(&shared, &mut inner, &info);
            }
        });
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
                    if matches!(job.kind, JobKind::Full { .. }) {
                        inner.last_reconcile.insert(job.root_id, Instant::now());
                    }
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
        let info = RootInfo::of(&job);
        // Still in `running`: `stop_root` sets `job.cancel` and waits for us.
        let enabled = root_enabled(&shared, job.root_id);
        let wants_watcher =
            end == JobEnd::Completed && enabled && !job.cancel.load(Ordering::SeqCst) && {
                let inner = shared.lock();
                !inner.shutdown && !inner.watchers.contains_key(&job.root_id)
            };
        // Spawned without holding the job mutex.
        let new_watcher = if wants_watcher {
            let weak = Arc::downgrade(&shared);
            let cb_info = info.clone();
            spawn_root_watcher(job.root.clone(), move |batch| {
                on_watch(&weak, &cb_info, batch)
            })
            .ok()
        } else {
            None
        };

        let mut inner = shared.lock();
        let canceled = job.cancel.load(Ordering::SeqCst);
        let mut discard = None;
        if let Some(w) = new_watcher {
            if !canceled && !inner.shutdown && !inner.watchers.contains_key(&job.root_id) {
                inner.watchers.insert(job.root_id, w);
            } else {
                discard = Some(w);
            }
        }
        inner.running.remove(&job.root_id);
        if let Some(op) = inner.ops.get_mut(&job.op_id) {
            op.jobs_left = op.jobs_left.saturating_sub(1);
            if op.jobs_left == 0 {
                inner.ops.remove(&job.op_id);
            }
        }
        let rescan = inner.rescan.remove(&job.root_id);
        if (rescan || end == JobEnd::NeedsReconcile) && enabled && !canceled && !inner.shutdown {
            request_reconcile(&shared, &mut inner, &info);
        }
        shared.changed.notify_all();
        drop(inner);
        // Outside the lock: dropping joins the watcher thread.
        drop(discard);
    }
}

fn on_watch(weak: &Weak<Shared>, info: &RootInfo, batch: WatchBatch) {
    let Some(shared) = weak.upgrade() else {
        return;
    };
    if !root_enabled(&shared, info.root_id) {
        return;
    }
    let mut inner = shared.lock();
    if inner.shutdown {
        return;
    }
    match batch {
        WatchBatch::Reconcile => request_reconcile(&shared, &mut inner, info),
        WatchBatch::Paths(_) if busy(&inner, info.root_id) => {
            inner.rescan.insert(info.root_id);
        }
        WatchBatch::Paths(p) => {
            enqueue_watch_job(&mut inner, info, JobKind::Paths(p));
            spawn_workers(&shared, &mut inner);
        }
    }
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
                Ok(UpdateOutcome::NeedsFullScan) => {
                    emit("updated", &empty, None, true);
                    return JobEnd::NeedsReconcile;
                }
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
