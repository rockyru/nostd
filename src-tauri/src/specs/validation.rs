//! Per-repository validation commands (SC-10).
//!
//! Commands come from the repository's `nostd.yaml` (untrusted; parsed by
//! `workspace::validation_config`). Every run is an explicit user action:
//! the UI shows the exact argv, the backend re-reads the file and refuses
//! the run if the argv differs. The program is resolved from fixed
//! locations for allowlisted names only; arguments are passed to the OS
//! untouched (no shell, no expansion). The child runs in its own process
//! group with stdin closed and a minimal environment (no tokens from the
//! app's environment), under a timeout; on timeout or cancel the whole
//! group is killed. Output keeps the last 64 KiB, redacted.

use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::agents::redaction::redact_secrets;
use crate::error::AppError;
use crate::workspace::validation_config::{
    parse_validation_commands, ValidationCommand, ValidationConfig, ALLOWED_PROGRAMS,
};

/// Output kept per run (tail).
pub const MAX_RUN_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;
/// Grace period between SIGTERM and SIGKILL of the group.
const KILL_GRACE: Duration = Duration::from_millis(1_500);

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeclaredCommand {
    #[serde(flatten)]
    pub command: ValidationCommand,
    /// The program was found in a known location.
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepoValidation {
    pub repo_id: String,
    pub config_found: bool,
    pub commands: Vec<DeclaredCommand>,
    pub rejected: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutcome {
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub canceled: bool,
    /// Last [`MAX_RUN_OUTPUT_BYTES`] of stdout + stderr, redacted.
    pub output: String,
    pub duration_ms: u64,
    /// Set when output collection was cut short (a detached process kept
    /// the pipe open).
    pub note: Option<String>,
}

/// Time the reader threads get after the process group is gone.
const READER_LIMIT: Duration = Duration::from_secs(2);

/// `nostd.yaml` of a repository root (`None` when absent or unreadable).
pub fn read_config(root: &Path) -> Option<ValidationConfig> {
    let path = root.join("nostd.yaml");
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(&path).ok()?;
    Some(parse_validation_commands(&text))
}

pub fn repo_validation(repo_id: &str, root: &Path) -> RepoValidation {
    match read_config(root) {
        None => RepoValidation {
            repo_id: repo_id.into(),
            config_found: false,
            commands: Vec::new(),
            rejected: Vec::new(),
        },
        Some(cfg) => RepoValidation {
            repo_id: repo_id.into(),
            config_found: true,
            commands: cfg
                .commands
                .into_iter()
                .map(|c| DeclaredCommand {
                    available: resolve_program(&c.run[0]).is_some(),
                    command: c,
                })
                .collect(),
            rejected: cfg.rejected,
        },
    }
}

fn node_bin_dir() -> Option<PathBuf> {
    let node = crate::platform::resolve_node_binary();
    node.is_file()
        .then(|| node.parent().map(Path::to_path_buf))
        .flatten()
}

/// Known locations of an allowlisted program; never a path from the file.
pub fn resolve_program(name: &str) -> Option<PathBuf> {
    if !ALLOWED_PROGRAMS.contains(&name) {
        return None;
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(home) = crate::platform::user_home_dir() {
        for d in [
            ".cargo/bin",
            "Library/pnpm",
            ".local/share/pnpm",
            ".volta/bin",
            "go/bin",
        ] {
            dirs.push(home.join(d));
        }
    }
    if let Some(d) = node_bin_dir() {
        dirs.push(d);
    }
    for d in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/local/go/bin",
        "/usr/bin",
        "/bin",
    ] {
        dirs.push(PathBuf::from(d));
    }
    let unix: Vec<String> = dirs
        .iter()
        .map(|d| d.join(name).to_string_lossy().into_owned())
        .collect();
    let unix: Vec<&str> = unix.iter().map(String::as_str).collect();
    crate::platform::resolve_allowlisted_binary(name, &unix, &[], true)
}

/// `PATH` for the child: the program's own directory, Node's, then the
/// usual system directories.
pub fn child_path(program: &Path) -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(p) = program.parent() {
        dirs.push(p.to_path_buf());
    }
    if let Some(d) = node_bin_dir() {
        dirs.push(d);
    }
    if let Some(home) = crate::platform::user_home_dir() {
        dirs.push(home.join(".cargo/bin"));
    }
    for d in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        dirs.push(PathBuf::from(d));
    }
    dirs.dedup();
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Running validation ops, for cancellation.
fn ops() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static OPS: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    OPS.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn register_op(op_id: &str) -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    ops()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(op_id.to_string(), Arc::clone(&flag));
    flag
}

pub fn finish_op(op_id: &str) {
    ops()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(op_id);
}

/// `true` if the op was running.
pub fn cancel_op(op_id: &str) -> bool {
    match ops().lock().unwrap_or_else(|e| e.into_inner()).get(op_id) {
        Some(f) => {
            f.store(true, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

fn push_tail(buf: &Mutex<VecDeque<u8>>, chunk: &[u8]) {
    let mut b = buf.lock().unwrap_or_else(|e| e.into_inner());
    b.extend(chunk);
    let over = b.len().saturating_sub(MAX_RUN_OUTPUT_BYTES);
    if over > 0 {
        b.drain(..over);
    }
}

/// Runs `program args` in `cwd` (no shell) with a timeout and cancel flag.
/// The environment is cleared except `PATH` (= `path`), `HOME`, `USER`,
/// `LANG`, `TMPDIR` and `TERM=dumb`.
pub fn run_argv(
    program: &Path,
    args: &[String],
    cwd: &Path,
    path: &OsString,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<RunOutcome, AppError> {
    let started = Instant::now();
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", path)
        .env("TERM", "dumb")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "HOME",
        "USER",
        "LANG",
        "TMPDIR",
        "SystemRoot",
        "USERPROFILE",
    ] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| AppError::Io(format!("Could not start {}: {e}", program.display())))?;
    let buf = Arc::new(Mutex::new(VecDeque::<u8>::new()));
    let mut readers = Vec::new();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    struct DoneOnDrop(std::sync::mpsc::Sender<()>);
    impl Drop for DoneOnDrop {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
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
        let buf = Arc::clone(&buf);
        let done = done_tx.clone();
        readers.push(std::thread::spawn(move || {
            let _done = DoneOnDrop(done);
            let mut pipe = pipe;
            let mut chunk = [0u8; 8192];
            loop {
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => push_tail(&buf, &chunk[..n]),
                }
            }
        }));
    }
    let deadline = started + timeout;
    let mut timed_out = false;
    let mut canceled = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if cancel.load(Ordering::Relaxed) {
                    canceled = true;
                } else if Instant::now() >= deadline {
                    timed_out = true;
                }
                if canceled || timed_out {
                    break None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => break None,
        }
    };
    let status = match status {
        Some(st) => {
            // The program exited; anything it left behind in its group goes too.
            crate::platform::terminate_process_group(child.id(), true);
            Some(st)
        }
        None => {
            crate::platform::terminate_process_group(child.id(), false);
            let grace = Instant::now() + KILL_GRACE;
            let mut st = None;
            while Instant::now() < grace {
                if let Ok(Some(s)) = child.try_wait() {
                    st = Some(s);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            crate::platform::terminate_process_group(child.id(), true);
            let _ = child.kill();
            st.or_else(|| child.wait().ok())
        }
    };
    drop(done_tx);
    // A process that left the group (setsid / nohup + setsid) can keep the
    // pipes open forever: wait at most READER_LIMIT, then detach.
    let limit = Instant::now() + READER_LIMIT;
    let mut finished = 0usize;
    let total = readers.len();
    while finished < total {
        let left = limit.saturating_duration_since(Instant::now());
        match done_rx.recv_timeout(left) {
            Ok(()) => finished += 1,
            Err(_) => break,
        }
    }
    let note = if finished < total {
        drop(readers);
        Some(
            "Output may be incomplete: a process outside the command's group kept the output open"
                .to_string(),
        )
    } else {
        for r in readers {
            let _ = r.join();
        }
        None
    };
    let (bytes, truncated): (Vec<u8>, bool) = {
        let b = buf.lock().unwrap_or_else(|e| e.into_inner());
        (b.iter().copied().collect(), b.len() >= MAX_RUN_OUTPUT_BYTES)
    };
    // Cut a truncated head at a line boundary first, then redact, so a
    // secret is never split into an unrecognisable fragment.
    let bytes = if truncated {
        match bytes.iter().position(|&c| c == b'\n') {
            Some(i) => bytes[i + 1..].to_vec(),
            None => Vec::new(),
        }
    } else {
        bytes
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut output = redact_secrets(&text);
    if output.len() > MAX_RUN_OUTPUT_BYTES {
        let mut start = output.len() - MAX_RUN_OUTPUT_BYTES;
        while !output.is_char_boundary(start) {
            start += 1;
        }
        output = output[start..].to_string();
    }
    Ok(RunOutcome {
        exit_code: if timed_out || canceled {
            None
        } else {
            status.and_then(|s| s.code())
        },
        timed_out,
        canceled,
        output,
        duration_ms: started.elapsed().as_millis() as u64,
        note,
    })
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ValidationRunResult {
    pub argv: Vec<String>,
    /// `repo_root` or `run_worktree`.
    pub location: String,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub canceled: bool,
    pub result: crate::storage::EvidenceResult,
    pub duration_ms: u64,
    pub output: String,
    pub evidence: Vec<crate::storage::EvidenceRow>,
}

/// What the user confirmed in the UI.
#[derive(Debug, Clone)]
pub struct ValidationRunRequest {
    pub workspace_id: String,
    pub spec_id: String,
    pub repo_id: String,
    pub command_id: String,
    /// The argv shown to the user; the run is refused if the file changed.
    pub expected_argv: Vec<String>,
    pub criterion_keys: Vec<String>,
    pub task_id: Option<String>,
    pub run_id: Option<String>,
}

/// Runs one declared command after the user's click and records evidence.
/// `workdir` is the task run's worktree (already checked to belong to the
/// repository) or `None` for the repository root.
pub fn run_validation(
    storage: &crate::storage::StorageService,
    req: &ValidationRunRequest,
    workdir: Option<PathBuf>,
    cancel: &AtomicBool,
) -> Result<ValidationRunResult, AppError> {
    use crate::storage::{EvidenceInput, EvidenceKind, EvidenceResult};
    let now = super::traceability::spec_now(storage, &req.workspace_id, &req.spec_id)?;
    now.check_criteria(&req.criterion_keys)?;
    let spec_hash = now.require_hash()?.to_string();
    let resolved = crate::workspace::scope::resolve_scope(
        storage,
        &crate::workspace::scope::RepoScope {
            workspace_id: req.workspace_id.clone(),
            repo_ids: vec![req.repo_id.clone()],
            ..Default::default()
        },
    )?;
    let root = resolved
        .repos
        .first()
        .map(|r| r.canonical_root.clone())
        .ok_or_else(|| AppError::NotFound(format!("Repository {}", req.repo_id)))?;
    let cfg = read_config(&root)
        .ok_or_else(|| AppError::NotFound("nostd.yaml with a validation section".into()))?;
    let cmd = cfg
        .commands
        .iter()
        .find(|c| c.id == req.command_id)
        .ok_or_else(|| {
            AppError::NotFound(format!(
                "Validation command {}",
                req.command_id.chars().take(32).collect::<String>()
            ))
        })?;
    if cmd.run != req.expected_argv {
        return Err(AppError::Conflict(
            "nostd.yaml changed since the command was shown; review it again".into(),
        ));
    }
    let program = resolve_program(&cmd.run[0]).ok_or_else(|| {
        AppError::NotFound(format!(
            "{} is not installed in a known location",
            cmd.run[0]
        ))
    })?;
    let (dir, location, stored_location) = match workdir {
        Some(d) => {
            let p = d.to_string_lossy().into_owned();
            (d, "run_worktree", Some(p))
        }
        None => (root, "repo_root", None),
    };
    let tree_id = crate::git::review_tree_id(&dir, crate::git::ReviewDiffScope::WorkingTree).ok();
    let outcome = run_argv(
        &program,
        &cmd.run[1..],
        &dir,
        &child_path(&program),
        Duration::from_secs(cmd.timeout_s as u64),
        cancel,
    );
    let (result, outcome) = match outcome {
        Ok(o) => {
            let r = match o.exit_code {
                Some(0) => EvidenceResult::Pass,
                Some(_) => EvidenceResult::Fail,
                None => EvidenceResult::Error,
            };
            (r, o)
        }
        Err(e) => (
            EvidenceResult::Error,
            RunOutcome {
                exit_code: None,
                timed_out: false,
                canceled: false,
                output: redact_secrets(&e.to_string()),
                duration_ms: 0,
                note: None,
            },
        ),
    };
    let mut notes: Vec<String> = Vec::new();
    if outcome.timed_out {
        notes.push(format!("Timed out after {} s", cmd.timeout_s));
    } else if outcome.canceled {
        notes.push("Canceled".to_string());
    }
    if let Some(n) = &outcome.note {
        notes.push(n.clone());
    }
    let note = (!notes.is_empty()).then(|| notes.join("; "));
    let evidence = storage.insert_evidence(&EvidenceInput {
        spec_id: req.spec_id.clone(),
        task_id: req.task_id.clone(),
        criterion_keys: req.criterion_keys.clone(),
        requirement_key: None,
        repo_id: req.repo_id.clone(),
        run_id: req.run_id.clone(),
        kind: EvidenceKind::ValidationCommand,
        command_id: Some(cmd.id.clone()),
        result,
        tree_id,
        spec_revision_hash: spec_hash,
        output: Some(outcome.output.clone()),
        note,
        recorded_by: "local_user".into(),
        location: stored_location,
    })?;
    Ok(ValidationRunResult {
        argv: cmd.run.clone(),
        location: location.into(),
        exit_code: outcome.exit_code,
        timed_out: outcome.timed_out,
        canceled: outcome.canceled,
        result,
        duration_ms: outcome.duration_ms,
        output: outcome.output,
        evidence,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh() -> PathBuf {
        PathBuf::from("/bin/sh")
    }

    #[test]
    fn argv_is_never_interpolated() {
        let dir = tempfile::tempdir().unwrap();
        let args: Vec<String> = [
            "-c",
            "printf '%s|' \"$@\"",
            "x",
            "$HOME",
            "a;b",
            "`id`",
            "$(id)",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let out = run_argv(
            &sh(),
            &args,
            dir.path(),
            &child_path(&sh()),
            Duration::from_secs(10),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert_eq!(out.output, "$HOME|a;b|`id`|$(id)|");
    }

    #[test]
    fn timeout_kills_the_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let pidfile = dir.path().join("child.pid");
        let script = format!("sleep 30 & echo $! > {}; wait", pidfile.display());
        let started = Instant::now();
        let out = run_argv(
            &sh(),
            &["-c".into(), script],
            dir.path(),
            &child_path(&sh()),
            Duration::from_millis(300),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(out.timed_out);
        assert_eq!(out.exit_code, None);
        assert!(started.elapsed() < Duration::from_secs(10));
        let pid: i32 = std::fs::read_to_string(&pidfile)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // The grandchild in the same group is gone (or a zombie being reaped).
        std::thread::sleep(Duration::from_millis(200));
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        let zombie = std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().starts_with('Z'))
            .unwrap_or(false);
        assert!(!alive || zombie, "grandchild {pid} survived the timeout");
    }

    #[test]
    fn cancel_stops_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let flag = register_op("test-op");
        assert!(cancel_op("test-op"));
        let out = run_argv(
            &sh(),
            &["-c".into(), "sleep 30".into()],
            dir.path(),
            &child_path(&sh()),
            Duration::from_secs(30),
            &flag,
        )
        .unwrap();
        finish_op("test-op");
        assert!(out.canceled);
        assert!(!cancel_op("test-op"));
    }

    #[test]
    fn output_is_bounded_and_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let secret = ["gh", "p_", "abcdefghijklmnop", "qrstuvwxyz0123456789"].concat();
        let script = format!(
            "i=0; while [ $i -lt 3000 ]; do echo line-$i-padding-padding-padding; i=$((i+1)); done; echo token={secret}"
        );
        let out = run_argv(
            &sh(),
            &["-c".into(), script],
            dir.path(),
            &child_path(&sh()),
            Duration::from_secs(20),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(out.output.len() <= MAX_RUN_OUTPUT_BYTES);
        assert!(!out.output.contains(&secret));
        assert!(!out.output.contains("line-0-"));
        assert!(out.output.contains("line-2999-"));
    }

    #[test]
    fn detached_child_holding_the_pipe_does_not_hang_the_run() {
        let Some(py) = resolve_program("python3") else {
            eprintln!("python3 not found; skipping");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        // The grandchild leaves the process group (setsid) and keeps stdout.
        let script = format!(
            "{} -c 'import os,time; os.setsid(); time.sleep(20)' & sleep 1; echo started",
            py.display()
        );
        let started = Instant::now();
        let out = run_argv(
            &sh(),
            &["-c".into(), script],
            dir.path(),
            &child_path(&sh()),
            Duration::from_secs(10),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "{:?}",
            started.elapsed()
        );
        assert_eq!(out.exit_code, Some(0));
        assert!(out.output.contains("started"));
        assert!(out.note.as_deref().unwrap_or("").contains("incomplete"));
    }

    #[test]
    fn programs_resolve_only_from_the_allowlist() {
        assert!(resolve_program("sh").is_none());
        assert!(resolve_program("/bin/sh").is_none());
        assert!(resolve_program("../pnpm").is_none());
    }

    #[test]
    fn environment_is_minimal() {
        let dir = tempfile::tempdir().unwrap();
        let out = run_argv(
            &sh(),
            &["-c".into(), "env".into()],
            dir.path(),
            &child_path(&sh()),
            Duration::from_secs(10),
            &AtomicBool::new(false),
        )
        .unwrap();
        for line in out.output.lines() {
            let key = line.split('=').next().unwrap_or("");
            assert!(
                ["PATH", "HOME", "USER", "LANG", "TMPDIR", "TERM", "PWD", "SHLVL", "_", "OLDPWD"]
                    .contains(&key),
                "unexpected env {key}"
            );
        }
    }
}
