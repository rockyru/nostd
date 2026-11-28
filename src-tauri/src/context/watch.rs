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
const POLL: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchBatch {
    Paths(Vec<String>),
    /// Queue overflow, too many paths, or `.git/HEAD` moved (branch switch):
    /// only a reconcile scan is reliable.
    Reconcile,
}

enum Msg {
    Path(String),
    Head,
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
        return (parts.len() == 2 && parts[1] == "HEAD").then_some(Msg::Head);
    }
    if parts.is_empty()
        || parts.iter().any(|p| {
            matches!(
                p.as_str(),
                "node_modules"
                    | "target"
                    | "dist"
                    | ".pnpm-store"
                    | "vendor"
                    | ".git"
                    | ".DS_Store"
            ) || p.starts_with(".nostd-tmp-")
        })
    {
        return None;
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
            let mut pending = BTreeSet::<String>::new();
            let mut reconcile = false;
            let mut last: Option<Instant> = None;
            while !th_stop.load(Ordering::Relaxed) {
                match rx.recv_timeout(POLL) {
                    Ok(Msg::Path(p)) => {
                        pending.insert(p);
                        last = Some(Instant::now());
                    }
                    Ok(Msg::Head) => {
                        reconcile = true;
                        last = Some(Instant::now());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
                if overflow.swap(false, Ordering::Relaxed) {
                    reconcile = true;
                    last = Some(Instant::now());
                }
                if pending.len() > MAX_PATHS_PER_UPDATE {
                    reconcile = true;
                }
                let quiet = last.is_some_and(|t| t.elapsed() >= DEBOUNCE);
                if quiet && (reconcile || !pending.is_empty()) {
                    if reconcile {
                        on_batch(WatchBatch::Reconcile);
                    } else {
                        on_batch(WatchBatch::Paths(pending.iter().cloned().collect()));
                    }
                    pending.clear();
                    reconcile = false;
                    last = None;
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
            Some(Msg::Head)
        ));
        assert!(classify_event_path(root, Path::new("/r/.git/index")).is_none());
        assert!(classify_event_path(root, Path::new("/r/node_modules/x.js")).is_none());
        assert!(classify_event_path(root, Path::new("/elsewhere/a.rs")).is_none());
        assert!(classify_event_path(root, Path::new("/r")).is_none());
    }
}
