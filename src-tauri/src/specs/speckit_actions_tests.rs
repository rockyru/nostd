//! SC-13 tests against the FAKE `specify` double in
//! `tests/fixtures/speckit-fake/specify`, injected by path (never through
//! production resolution).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::*;

struct Fx {
    _tmp: TempDir,
    root: PathBuf,
    bin: PathBuf,
}

impl Fx {
    fn mode(&self, m: &str) {
        fs::write(self.bin.parent().unwrap().join("mode"), m).unwrap();
    }
    fn argv_log(&self) -> String {
        fs::read_to_string(self.bin.parent().unwrap().join("argv.log")).unwrap_or_default()
    }
}

fn git(root: &Path, args: &[&str]) {
    let st = Command::new("git")
        .current_dir(root)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        st.status.success(),
        "{}",
        String::from_utf8_lossy(&st.stderr)
    );
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    let root = base.join("repo");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "hi\n").unwrap();
    git(&root, &["init", "-q"]);
    git(&root, &["add", "."]);
    git(&root, &["commit", "-qm", "init"]);
    let bindir = base.join("bin");
    fs::create_dir_all(&bindir).unwrap();
    let bin = bindir.join("specify");
    fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/speckit-fake/specify"),
        &bin,
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    Fx {
        _tmp: tmp,
        root,
        bin,
    }
}

fn init(key: &str) -> SpeckitAction {
    SpeckitAction::InitHere {
        integration: key.into(),
        force: false,
    }
}

fn run_now(id: &str) -> Result<ActionResult, AppError> {
    run("ws", id, Duration::from_secs(20), &AtomicBool::new(false))
}

#[test]
fn argv_is_exact_and_never_forced() {
    assert_eq!(
        build_argv(&init("claude")).unwrap(),
        ["init", "--here", "--integration", "claude"]
    );
    assert_eq!(
        build_argv(&SpeckitAction::IntegrationUpgrade {
            integration: "copilot".into(),
            force: false
        })
        .unwrap(),
        ["integration", "upgrade", "copilot"]
    );
    assert_eq!(
        build_argv(&SpeckitAction::IntegrationStatus).unwrap(),
        ["integration", "status"]
    );
    for bad in [
        "",
        "Claude",
        "a b",
        "--force",
        "-f",
        "x;y",
        &"a".repeat(33),
        "../x",
    ] {
        assert!(build_argv(&init(bad)).is_err(), "{bad:?} accepted");
    }
    assert!(build_argv(&SpeckitAction::InitHere {
        integration: "claude".into(),
        force: true
    })
    .is_err());
    assert!(build_argv(&SpeckitAction::IntegrationUpgrade {
        integration: "claude".into(),
        force: true
    })
    .is_err());
    // The serialized form refuses `force` too.
    let a: SpeckitAction =
        serde_json::from_str(r#"{"kind":"init_here","integration":"claude","force":true}"#)
            .unwrap();
    assert!(build_argv(&a).is_err());
}

#[test]
fn constitution_listed_for_init_only_when_absent() {
    let f = fx();
    assert!(affected_paths(&init("claude"), &f.root).contains(&CONSTITUTION.to_string()));
    fs::create_dir_all(f.root.join(".specify/memory")).unwrap();
    fs::write(f.root.join(CONSTITUTION), "# C\n").unwrap();
    assert!(!affected_paths(&init("claude"), &f.root).contains(&CONSTITUTION.to_string()));
    assert!(affected_paths(&SpeckitAction::IntegrationStatus, &f.root).is_empty());
}

#[test]
fn not_installed_disables_run() {
    let f = fx();
    let p = preview_root("ws", "r", &f.root, init("claude"), None).unwrap();
    assert!(p.blocked);
    assert!(p.binary.is_none());
    assert!(p
        .block_reason
        .unwrap()
        .contains("uv tool install specify-cli"));
    assert!(run_now(&p.preview_id).is_err());
}

#[test]
fn init_runs_and_verifies_artifacts() {
    let f = fx();
    f.mode("ok");
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    assert!(!p.blocked, "{:?}", p.block_reason);
    assert_eq!(
        p.argv,
        ["specify", "init", "--here", "--integration", "claude"]
    );
    let r = run_now(&p.preview_id).unwrap();
    assert!(r.success, "{}", r.message);
    assert_eq!(r.exit_code, Some(0));
    assert!(r.changed_paths.iter().any(|c| c.starts_with(".specify")));
    assert!(r.changed_paths.iter().any(|c| c.starts_with(".claude")));
    assert!(r.unexpected_paths.is_empty(), "{:?}", r.unexpected_paths);
    assert_eq!(
        f.argv_log().lines().next().unwrap(),
        "init --here --integration claude"
    );
    assert!(!f.argv_log().contains("--force"));
    // A preview is single-use.
    assert!(run_now(&p.preview_id).is_err());
}

#[test]
fn dirty_affected_path_blocks() {
    let f = fx();
    f.mode("ok");
    fs::create_dir_all(f.root.join(".claude/skills")).unwrap();
    fs::write(f.root.join(".claude/skills/mine.md"), "x\n").unwrap();
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    assert!(p.blocked);
    assert!(p
        .paths
        .iter()
        .any(|x| x.path == ".claude/skills/" && x.dirty && x.exists));
    assert!(run_now(&p.preview_id).is_err());
    assert_eq!(f.argv_log(), "");
    // Unrelated dirty files do not block.
    let f = fx();
    fs::write(f.root.join("README.md"), "changed\n").unwrap();
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    assert!(!p.blocked);
}

#[test]
fn dirty_state_change_after_preview_is_refused() {
    let f = fx();
    f.mode("ok");
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    fs::create_dir_all(f.root.join(".github/prompts")).unwrap();
    fs::write(f.root.join(".github/prompts/p.md"), "x\n").unwrap();
    assert!(matches!(run_now(&p.preview_id), Err(AppError::Conflict(_))));
    assert_eq!(f.argv_log(), "");
}

#[test]
fn expired_preview_is_refused() {
    let f = fx();
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    {
        let mut map = previews().lock().unwrap();
        let e = map.get_mut(&p.preview_id).unwrap();
        e.created = Instant::now()
            .checked_sub(PREVIEW_TTL + Duration::from_secs(1))
            .unwrap();
    }
    assert!(run_now(&p.preview_id).is_err());
    // Another workspace cannot run a preview.
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    assert!(run(
        "other",
        &p.preview_id,
        Duration::from_secs(5),
        &AtomicBool::new(false)
    )
    .is_err());
}

#[test]
fn exit_zero_without_artifacts_is_failure() {
    let f = fx();
    f.mode("noop");
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    let r = run_now(&p.preview_id).unwrap();
    assert_eq!(r.exit_code, Some(0));
    assert!(!r.success);
    assert!(r.message.contains("missing"));
    assert_eq!(r.verdict, LayoutVerdict::Unsupported);
}

#[test]
fn nonzero_exit_is_failure() {
    let f = fx();
    f.mode("fail");
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    let r = run_now(&p.preview_id).unwrap();
    assert!(!r.success);
    assert_eq!(r.exit_code, Some(1));
    assert!(r.output.contains("failure"));
}

#[test]
fn timeout_kills_the_run() {
    let f = fx();
    f.mode("sleep");
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    let started = Instant::now();
    let r = run(
        "ws",
        &p.preview_id,
        Duration::from_millis(300),
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(r.timed_out);
    assert!(!r.success);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn upgrade_and_status() {
    let f = fx();
    f.mode("ok");
    let p = preview_root("ws", "r", &f.root, init("claude"), Some(f.bin.clone())).unwrap();
    assert!(run_now(&p.preview_id).unwrap().success);
    git(&f.root, &["add", "."]);
    git(&f.root, &["commit", "-qm", "speckit"]);
    let up = SpeckitAction::IntegrationUpgrade {
        integration: "claude".into(),
        force: false,
    };
    let p = preview_root("ws", "r", &f.root, up, Some(f.bin.clone())).unwrap();
    assert!(!p.paths.iter().any(|x| x.path == CONSTITUTION));
    let r = run_now(&p.preview_id).unwrap();
    assert!(r.success, "{}", r.message);
    assert_eq!(r.changed_paths, [".specify/scripts/setup.sh"]);
    git(&f.root, &["commit", "-qam", "up"]);
    let p = preview_root(
        "ws",
        "r",
        &f.root,
        SpeckitAction::IntegrationStatus,
        Some(f.bin.clone()),
    )
    .unwrap();
    assert!(p.paths.is_empty());
    let r = run_now(&p.preview_id).unwrap();
    assert!(r.success, "{}", r.message);
    assert!(r.output.contains("status ok"));
    assert!(r.changed_paths.is_empty());
}

#[test]
fn not_a_git_repo_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(preview_root("ws", "r", tmp.path(), init("claude"), None).is_err());
}
