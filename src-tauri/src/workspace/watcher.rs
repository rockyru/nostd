use std::collections::BTreeSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;

use crate::error::AppError;
use crate::workspace::path_to_slash;

const IGNORED_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "dist",
    ".pnpm-store",
    "vendor",
];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFsEventPayload {
    pub paths: Vec<String>,
    pub kind: String,
}

struct WatcherHandle {
    _watcher: RecommendedWatcher,
    stop_flag: Arc<AtomicBool>,
    join_handle: Option<thread::JoinHandle<()>>,
}

impl Drop for WatcherHandle {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

#[derive(Default)]
pub struct WorkspaceWatcher {
    active: Mutex<Option<WatcherHandle>>,
}

impl WorkspaceWatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn watch<F>(&self, root: PathBuf, on_change: F) -> Result<(), AppError>
    where
        F: Fn(WorkspaceFsEventPayload) + Send + 'static,
    {
        self.stop();

        let canonical_root = fs::canonicalize(&root).map_err(|e| {
            AppError::Io(format!(
                "Failed canonicalizing watcher root {}: {e}",
                root.display()
            ))
        })?;
        let raw_root = root.clone();

        let (tx, rx) = mpsc::channel::<String>();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_watcher = Arc::clone(&stop_flag);
        let root_for_cb = canonical_root.clone();

        let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if stop_watcher.load(Ordering::SeqCst) {
                return;
            }
            let Ok(event) = res else {
                return;
            };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            for path in event.paths {
                if let Some(rel) = extract_watched_relative(&root_for_cb, &raw_root, &path) {
                    let _ = tx.send(rel);
                }
            }
        })
        .map_err(|e| AppError::Io(format!("Failed creating file watcher: {e}")))?;

        watcher
            .watch(&canonical_root, RecursiveMode::Recursive)
            .map_err(|e| {
                AppError::Io(format!(
                    "Failed starting file watcher on {}: {e}",
                    canonical_root.display()
                ))
            })?;

        let stop_debouncer = Arc::clone(&stop_flag);
        let join_handle = thread::Builder::new()
            .name("nostd-fs-watcher".into())
            .spawn(move || {
                let mut pending = BTreeSet::<String>::new();
                let mut last_event: Option<Instant> = None;

                while !stop_debouncer.load(Ordering::SeqCst) {
                    match rx.recv_timeout(Duration::from_millis(60)) {
                        Ok(rel) => {
                            pending.insert(rel);
                            last_event = Some(Instant::now());
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Some(ts) = last_event {
                                if ts.elapsed() >= Duration::from_millis(120) && !pending.is_empty()
                                {
                                    let batch: Vec<String> = pending.iter().cloned().collect();
                                    pending.clear();
                                    last_event = None;
                                    on_change(WorkspaceFsEventPayload {
                                        paths: batch,
                                        kind: "changed".into(),
                                    });
                                }
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            })
            .map_err(|e| AppError::Io(format!("Failed spawning watcher thread: {e}")))?;

        let mut guard = self
            .active
            .lock()
            .map_err(|_| AppError::Io("Watcher mutex poisoned".into()))?;
        *guard = Some(WatcherHandle {
            _watcher: watcher,
            stop_flag,
            join_handle: Some(join_handle),
        });

        Ok(())
    }

    pub fn stop(&self) {
        if let Ok(mut guard) = self.active.lock() {
            // Dropping WatcherHandle sets stop_flag, drops RecommendedWatcher, and joins thread.
            *guard = None;
        }
    }
}

fn extract_watched_relative(
    canonical_root: &Path,
    raw_root: &Path,
    candidate: &Path,
) -> Option<String> {
    let rel = candidate
        .strip_prefix(canonical_root)
        .ok()
        .or_else(|| candidate.strip_prefix(raw_root).ok())?;

    if rel.as_os_str().is_empty() {
        return None;
    }

    for component in rel.components() {
        if let Component::Normal(part) = component {
            let name = part.to_string_lossy();
            if IGNORED_DIRS.contains(&name.as_ref())
                || name == ".DS_Store"
                || name.starts_with(".nostd-tmp-")
            {
                return None;
            }
        }
    }

    Some(path_to_slash(rel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn watches_workspace_files_and_ignores_git_and_tmp_artifacts() {
        let dir = tempdir().expect("tempdir");
        let git_dir = dir.path().join(".git");
        fs::create_dir_all(&git_dir).expect("create .git");

        let watcher = WorkspaceWatcher::new();
        let (tx, rx) = mpsc::channel::<WorkspaceFsEventPayload>();

        watcher
            .watch(dir.path().to_path_buf(), move |payload| {
                let _ = tx.send(payload);
            })
            .expect("start watcher");

        // Give OS watcher brief settle time before creating test files
        thread::sleep(Duration::from_millis(150));

        fs::write(git_dir.join("HEAD"), "ref: refs/heads/main\n").expect("write git HEAD");
        fs::write(dir.path().join(".nostd-tmp-1234"), "tmp").expect("write tmp");
        fs::write(dir.path().join("notes.txt"), "hello watcher\n").expect("write notes.txt");

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_notes = false;
        while Instant::now() < deadline {
            if let Ok(ev) = rx.recv_timeout(Duration::from_millis(150)) {
                for p in &ev.paths {
                    assert!(
                        !p.starts_with(".git") && !p.starts_with(".nostd-tmp-"),
                        "ignored path should not be emitted: {p}"
                    );
                    if p == "notes.txt" {
                        saw_notes = true;
                    }
                }
                if saw_notes {
                    break;
                }
            }
        }

        watcher.stop();
        assert!(saw_notes, "expected watcher event for notes.txt");
    }
}
