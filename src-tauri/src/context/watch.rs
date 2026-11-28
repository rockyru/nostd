//! Debounced `notify` watcher per indexed root, with a bounded queue.
//!
//! The app's `workspace/watcher.rs` watches only the one open folder and
//! feeds the file tree, so it cannot be subscribed to per repository; this
//! uses the same crate and ignore rules, one watcher per enabled root.

use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::context::indexer::MAX_PATHS_PER_UPDATE;
use crate::error::AppError;

/// Raw events buffered between the OS callback and the debouncer.
pub const WATCH_QUEUE_CAP: usize = 4_096;
const DEBOUNCE: Duration = Duration::from_millis(400);
/// A busy tree still flushes at least this often.
const MAX_WAIT: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(100);

/// Build and cache directories never worth an event.
const IGNORED_EVENT_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "coverage",
    "__pycache__",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
    ".pnpm-store",
    "vendor",
    ".git",
    ".DS_Store",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchBatch {
    Paths(Vec<String>),
    /// Queue overflow, too many paths, `.git/HEAD` moved (branch switch) or
    /// a `.gitignore` changed: only a reconcile scan is reliable.
    Reconcile,
}

enum Msg {
    Path(String),
    Reconcile,
}

/// Debounce state, separate from the thread so it can be tested.
#[derive(Default)]
struct Debouncer {
    pending: BTreeSet<String>,
    reconcile: bool,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Debouncer {
    fn push(&mut self, msg: Msg, now: Instant) {
        match msg {
            // Once a reconcile is due, individual paths add nothing.
            Msg::Path(p) if !self.reconcile => {
                self.pending.insert(p);
                if self.pending.len() > MAX_PATHS_PER_UPDATE {
                    self.set_reconcile();
                }
            }
            Msg::Path(_) => {}
            Msg::Reconcile => self.set_reconcile(),
        }
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    fn set_reconcile(&mut self) {
        self.reconcile = true;
        self.pending.clear();
    }

    fn poll(&mut self, now: Instant) -> Option<WatchBatch> {
        let (first, last) = (self.first?, self.last?);
        if now.duration_since(last) < DEBOUNCE && now.duration_since(first) < MAX_WAIT {
            return None;
        }
        let batch = if self.reconcile {
            WatchBatch::Reconcile
        } else if self.pending.is_empty() {
            *self = Self::default();
            return None;
        } else {
            WatchBatch::Paths(std::mem::take(&mut self.pending).into_iter().collect())
        };
        *self = Self::default();
        Some(batch)
    }
}

pub struct RootWatcher {
    _watcher: RecommendedWatcher,
    stop: Arc<AtomicBool>,
    join: Option<thread::JoinHandle<()>>,
}

impl Drop for RootWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn classify_event_path(root: &Path, path: &Path) -> Option<Msg> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = Vec::new();
    for c in rel.components() {
        match c {
            Component::Normal(p) => parts.push(p.to_str()?.to_string()),
            _ => return None,
        }
    }
    if parts.first().map(String::as_str) == Some(".git") {
        return (parts.len() == 2 && parts[1] == "HEAD").then_some(Msg::Reconcile);
    }
    if parts.is_empty()
        || parts
            .iter()
            .any(|p| IGNORED_EVENT_DIRS.contains(&p.as_str()) || p.starts_with(".nostd-tmp-"))
    {
        return None;
    }
    if parts.last().map(String::as_str) == Some(".gitignore") {
        return Some(Msg::Reconcile);
    }
    Some(Msg::Path(parts.join("/")))
}

pub fn spawn_root_watcher<F>(root: PathBuf, on_batch: F) -> Result<RootWatcher, AppError>
where
    F: Fn(WatchBatch) + Send + 'static,
{
    let (tx, rx) = mpsc::sync_channel::<Msg>(WATCH_QUEUE_CAP);
    let stop = Arc::new(AtomicBool::new(false));
    let overflow = Arc::new(AtomicBool::new(false));
    let cb_stop = Arc::clone(&stop);
    let cb_overflow = Arc::clone(&overflow);
    let cb_root = root.clone();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if cb_stop.load(Ordering::Relaxed) {
            return;
        }
        let event = match res {
            Ok(e) => e,
            // Backend errors (including kernel queue overflow) lose events.
            Err(_) => {
                cb_overflow.store(true, Ordering::Relaxed);
                return;
            }
        };
        if matches!(event.kind, EventKind::Access(_)) {
            return;
        }
        if event.need_rescan() {
            cb_overflow.store(true, Ordering::Relaxed);
        }
        for p in &event.paths {
            if let Some(msg) = classify_event_path(&cb_root, p) {
                if tx.try_send(msg).is_err() {
                    cb_overflow.store(true, Ordering::Relaxed);
                }
            }
        }
    })
    .map_err(|e| AppError::Io(format!("context watcher: {e}")))?;
    watcher
        .watch(&root, RecursiveMode::Recursive)
        .map_err(|e| AppError::Io(format!("context watcher: {e}")))?;

    let th_stop = Arc::clone(&stop);
    let join = thread::Builder::new()
        .name("nostd-context-watch".into())
        .spawn(move || {
            let mut deb = Debouncer::default();
            while !th_stop.load(Ordering::Relaxed) {
                match rx.recv_timeout(POLL) {
                    Ok(msg) => deb.push(msg, Instant::now()),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
                if overflow.swap(false, Ordering::Relaxed) {
                    deb.push(Msg::Reconcile, Instant::now());
                }
                if let Some(batch) = deb.poll(Instant::now()) {
                    on_batch(batch);
                }
            }
        })
        .map_err(|e| AppError::Io(format!("context watcher thread: {e}")))?;
    Ok(RootWatcher {
        _watcher: watcher,
        stop,
        join: Some(join),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_paths_head_and_ignored_dirs() {
        let root = Path::new("/r");
        assert!(matches!(
            classify_event_path(root, Path::new("/r/src/a.rs")),
            Some(Msg::Path(p)) if p == "src/a.rs"
        ));
        assert!(matches!(
            classify_event_path(root, Path::new("/r/.git/HEAD")),
            Some(Msg::Reconcile)
        ));
        assert!(matches!(
            classify_event_path(root, Path::new("/r/web/.gitignore")),
            Some(Msg::Reconcile)
        ));
        for dir in [
            "build",
            "out",
            "coverage",
            "__pycache__",
            ".next",
            ".nuxt",
            ".turbo",
            ".cache",
        ] {
            assert!(
                classify_event_path(root, &Path::new("/r/web").join(dir).join("x.js")).is_none()
            );
        }
        assert!(classify_event_path(root, Path::new("/r/.git/index")).is_none());
        assert!(classify_event_path(root, Path::new("/r/node_modules/x.js")).is_none());
        assert!(classify_event_path(root, Path::new("/elsewhere/a.rs")).is_none());
        assert!(classify_event_path(root, Path::new("/r")).is_none());
    }

    #[test]
    fn debouncer_waits_for_quiet_caps_wait_and_reconcile_clears_paths() {
        let t0 = Instant::now();
        let mut d = Debouncer::default();
        d.push(Msg::Path("a.rs".into()), t0);
        assert!(d.poll(t0 + Duration::from_millis(100)).is_none());
        assert_eq!(
            d.poll(t0 + DEBOUNCE),
            Some(WatchBatch::Paths(vec!["a.rs".into()]))
        );
        assert!(d.poll(t0 + DEBOUNCE * 2).is_none());

        // Continuous events still flush after MAX_WAIT.
        let mut d = Debouncer::default();
        let mut now = t0;
        let mut flushed = None;
        for i in 0..100 {
            now = t0 + Duration::from_millis(100 * i);
            d.push(Msg::Path(format!("f{i}.rs")), now);
            if let Some(b) = d.poll(now) {
                flushed = Some(now);
                assert!(matches!(b, WatchBatch::Paths(_)));
                break;
            }
        }
        assert!(flushed.is_some_and(|f| f.duration_since(t0) >= MAX_WAIT));
        let _ = now;

        // Reconcile drops pending paths and ignores later ones.
        let mut d = Debouncer::default();
        d.push(Msg::Path("a.rs".into()), t0);
        d.push(Msg::Reconcile, t0);
        d.push(Msg::Path("b.rs".into()), t0);
        assert!(d.pending.is_empty());
        assert_eq!(d.poll(t0 + DEBOUNCE), Some(WatchBatch::Reconcile));

        // Too many paths become a reconcile.
        let mut d = Debouncer::default();
        for i in 0..=MAX_PATHS_PER_UPDATE {
            d.push(Msg::Path(format!("p{i}")), t0);
        }
        assert!(d.reconcile && d.pending.is_empty());
    }
}
