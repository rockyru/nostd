//! Index behaviour tests on real temp folders (and Git repos).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::db::{status, ContextDb};
use super::indexer::{
    enumerate_with, full_scan, scan_listed, update_paths, Lister, ScanOutcome, UpdateOutcome,
};
use super::service::{ContextProgress, ContextService, RootRef};

fn canon_tmp() -> (TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    (tmp, root)
}

fn write(root: &Path, rel: &str, body: impl AsRef<[u8]>) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn run_git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "user.name=nostd-test",
            "-c",
            "user.email=test@nostd.local",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

type Events = Arc<Mutex<Vec<ContextProgress>>>;

fn service() -> (ContextService, Events) {
    let events: Events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    // Short reconcile rate limit so watcher-driven scans run within tests.
    let svc = ContextService::with_reconcile_interval(
        ContextDb::open_in_memory().unwrap(),
        Arc::new(move |p| sink.lock().unwrap().push(p)),
        Duration::from_millis(300),
    );
    (svc, events)
}

fn root_ref(ws: &str, repo: &str, root: &Path) -> RootRef {
    RootRef {
        workspace_id: ws.into(),
        repo_id: repo.into(),
        canonical_root: root.to_path_buf(),
    }
}

fn index(svc: &ContextService, r: &RootRef) {
    svc.set_enabled(r, true).unwrap();
    svc.start(std::slice::from_ref(r), false).unwrap();
    assert!(svc.wait_idle(Duration::from_secs(30)), "index timed out");
}

fn paths_for(svc: &ContextService, ws: &str, repo: &str, q: &str) -> Vec<String> {
    let mut v: Vec<String> = svc
        .search(ws, &[repo.to_string()], q, 50)
        .unwrap()
        .into_iter()
        .map(|h| h.relative_path)
        .collect();
    v.dedup();
    v
}

fn db_scan(db: &ContextDb, root_id: i64, root: &Path) -> super::indexer::ScanStats {
    match full_scan(
        db,
        root_id,
        root,
        &AtomicBool::new(false),
        false,
        &mut |_| {},
    )
    .unwrap()
    {
        ScanOutcome::Completed(s) => s,
        ScanOutcome::Canceled(_) => panic!("unexpected cancel"),
    }
}

#[test]
fn env_and_secrets_are_never_indexed_even_when_named_explicitly() {
    let (_t, root) = canon_tmp();
    write(&root, "src/app.ts", "export const visible = 'plainword';\n");
    write(&root, ".env", "API_KEY=secretwordenv\n");
    write(&root, "apps/web/.env.local", "TOKEN=secretwordlocal\n");
    write(&root, "certs/server.pem", "secretwordpem\n");
    write(&root, ".npmrc", "//registry/:_authToken=secretwordnpm\n");
    write(&root, ".codex/auth.json", "{\"t\":\"secretwordauth\"}\n");
    write(
        &root,
        "infra/prod.tfvars",
        "db_password = \"secretwordtf\"\n",
    );
    // A .gitignore negation cannot re-include a denied file.
    write(&root, ".gitignore", "!.env\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.join(".env"), root.join("notes.txt")).unwrap();
    // Track every secret, so the Git lister really hands them to the policy.
    run_git(&root, &["init", "-q"]);
    run_git(&root, &["add", "-f", "."]);
    run_git(&root, &["commit", "-q", "-m", "secrets"]);

    let (svc, _) = service();
    let r = root_ref("w", "r", &root);
    svc.set_enabled(&r, true).unwrap();
    let row = svc.db().root("w", "r").unwrap().unwrap();
    let listed = enumerate_with(&root, &AtomicBool::new(false), Lister::Git).unwrap();
    for tracked in [".env", "apps/web/.env.local", "certs/server.pem", ".npmrc"] {
        assert!(
            listed.0.iter().any(|p| p == tracked),
            "{tracked} not listed"
        );
    }
    let out = scan_listed(
        svc.db(),
        row.id,
        &root,
        listed,
        &AtomicBool::new(false),
        false,
        &mut |_| {},
    )
    .unwrap();
    assert!(matches!(out, ScanOutcome::Completed(_)));
    assert_eq!(paths_for(&svc, "w", "r", "plainword"), vec!["src/app.ts"]);
    assert!(paths_for(&svc, "w", "r", "secretwordtf").is_empty());

    // Explicitly naming them (as a watcher event would) changes nothing.
    let explicit: Vec<String> = [
        ".env",
        "apps/web/.env.local",
        "certs/server.pem",
        ".npmrc",
        ".codex/auth.json",
        "notes.txt",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let out = update_paths(svc.db(), row.id, &root, &explicit, &AtomicBool::new(false)).unwrap();
    assert!(matches!(out, UpdateOutcome::Applied(_)));
    for q in [
        "secretwordenv",
        "secretwordlocal",
        "secretwordpem",
        "secretwordnpm",
        "secretwordauth",
        "API_KEY",
    ] {
        assert!(paths_for(&svc, "w", "r", q).is_empty(), "{q} leaked");
    }
    let files = svc.db().file_index(row.id).unwrap();
    assert!(files
        .keys()
        .all(|k| !k.contains(".env") && k != "notes.txt"));
    svc.shutdown();
}

#[cfg(unix)]
#[test]
fn symlink_escaping_the_root_is_skipped() {
    let (_t, base) = canon_tmp();
    let root = base.join("repo");
    write(&root, "inside.rs", "fn insideword() {}\n");
    write(&base, "outside/secret.rs", "fn escapeword() {}\n");
    std::os::unix::fs::symlink(base.join("outside/secret.rs"), root.join("link.rs")).unwrap();
    std::os::unix::fs::symlink(base.join("outside"), root.join("linkdir")).unwrap();

    let db = ContextDb::open_in_memory().unwrap();
    let row = db.ensure_root("w", "r", &root.to_string_lossy()).unwrap();
    db.set_enabled(row.id, true).unwrap();
    db_scan(&db, row.id, &root);
    let explicit = vec!["link.rs".to_string(), "linkdir/secret.rs".to_string()];
    update_paths(&db, row.id, &root, &explicit, &AtomicBool::new(false)).unwrap();
    let files = db.file_index(row.id).unwrap();
    assert!(files.contains_key("inside.rs"));
    assert!(!files.contains_key("link.rs"));
    assert!(!files.contains_key("linkdir/secret.rs"));
    assert!(db
        .search("w", &[row.id], "escapeword", 10)
        .unwrap()
        .is_empty());
}

#[test]
fn binary_oversized_and_minified_files_are_skipped() {
    let (_t, root) = canon_tmp();
    write(&root, "ok.md", "# okword\n");
    write(&root, "blob.dat", b"binaryword\0\x01\x02");
    let mut big = "bigword\n".repeat(70_000);
    big.push_str("end\n");
    assert!(big.len() as u64 > super::policy::MAX_INDEX_FILE_BYTES);
    write(&root, "big.txt", big);
    write(
        &root,
        "bundle.js",
        format!("var minword={};\n", "1+".repeat(800)),
    );
    write(&root, "app.min.js", "var minnameword=1;\n");

    let (svc, _) = service();
    let r = root_ref("w", "r", &root);
    index(&svc, &r);
    let row = svc.db().root("w", "r").unwrap().unwrap();
    let files = svc.db().file_index(row.id).unwrap();
    assert_eq!(files.keys().collect::<Vec<_>>(), vec!["ok.md"]);
    for q in ["binaryword", "bigword", "minword", "minnameword"] {
        assert!(paths_for(&svc, "w", "r", q).is_empty(), "{q} indexed");
    }
    svc.shutdown();
}

#[test]
fn incremental_edit_delete_and_rename_are_reflected() {
    let (_t, root) = canon_tmp();
    write(&root, "a.ts", "export const alphaword = 1;\n");
    write(&root, "b.ts", "export const betaword = 2;\n");
    write(&root, "c.ts", "export const gammaword = 3;\n");
    let db = ContextDb::open_in_memory().unwrap();
    let row = db.ensure_root("w", "r", &root.to_string_lossy()).unwrap();
    db.set_enabled(row.id, true).unwrap();
    let first = db_scan(&db, row.id, &root);
    assert_eq!(first.files_indexed, 3);
    let hits = |q: &str| -> Vec<String> {
        db.search("w", &[row.id], q, 10)
            .unwrap()
            .into_iter()
            .map(|h| h.relative_path)
            .collect()
    };

    // Unchanged files are not re-read.
    let again = db_scan(&db, row.id, &root);
    assert_eq!((again.files_indexed, again.files_unchanged), (0, 3));

    // Full-scan path: edit (size changes), delete, rename.
    write(
        &root,
        "a.ts",
        "export const alphaword = 1;\nexport const deltaword = 4;\n",
    );
    fs::remove_file(root.join("b.ts")).unwrap();
    fs::rename(root.join("c.ts"), root.join("renamed.ts")).unwrap();
    let s = db_scan(&db, row.id, &root);
    assert_eq!(s.files_indexed, 2, "{s:?}");
    assert_eq!(s.files_deleted, 2, "{s:?}");
    assert_eq!(hits("deltaword"), vec!["a.ts"]);
    assert!(hits("betaword").is_empty());
    assert_eq!(hits("gammaword"), vec!["renamed.ts"]);

    // Watcher path: same operations through update_paths.
    write(&root, "a.ts", "export const epsilonword = 5;\n");
    fs::rename(root.join("renamed.ts"), root.join("moved.ts")).unwrap();
    write(&root, "new.ts", "export const zetaword = 6;\n");
    let changed: Vec<String> = ["a.ts", "renamed.ts", "moved.ts", "new.ts"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let out = update_paths(&db, row.id, &root, &changed, &AtomicBool::new(false)).unwrap();
    // Edit and delete are applied directly; new paths need the ignore-aware
    // reconcile scan (the service runs it next).
    assert_eq!(out, UpdateOutcome::NeedsFullScan);
    assert_eq!(hits("epsilonword"), vec!["a.ts"]);
    assert!(hits("alphaword").is_empty());
    assert!(hits("gammaword").is_empty());
    assert!(hits("zetaword").is_empty());
    db_scan(&db, row.id, &root);
    assert_eq!(hits("gammaword"), vec!["moved.ts"]);
    assert_eq!(hits("zetaword"), vec!["new.ts"]);
    // Only edits and deletions of indexed files: applied without a scan.
    fs::remove_file(root.join("new.ts")).unwrap();
    write(&root, "moved.ts", "export const etaword = 7;\n");
    let only_known = vec!["new.ts".to_string(), "moved.ts".to_string()];
    let out = update_paths(&db, row.id, &root, &only_known, &AtomicBool::new(false)).unwrap();
    assert!(matches!(out, UpdateOutcome::Applied(_)));
    assert!(hits("zetaword").is_empty());
    assert_eq!(hits("etaword"), vec!["moved.ts"]);
    // A directory event needs a reconcile scan.
    fs::create_dir_all(root.join("dir")).unwrap();
    let out = update_paths(
        &db,
        row.id,
        &root,
        &["dir".to_string()],
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(out, UpdateOutcome::NeedsFullScan);
}

#[test]
fn gitignored_files_are_not_indexed_by_scan_or_watcher_path() {
    let (_t, root) = canon_tmp();
    run_git(&root, &["init", "-q"]);
    write(&root, ".gitignore", "build/\n*.log\n");
    write(&root, "src/a.ts", "export const keptword = 1;\n");
    write(&root, "build/out.ts", "export const ignoredword = 1;\n");
    write(&root, "debug.log", "ignoredword\n");
    let db = ContextDb::open_in_memory().unwrap();
    let row = db.ensure_root("w", "r", &root.to_string_lossy()).unwrap();
    db.set_enabled(row.id, true).unwrap();
    db_scan(&db, row.id, &root);
    write(&root, "build/late.ts", "export const ignoredword = 2;\n");
    write(&root, ".cache/x.ts", "export const ignoredword = 3;\n");
    let paths = vec!["build/late.ts".to_string(), ".cache/x.ts".to_string()];
    // Ignored (git check-ignore) and hidden new files need no scan at all.
    let out = update_paths(&db, row.id, &root, &paths, &AtomicBool::new(false)).unwrap();
    assert!(matches!(out, UpdateOutcome::Applied(_)), "{out:?}");
    // A new file that is not ignored does.
    write(&root, "src/b.ts", "export const keptword = 2;\n");
    let paths = vec!["build/late.ts".to_string(), "src/b.ts".to_string()];
    let out = update_paths(&db, row.id, &root, &paths, &AtomicBool::new(false)).unwrap();
    assert_eq!(out, UpdateOutcome::NeedsFullScan);
    fs::remove_file(root.join("src/b.ts")).unwrap();
    db_scan(&db, row.id, &root);
    let files = db.file_index(row.id).unwrap();
    assert_eq!(files.keys().collect::<Vec<_>>(), vec!["src/a.ts"]);
    assert!(db
        .search("w", &[row.id], "ignoredword", 10)
        .unwrap()
        .is_empty());
}

#[test]
fn branch_switch_is_reconciled_and_head_recorded() {
    let (_t, root) = canon_tmp();
    run_git(&root, &["init", "-q", "-b", "main"]);
    write(&root, "src/lib.rs", "pub fn mainbranchword() {}\n");
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-q", "-m", "main"]);
    run_git(&root, &["checkout", "-q", "-b", "feature"]);
    write(&root, "src/lib.rs", "pub fn featurebranchword() {}\n");
    write(&root, "src/extra.rs", "pub fn extraword() {}\n");
    run_git(&root, &["add", "."]);
    run_git(&root, &["commit", "-q", "-m", "feature"]);
    run_git(&root, &["checkout", "-q", "main"]);

    let (svc, _) = service();
    let r = root_ref("w", "r", &root);
    index(&svc, &r);
    let head_main = svc.db().root("w", "r").unwrap().unwrap().head_oid;
    assert!(head_main.is_some());
    assert_eq!(
        paths_for(&svc, "w", "r", "mainbranchword"),
        vec!["src/lib.rs"]
    );

    run_git(&root, &["checkout", "-q", "feature"]);
    svc.start(std::slice::from_ref(&r), false).unwrap();
    assert!(svc.wait_idle(Duration::from_secs(30)));
    let row = svc.db().root("w", "r").unwrap().unwrap();
    assert_ne!(row.head_oid, head_main);
    assert!(row.generation >= 2);
    assert!(paths_for(&svc, "w", "r", "mainbranchword").is_empty());
    assert_eq!(
        paths_for(&svc, "w", "r", "featurebranchword"),
        vec!["src/lib.rs"]
    );
    assert_eq!(paths_for(&svc, "w", "r", "extraword"), vec!["src/extra.rs"]);
    svc.shutdown();
}

#[test]
fn watcher_picks_up_edits_after_a_scan() {
    let (_t, root) = canon_tmp();
    write(&root, "a.md", "first\n");
    let (svc, _) = service();
    let r = root_ref("w", "r", &root);
    index(&svc, &r);
    assert!(svc.is_watching("w", "r"));
    std::thread::sleep(Duration::from_millis(300));
    write(&root, "b.md", "watchedword arrives\n");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut found = false;
    while Instant::now() < deadline {
        if !paths_for(&svc, "w", "r", "watchedword").is_empty() {
            found = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(found, "watcher did not index b.md");
    // Disabling drops the watcher.
    svc.set_enabled(&r, false).unwrap();
    assert!(!svc.is_watching("w", "r"));
    svc.shutdown();
}

#[test]
fn cancel_stops_a_running_scan_and_latency_is_reported() {
    let (_t, root) = canon_tmp();
    let body: String = (0..150)
        .map(|i| format!("pub fn generated_{i}() -> usize {{ {i} }}\n"))
        .collect();
    for i in 0..4_000 {
        write(&root, &format!("src/m{}/f{i}.rs", i % 50), &body);
    }
    let (svc, events) = service();
    let r = root_ref("w", "r", &root);
    svc.set_enabled(&r, true).unwrap();
    let op = svc.start(std::slice::from_ref(&r), true).unwrap();
    // Wait until the scan is past enumeration and writing.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let st = svc
            .status("w", &[("r".to_string(), "r".to_string())])
            .unwrap();
        if st.repos[0].files_done >= 20 {
            break;
        }
        assert!(Instant::now() < deadline, "scan never progressed");
        std::thread::sleep(Duration::from_millis(5));
    }
    // A second start on the busy root returns the running operation.
    assert_eq!(svc.start(std::slice::from_ref(&r), false).unwrap(), op);
    let t0 = Instant::now();
    assert!(svc.cancel(&op));
    assert!(
        svc.wait_idle(Duration::from_secs(10)),
        "worker did not stop"
    );
    let latency = t0.elapsed();
    println!(
        "context index cancellation latency: {:.2} ms (4000-file fixture)",
        latency.as_secs_f64() * 1000.0
    );
    let row = svc.db().root("w", "r").unwrap().unwrap();
    assert_eq!(row.status, status::CANCELED);
    let (files, _) = svc.db().counts(row.id).unwrap();
    assert!(files < 4_000, "scan should not have completed");
    let evs = events.lock().unwrap();
    assert_eq!(evs.last().unwrap().phase, "canceled");
    // Bounded: no more than ~5 events per second plus phase changes.
    let seqs: Vec<u64> = evs
        .iter()
        .filter(|e| e.op_id == op)
        .map(|e| e.sequence)
        .collect();
    assert!(seqs.windows(2).all(|w| w[1] > w[0]));
    assert!(!svc.cancel(&op), "finished op is gone");
    drop(evs);
    // A canceled scan attaches no watcher and queues nothing afterwards.
    assert!(!svc.is_watching("w", "r"));
    std::thread::sleep(Duration::from_millis(500));
    assert!(svc.wait_idle(Duration::from_millis(10)));
    assert_eq!(
        svc.db().root("w", "r").unwrap().unwrap().status,
        status::CANCELED
    );
    svc.shutdown();
}

#[test]
fn removed_directory_deletes_the_rows_under_it() {
    let (_t, root) = canon_tmp();
    write(&root, "lib/a.rs", "fn dirworda() {}\n");
    write(&root, "lib/sub/b.rs", "fn dirwordb() {}\n");
    write(&root, "libx.rs", "fn siblingword() {}\n");
    let db = ContextDb::open_in_memory().unwrap();
    let row = db.ensure_root("w", "r", &root.to_string_lossy()).unwrap();
    db.set_enabled(row.id, true).unwrap();
    db_scan(&db, row.id, &root);
    fs::remove_dir_all(root.join("lib")).unwrap();
    let out = update_paths(
        &db,
        row.id,
        &root,
        &["lib".to_string()],
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(matches!(out, UpdateOutcome::Applied(_)));
    let files = db.file_index(row.id).unwrap();
    assert_eq!(files.keys().collect::<Vec<_>>(), vec!["libx.rs"]);
}

#[test]
fn watcher_reconciles_are_rate_limited_and_merged() {
    let (_t, root) = canon_tmp();
    write(&root, "a.rs", "fn rateword() {}\n");
    let svc = ContextService::with_reconcile_interval(
        ContextDb::open_in_memory().unwrap(),
        Arc::new(|_| {}),
        Duration::from_millis(800),
    );
    let r = root_ref("w", "r", &root);
    index(&svc, &r);
    assert_eq!(svc.db().root("w", "r").unwrap().unwrap().generation, 1);
    // Three requests inside the interval: one deferred scan.
    for _ in 0..3 {
        svc.request_reconcile("w", "r").unwrap();
    }
    assert!(svc.wait_idle(Duration::from_secs(5)));
    assert_eq!(svc.db().root("w", "r").unwrap().unwrap().generation, 1);
    std::thread::sleep(Duration::from_millis(1_200));
    assert!(svc.wait_idle(Duration::from_secs(10)));
    assert_eq!(svc.db().root("w", "r").unwrap().unwrap().generation, 2);
    // Disabling drops a deferred scan.
    svc.request_reconcile("w", "r").unwrap();
    svc.disable("w", "r").unwrap();
    std::thread::sleep(Duration::from_millis(1_000));
    assert!(svc.wait_idle(Duration::from_secs(5)));
    assert_eq!(svc.db().root("w", "r").unwrap().unwrap().generation, 2);
    svc.shutdown();
}

#[test]
fn clear_and_removal_delete_rows() {
    let (_t, root) = canon_tmp();
    write(&root, "a.rs", "fn clearword() {}\n");
    let (svc, _) = service();
    let r = root_ref("w", "r", &root);
    index(&svc, &r);
    let row = svc.db().root("w", "r").unwrap().unwrap();
    assert_eq!(svc.db().counts(row.id).unwrap(), (1, 1));
    svc.clear("w", "r").unwrap();
    assert_eq!(svc.db().counts(row.id).unwrap(), (0, 0));
    assert!(!svc.is_watching("w", "r"));
    let st = svc
        .status("w", &[("r".to_string(), "repo".to_string())])
        .unwrap();
    assert!(st.repos[0].enabled);
    assert_eq!(st.repos[0].status, status::NOT_INDEXED);

    // Repository removed from the workspace: hook...
    index(&svc, &r);
    svc.remove_repo("w", "r").unwrap();
    assert!(svc.db().root("w", "r").unwrap().is_none());
    // ...or lazily on the next status call.
    index(&svc, &r);
    let st = svc.status("w", &[]).unwrap();
    assert!(st.repos.is_empty());
    assert!(svc.db().root("w", "r").unwrap().is_none());
    // Workspace deleted.
    index(&svc, &r);
    svc.remove_workspace("w").unwrap();
    assert!(svc.db().all_roots().unwrap().is_empty());
    svc.shutdown();
}

#[test]
fn nothing_indexes_until_enabled() {
    let (_t, root) = canon_tmp();
    write(&root, "a.rs", "fn x() {}\n");
    let (svc, _) = service();
    let r = root_ref("w", "r", &root);
    assert!(svc.start(std::slice::from_ref(&r), false).is_err());
    let st = svc
        .status("w", &[("r".to_string(), "repo".to_string())])
        .unwrap();
    assert!(!st.repos[0].enabled);
    assert_eq!(st.repos[0].status, status::NOT_INDEXED);
    svc.set_enabled(&r, true).unwrap();
    assert_eq!(
        svc.db()
            .counts(svc.db().root("w", "r").unwrap().unwrap().id)
            .unwrap(),
        (0, 0)
    );
    svc.shutdown();
}

#[test]
fn workspaces_are_isolated_even_for_the_same_repo_id() {
    let (_a, root_a) = canon_tmp();
    let (_b, root_b) = canon_tmp();
    write(&root_a, "a.rs", "fn sharedword() {} fn onlyaword() {}\n");
    write(&root_b, "b.rs", "fn sharedword() {} fn onlybword() {}\n");
    let (svc, _) = service();
    index(&svc, &root_ref("A", "repo-1", &root_a));
    index(&svc, &root_ref("B", "repo-1", &root_b));
    assert_eq!(paths_for(&svc, "A", "repo-1", "sharedword"), vec!["a.rs"]);
    assert_eq!(paths_for(&svc, "B", "repo-1", "sharedword"), vec!["b.rs"]);
    assert!(paths_for(&svc, "A", "repo-1", "onlybword").is_empty());
    assert!(paths_for(&svc, "B", "repo-1", "onlyaword").is_empty());
    // Disabled roots are excluded from search.
    svc.disable("A", "repo-1").unwrap();
    assert!(paths_for(&svc, "A", "repo-1", "sharedword").is_empty());
    svc.shutdown();
}

#[derive(serde::Deserialize)]
struct LabelledQuery {
    query: String,
    expected: Vec<String>,
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir_all(&target).unwrap();
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// CE §15: evaluation fixtures begin with the first index slice. Numbers
/// describe this synthetic fixture only; the floor is deliberately loose.
#[test]
fn evaluation_fixture_recall_and_mrr() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/context");
    let (_t, root) = canon_tmp();
    copy_dir(&fixture.join("repo"), &root);
    let queries: Vec<LabelledQuery> =
        serde_json::from_str(&fs::read_to_string(fixture.join("queries.json")).unwrap()).unwrap();
    assert!(queries.len() >= 8);

    let (svc, _) = service();
    index(&svc, &root_ref("eval", "repo", &root));
    let mut hits_at_5 = 0usize;
    let mut rr_sum = 0f64;
    for q in &queries {
        let mut ranked: Vec<String> = Vec::new();
        for h in svc
            .search("eval", &["repo".to_string()], &q.query, 50)
            .unwrap()
        {
            if !ranked.contains(&h.relative_path) {
                ranked.push(h.relative_path);
            }
        }
        let rank = ranked.iter().position(|p| q.expected.contains(p));
        if rank.is_some_and(|r| r < 5) {
            hits_at_5 += 1;
        }
        if let Some(r) = rank {
            rr_sum += 1.0 / (r as f64 + 1.0);
        }
    }
    let recall5 = hits_at_5 as f64 / queries.len() as f64;
    let mrr = rr_sum / queries.len() as f64;
    println!(
        "context eval fixture: {} queries, recall@5 = {recall5:.3}, MRR = {mrr:.3}",
        queries.len()
    );
    assert!(recall5 >= 0.6, "recall@5 {recall5}");
    assert!(mrr >= 0.4, "MRR {mrr}");

    // SC-08: the same queries through `context_retrieve` (balanced), ranked
    // by evidence order (required instructions left out).
    let roots = [super::retrieve::RetrievalRoot {
        diff_root: None,
        repo_id: "repo".into(),
        canonical_root: root.clone(),
        diagnostics: None,
        ..Default::default()
    }];
    let mut hits_at_5 = 0usize;
    let mut rr_sum = 0f64;
    for q in &queries {
        let req = super::retrieve::ContextRequest {
            workspace_id: "eval".into(),
            repo_ids: vec!["repo".into()],
            task_id: None,
            purpose: super::retrieve::ContextPurpose::Research,
            query: q.query.clone(),
            budget_tokens: None,
            strategy: super::retrieve::ContextStrategy::Balanced,
            explicit_paths: Vec::new(),
            include_diff: false,
            op_id: None,
        };
        let m = svc.retrieve(&roots, &req).unwrap();
        let mut ranked: Vec<String> = Vec::new();
        for e in m.body.evidence {
            if e.kind != super::retrieve::EvidenceKind::Instruction
                && !ranked.contains(&e.relative_path)
            {
                ranked.push(e.relative_path);
            }
        }
        let rank = ranked.iter().position(|p| q.expected.contains(p));
        if rank.is_some_and(|r| r < 5) {
            hits_at_5 += 1;
        }
        if let Some(r) = rank {
            rr_sum += 1.0 / (r as f64 + 1.0);
        }
    }
    let recall5 = hits_at_5 as f64 / queries.len() as f64;
    let mrr = rr_sum / queries.len() as f64;
    println!(
        "context eval fixture (context_retrieve): {} queries, recall@5 = {recall5:.3}, MRR = {mrr:.3}",
        queries.len()
    );
    assert!(recall5 >= 0.6, "retrieve recall@5 {recall5}");
    assert!(mrr >= 0.4, "retrieve MRR {mrr}");
    svc.shutdown();
}

#[test]
fn git_fallback_listing_skips_hidden_paths_like_ripgrep() {
    let (_t, root) = canon_tmp();
    run_git(&root, &["init", "-q"]);
    write(&root, ".gitignore", "build/\n");
    write(&root, "src/a.ts", "export const a = 1;\n");
    write(&root, ".cache/x.ts", "export const x = 1;\n");
    write(&root, ".github/workflows/ci.yml", "on: push\n");
    write(&root, "build/out.ts", "export const o = 1;\n");
    let (files, _) = enumerate_with(&root, &AtomicBool::new(false), Lister::GitFallback).unwrap();
    assert_eq!(files, vec!["src/a.ts".to_string()]);
    // The pinned raw Git listing still exposes hidden files (deny-list tests rely on it).
    let (raw, _) = enumerate_with(&root, &AtomicBool::new(false), Lister::Git).unwrap();
    assert!(raw.iter().any(|p| p == ".cache/x.ts"));
}
