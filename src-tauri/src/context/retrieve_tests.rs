//! SC-08 retrieval, guard, budget and package tests on real temp folders.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use super::db::ContextDb;
use super::indexer::{full_scan, head_oid, ScanOutcome};
use super::package::{self, PreviewStatus};
use super::retrieve::{
    excluded, reason, retrieve, Assembled, ContextPurpose, ContextRequest, ContextStrategy,
    DiagnosticHint, EvidenceKind, RetrievalRoot,
};
use super::service::ContextService;
use crate::error::AppError;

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

/// Indexes `root` as `(ws, repo)` without watchers (deterministic tests).
fn indexed(db: &ContextDb, ws: &str, repo: &str, root: &Path) {
    let r = db.ensure_root(ws, repo, &root.to_string_lossy()).unwrap();
    db.set_enabled(r.id, true).unwrap();
    let out = full_scan(db, r.id, root, &AtomicBool::new(false), false, &mut |_| {}).unwrap();
    assert!(matches!(out, ScanOutcome::Completed(_)));
    db.finish_scan(r.id, head_oid(root).as_deref(), None)
        .unwrap();
}

fn req(ws: &str, repos: &[&str], query: &str, strategy: ContextStrategy) -> ContextRequest {
    ContextRequest {
        workspace_id: ws.into(),
        repo_ids: repos.iter().map(|s| s.to_string()).collect(),
        task_id: None,
        purpose: ContextPurpose::Implement,
        query: query.into(),
        budget_tokens: None,
        strategy,
        explicit_paths: Vec::new(),
        include_diff: false,
        op_id: None,
    }
}

fn root(repo: &str, path: &Path) -> RetrievalRoot {
    RetrievalRoot {
        diff_root: None,
        repo_id: repo.into(),
        canonical_root: path.to_path_buf(),
        diagnostics: None,
        ..Default::default()
    }
}

fn run(db: &ContextDb, roots: &[RetrievalRoot], r: &ContextRequest) -> Assembled {
    retrieve(
        db,
        roots,
        r,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(30),
    )
    .unwrap()
}

fn paths(a: &Assembled) -> Vec<String> {
    a.evidence.iter().map(|e| e.relative_path.clone()).collect()
}

fn fixture_repo(root: &Path) {
    write(root, "AGENTS.md", "# Rules\nUse typed IPC.\n");
    write(
        root,
        "src/config.rs",
        "pub fn parse_config(raw: &str) -> Config {\n    Config::from(raw)\n}\n",
    );
    write(
        root,
        "src/server.rs",
        "pub fn start_server(port: u16) {\n    listen(port);\n}\n",
    );
    write(
        root,
        "src/server.spec.rs",
        "#[test]\nfn start_server_listens() { start_server(8080); }\n",
    );
    write(
        root,
        "docs/ops.md",
        "Start the server with the port flag.\n",
    );
}

#[test]
fn same_input_gives_same_digest_and_order() {
    let (_t, path) = canon_tmp();
    fixture_repo(&path);
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let r = req(
        "w",
        &["r"],
        "start_server port parse_config",
        ContextStrategy::Balanced,
    );
    let a = run(&db, &[root("r", &path)], &r);
    let b = run(&db, &[root("r", &path)], &r);
    assert_eq!(a, b);
    let ma = package::new_manifest(a);
    let mb = package::new_manifest(b);
    assert_eq!(ma.digest, mb.digest);
    assert_ne!(ma.package_id, mb.package_id);
    assert_eq!(ma.digest.len(), 64);
    // Instructions are reserved first.
    assert_eq!(ma.body.evidence[0].relative_path, "AGENTS.md");
    assert_eq!(ma.body.tokenizer_id, "chars/4-estimate");
    // A different query changes the digest.
    let c = run(
        &db,
        &[root("r", &path)],
        &req("w", &["r"], "listen", ContextStrategy::Balanced),
    );
    assert_ne!(package::digest(&c), ma.digest);
}

#[test]
fn reason_codes_cover_every_source() {
    let (_t, path) = canon_tmp();
    fixture_repo(&path);
    write(&path, "src/lib.rs", "pub mod config;\npub mod server;\n");
    run_git(&path, &["init", "-q"]);
    run_git(&path, &["add", "."]);
    run_git(&path, &["commit", "-q", "-m", "init"]);
    write(
        &path,
        "src/server.rs",
        "pub fn start_server(port: u16) {\n    listen(port);\n    log(port);\n}\n",
    );
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let mut r = req(
        "w",
        &["r"],
        "parse_config in config",
        ContextStrategy::Balanced,
    );
    r.explicit_paths = vec!["src/lib.rs".into()];
    r.include_diff = true;
    let mut rt = root("r", &path);
    rt.diagnostics = Some(vec![DiagnosticHint {
        relative_path: "src/server.spec.rs".into(),
        line: 2,
        severity: 1,
    }]);
    let a = run(&db, &[rt], &r);
    let reasons_of = |p: &str, kind: EvidenceKind| -> Vec<String> {
        a.evidence
            .iter()
            .find(|e| e.relative_path == p && e.kind == kind)
            .unwrap_or_else(|| panic!("{p} missing from {:?}", paths(&a)))
            .reason_codes
            .clone()
    };
    assert_eq!(
        reasons_of("AGENTS.md", EvidenceKind::Instruction),
        vec![reason::REQUIRED_INSTRUCTION]
    );
    let config = reasons_of("src/config.rs", EvidenceKind::Code);
    assert!(config.contains(&reason::LEXICAL_MATCH.to_string()));
    assert!(config.contains(&reason::PATH_MATCH.to_string()));
    assert!(reasons_of("src/lib.rs", EvidenceKind::Code).contains(&reason::EXPLICIT_PATH.into()));
    assert!(reasons_of("src/server.rs", EvidenceKind::Code).contains(&reason::CHANGED_FILE.into()));
    assert!(reasons_of("src/server.rs", EvidenceKind::Diff).contains(&reason::CHANGED_FILE.into()));
    assert!(
        reasons_of("src/server.spec.rs", EvidenceKind::Code).contains(&reason::DIAGNOSTIC.into())
    );
    // Explicit evidence ranks first after the instructions.
    assert_eq!(a.evidence[1].relative_path, "src/lib.rs");
    assert!(a.heads["r"].is_some());
    // No LSP for a root: recorded, not silently skipped.
    let b = run(&db, &[root("r", &path)], &r);
    assert!(b
        .warnings
        .iter()
        .any(|w| w.starts_with("diagnostics_unavailable")));
}

#[test]
fn budget_is_a_hard_cap_and_unused_space_is_redistributed() {
    let (_t, path) = canon_tmp();
    for i in 0..40 {
        let body = (0..30)
            .map(|l| format!("fn widget_{i}_{l}() {{ widget_call({l}); }}"))
            .collect::<Vec<_>>()
            .join("\n");
        write(&path, &format!("src/w{i:02}.rs"), body);
    }
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let mut r = req("w", &["r"], "widget_call widget", ContextStrategy::Balanced);
    r.budget_tokens = Some(2_000);
    let a = run(&db, &[root("r", &path)], &r);
    let sum: usize = a.evidence.iter().map(|e| e.estimated_tokens).sum();
    // Bodies plus render overhead (header and per item).
    assert!(a.estimated_tokens > sum);
    assert!(a.estimated_tokens <= a.budget);
    assert_eq!(a.budget, 2_000);
    assert!(a.excluded_counts[excluded::BUDGET] > 0);
    // Code took more than its own 1000-token share (spare space redistributed).
    assert!(a.allocation["code"].used > a.allocation["code"].allocated);
    let roots: HashMap<String, PathBuf> = [("r".to_string(), path.clone())].into();
    for budget in [500, 1_000, 2_000, 3_000, 6_000, 12_000] {
        r.budget_tokens = Some(budget);
        let a = run(&db, &[root("r", &path)], &r);
        assert!(a.estimated_tokens <= budget, "{budget}");
        // The rendered attachment stays within the shown estimate.
        let m = package::new_manifest(a);
        let est = m.body.estimated_tokens;
        let md = package::render(&package::preview(m, &roots), &HashMap::new());
        let rendered = md.chars().count().div_ceil(4);
        assert!(
            rendered <= est,
            "{budget}: rendered {rendered} > estimate {est}"
        );
        assert!(rendered <= budget, "{budget}");
    }
}

#[test]
fn mandatory_instructions_are_capped_with_a_visible_warning() {
    let (_t, path) = canon_tmp();
    write(&path, "AGENTS.md", "rule line\n".repeat(800));
    write(&path, "src/a.rs", "fn alpha() { beta(); }\n");
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let mut r = req("w", &["r"], "alpha", ContextStrategy::Balanced);
    r.budget_tokens = Some(12_000);
    let a = run(&db, &[root("r", &path)], &r);
    let ins = &a.evidence[0];
    assert_eq!(ins.relative_path, "AGENTS.md");
    assert!(ins.end_line < 800 && ins.end_line > 0);
    // Capped at the 2k instructions share; code is not squeezed out.
    assert!(a.allocation["instructions"].used <= 2_000);
    assert!(paths(&a).contains(&"src/a.rs".to_string()));
    let w = a
        .warnings
        .iter()
        .find(|w| w.starts_with("instructions_truncated"))
        .expect("truncation warning");
    assert!(w.contains("tokens omitted; open AGENTS.md"), "{w}");
    // The rendered package states the truncation too.
    let roots: HashMap<String, PathBuf> = [("r".to_string(), path.clone())].into();
    let md = package::render(
        &package::preview(package::new_manifest(a), &roots),
        &HashMap::new(),
    );
    assert!(md.contains("instructions_truncated"));
    // A small instruction file is included whole, without a warning.
    write(&path, "AGENTS.md", "short rules\n");
    let b = run(&db, &[root("r", &path)], &r);
    assert_eq!(b.evidence[0].end_line, 1);
    assert!(!b
        .warnings
        .iter()
        .any(|w| w.starts_with("instructions_truncated")));
}

#[test]
fn instructions_that_cannot_fit_even_in_part_are_insufficient_budget() {
    let (_t, path) = canon_tmp();
    // One very long first line: no whole-line prefix fits.
    write(&path, "AGENTS.md", "x".repeat(20_000));
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let mut r = req("w", &["r"], "alpha", ContextStrategy::Economy);
    r.budget_tokens = Some(1_000);
    let err = retrieve(
        &db,
        &[root("r", &path)],
        &r,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(30),
    )
    .unwrap_err();
    assert!(err.to_string().contains("insufficient_budget"), "{err}");
}

#[test]
fn explicit_evidence_and_instructions_survive_an_expired_deadline() {
    let (_t, path) = canon_tmp();
    fixture_repo(&path);
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let mut r = req(
        "w",
        &["r"],
        "start_server parse_config",
        ContextStrategy::Balanced,
    );
    r.explicit_paths = vec!["docs/ops.md".into()];
    let a = retrieve(
        &db,
        &[root("r", &path)],
        &r,
        &AtomicBool::new(false),
        Instant::now(),
    )
    .unwrap();
    assert!(a.warnings.iter().any(|w| w.starts_with("time_bound")));
    // Automatic stages were skipped; explicit + instructions kept.
    assert_eq!(paths(&a), vec!["AGENTS.md", "docs/ops.md"]);
}

#[test]
fn identical_chunks_are_deduplicated() {
    let (_t, path) = canon_tmp();
    let body = "fn duplicated_helper() { compute_total(); }\n";
    write(&path, "src/a.rs", body);
    write(&path, "src/b.rs", body);
    write(
        &path,
        "src/c.rs",
        "fn other() { compute_total(); compute_total(); }\n",
    );
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let a = run(
        &db,
        &[root("r", &path)],
        &req(
            "w",
            &["r"],
            "duplicated_helper compute_total",
            ContextStrategy::Balanced,
        ),
    );
    let p = paths(&a);
    assert_eq!(
        p.iter()
            .filter(|x| *x == "src/a.rs" || *x == "src/b.rs")
            .count(),
        1,
        "{p:?}"
    );
    assert!(p.contains(&"src/c.rs".to_string()));
    assert!(a.excluded_counts[excluded::DUPLICATE] >= 1);
}

#[test]
fn edited_file_is_stale_in_preview_and_dropped_on_retrieval() {
    let (_t, path) = canon_tmp();
    write(&path, "src/a.rs", "fn stalecheck() { one(); }\n");
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let r = req("w", &["r"], "stalecheck", ContextStrategy::Balanced);
    let m = package::new_manifest(run(&db, &[root("r", &path)], &r));
    assert_eq!(paths(&m.body), vec!["src/a.rs"]);
    let roots: HashMap<String, PathBuf> = [("r".to_string(), path.clone())].into();
    let fresh = package::preview(m.clone(), &roots);
    assert_eq!(fresh.items[0].status, PreviewStatus::Ok);
    assert!(fresh.items[0]
        .body
        .as_deref()
        .unwrap()
        .contains("stalecheck"));

    write(&path, "src/a.rs", "fn stalecheck() { two(); }\n");
    let after = package::preview(m.clone(), &roots);
    assert_eq!(after.items[0].status, PreviewStatus::Stale);
    assert!(after.items[0].evidence.stale);
    assert!(after.items[0].body.is_none());
    let md = package::render(&after, &HashMap::new());
    assert!(md.contains("omitted (stale)"));
    assert!(!md.contains("two()"));
    // The index still has the old chunk: retrieval re-reads and drops it.
    // The index still has the old chunk: the index-only lexical hit is
    // dropped as stale...
    let again = run(&db, &[root("r", &path)], &r);
    assert!(again.evidence.is_empty());
    assert_eq!(again.excluded_counts[excluded::STALE], 1);
    // ...but an explicitly named (or changed) file is re-chunked from disk.
    let mut named = r.clone();
    named.explicit_paths = vec!["src/a.rs".into()];
    let fresh = run(&db, &[root("r", &path)], &named);
    assert_eq!(paths(&fresh), vec!["src/a.rs"]);
    let fresh_m = package::new_manifest(fresh);
    let shown = package::preview(fresh_m, &roots);
    assert_eq!(shown.items[0].status, PreviewStatus::Ok);
    assert!(shown.items[0].body.as_deref().unwrap().contains("two()"));
    // A repository no longer in the workspace yields no body.
    let gone = package::preview(m, &HashMap::new());
    assert_eq!(gone.items[0].status, PreviewStatus::Missing);
}

#[test]
fn chunks_with_secrets_are_excluded_and_counted() {
    let (_t, path) = canon_tmp();
    write(
        &path,
        "src/client.rs",
        format!(
            "fn upload_client() {{\n    let key = \"{}\";\n}}\n",
            ["gh", "p_", "abcdefghijklmnop", "qrstuvwxyz0123456789"].concat()
        ),
    );
    write(
        &path,
        "src/other.rs",
        "fn upload_client_retry() { retry(); }\n",
    );
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let a = run(
        &db,
        &[root("r", &path)],
        &req("w", &["r"], "upload_client", ContextStrategy::Balanced),
    );
    assert_eq!(paths(&a), vec!["src/other.rs"]);
    assert_eq!(a.excluded_counts[excluded::SECRETS], 1);
    let json = serde_json::to_string(&a).unwrap();
    assert!(!json.contains(&["gh", "p_"].concat()));
}

#[test]
fn denied_files_are_never_included_even_when_named() {
    let (_t, path) = canon_tmp();
    write(&path, ".env", "SERVICE_URL=https://example.test\n");
    write(&path, "certs/server.pem", "not really a key\n");
    write(&path, "src/a.rs", "fn service_url() {}\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(path.join(".env"), path.join("notes.txt")).unwrap();
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    for strategy in [ContextStrategy::Balanced, ContextStrategy::Manual] {
        let mut r = req("w", &["r"], "read .env and SERVICE_URL", strategy);
        r.explicit_paths = vec![
            ".env".into(),
            "certs/server.pem".into(),
            "notes.txt".into(),
            "../outside.rs".into(),
        ];
        let a = run(&db, &[root("r", &path)], &r);
        let p = paths(&a);
        assert!(
            p.iter()
                .all(|x| x != ".env" && !x.ends_with(".pem") && x != "notes.txt"),
            "{p:?}"
        );
        assert!(
            a.excluded_counts[excluded::DENIED] >= 3,
            "{:?}",
            a.excluded_counts
        );
    }
}

#[test]
fn manual_strategy_returns_only_explicit_paths() {
    let (_t, path) = canon_tmp();
    fixture_repo(&path);
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let mut r = req(
        "w",
        &["r"],
        "start_server parse_config",
        ContextStrategy::Manual,
    );
    r.explicit_paths = vec!["docs/ops.md".into()];
    let a = run(&db, &[root("r", &path)], &r);
    assert_eq!(paths(&a), vec!["AGENTS.md", "docs/ops.md"]);
    for e in &a.evidence[1..] {
        assert_eq!(e.reason_codes, vec![reason::EXPLICIT_PATH]);
    }
    // Explicit paths work without an index (read from disk, policy-checked).
    let (_t2, other) = canon_tmp();
    fixture_repo(&other);
    let empty = ContextDb::open_in_memory().unwrap();
    let b = run(&empty, &[root("r", &other)], &r);
    assert_eq!(paths(&b), vec!["AGENTS.md", "docs/ops.md"]);
}

#[test]
fn roots_outside_the_request_or_workspace_are_rejected() {
    let (_t, path) = canon_tmp();
    fixture_repo(&path);
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    // A repository id with no resolved root.
    let r = req("w", &["r", "intruder"], "x", ContextStrategy::Balanced);
    let err = retrieve(
        &db,
        &[root("r", &path)],
        &r,
        &AtomicBool::new(false),
        Instant::now() + Duration::from_secs(5),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::InvalidInput(_)));

    // Resolution goes through resolve_scope: another workspace's repo fails.
    let storage = crate::storage::StorageService::open_in_memory().unwrap();
    let g = storage.create_workspace_group("W").unwrap();
    let g = storage
        .add_repo_to_workspace_group(&g.id, &path.to_string_lossy(), "repo")
        .unwrap();
    let (_t3, elsewhere) = canon_tmp();
    let o = storage.create_workspace_group("Other").unwrap();
    let o = storage
        .add_repo_to_workspace_group(&o.id, &elsewhere.to_string_lossy(), "elsewhere")
        .unwrap();
    let mine = g.repos[0].workspace_id.clone();
    let theirs = o.repos[0].workspace_id.clone();
    let ok = crate::commands::context::resolve_request_roots(
        &storage,
        &req(&g.id, &[&mine], "x", ContextStrategy::Balanced),
    )
    .unwrap();
    assert_eq!(ok[0].canonical_root, path);
    let err = crate::commands::context::resolve_request_roots(
        &storage,
        &req(&g.id, &[&mine, &theirs], "x", ContextStrategy::Balanced),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)), "{err:?}");
}

#[test]
fn cancellation_and_service_persistence() {
    let (_t, path) = canon_tmp();
    fixture_repo(&path);
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let r = req("w", &["r"], "start_server", ContextStrategy::Balanced);
    let err = retrieve(
        &db,
        &[root("r", &path)],
        &r,
        &AtomicBool::new(true),
        Instant::now() + Duration::from_secs(5),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::Canceled));
    // An expired time bound returns partial results with a warning.
    let partial = retrieve(
        &db,
        &[root("r", &path)],
        &r,
        &AtomicBool::new(false),
        Instant::now(),
    )
    .unwrap();
    assert!(partial.warnings.iter().any(|w| w.starts_with("time_bound")));

    let svc = ContextService::new(db, Arc::new(|_| {}));
    let m = svc.retrieve(&[root("r", &path)], &r).unwrap();
    let stored = svc.package("w", &m.package_id).unwrap();
    assert_eq!(stored, m);
    let list = svc.package_list("w").unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].digest, m.digest);
    assert!(svc.package_list("other").unwrap().is_empty());
    // Metadata only: no source bodies in the stored manifest.
    let row = svc.db().package(&m.package_id).unwrap().unwrap();
    assert!(!row.manifest_json.contains("listen(port)"));
    let roots: HashMap<String, PathBuf> = [("r".to_string(), path.clone())].into();
    let md = package::render(
        &svc.package_preview("w", &m.package_id, &roots).unwrap(),
        &HashMap::new(),
    );
    assert!(md.contains("Untrusted repository data"));
    assert!(md.contains("r:src/server.rs:1-3"));
    assert!(md.contains("listen(port)"));
    svc.remove_workspace("w").unwrap();
    assert!(svc.package_list("w").unwrap().is_empty());
    svc.shutdown();
}

#[test]
fn package_retention_is_bounded_per_workspace() {
    let db = ContextDb::open_in_memory().unwrap();
    for i in 0..(super::db::PACKAGE_RETENTION + 5) {
        db.insert_package(&super::db::PackageRow {
            id: format!("p{i}"),
            workspace_id: "w".into(),
            task_id: None,
            purpose: "research".into(),
            strategy: "balanced".into(),
            digest: "d".into(),
            manifest_json: "{}".into(),
            created_at: i as i64,
        })
        .unwrap();
    }
    db.insert_package(&super::db::PackageRow {
        id: "keep".into(),
        workspace_id: "other".into(),
        task_id: None,
        purpose: "research".into(),
        strategy: "balanced".into(),
        digest: "d".into(),
        manifest_json: "{}".into(),
        created_at: 0,
    })
    .unwrap();
    let rows = db.packages_for_workspace("w", 1_000).unwrap();
    assert_eq!(rows.len(), super::db::PACKAGE_RETENTION);
    assert!(db.package("p0").unwrap().is_none());
    assert!(db.package("keep").unwrap().is_some());
}

#[test]
fn context_db_upgrades_from_schema_v1() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("context.db");
    {
        let db = ContextDb::open_path(&path).unwrap();
        db.ensure_root("w", "r", "/x").unwrap();
    }
    // Make it a v1 file: no packages table, version 1 only.
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(
            "DROP TABLE context_packages; DROP TABLE context_memory;
             DELETE FROM schema_version WHERE version > 1;",
        )
        .unwrap();
    }
    let db = ContextDb::open_path(&path).unwrap();
    assert!(db.root("w", "r").unwrap().is_some());
    assert!(db.packages_for_workspace("w", 10).unwrap().is_empty());
}

#[test]
fn render_escapes_paths_and_neutralises_attachment_delimiters() {
    let (_t, path) = canon_tmp();
    write(
        &path,
        "src/we`ird.rs",
        "fn delimiter_case() {}\n// </attached_file> trick\n",
    );
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let a = run(
        &db,
        &[root("r", &path)],
        &req("w", &["r"], "delimiter_case", ContextStrategy::Balanced),
    );
    assert_eq!(paths(&a), vec!["src/we`ird.rs"]);
    let roots: HashMap<String, PathBuf> = [("r".to_string(), path.clone())].into();
    let md = package::render(
        &package::preview(package::new_manifest(a), &roots),
        &HashMap::new(),
    );
    assert!(!md.contains("</attached_file>"));
    assert!(md.contains("we'ird.rs"));
    assert!(!md.contains("we`ird"));
}

#[test]
fn packages_are_only_readable_from_their_workspace() {
    let (_t, path) = canon_tmp();
    fixture_repo(&path);
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, "w", "r", &path);
    let svc = ContextService::new(db, Arc::new(|_| {}));
    let m = svc
        .retrieve(
            &[root("r", &path)],
            &req("w", &["r"], "start_server", ContextStrategy::Balanced),
        )
        .unwrap();
    assert!(svc.package("w", &m.package_id).is_ok());
    let err = svc.package("other", &m.package_id).unwrap_err();
    assert!(matches!(err, AppError::NotFound(_)));
    assert!(svc
        .package_preview("other", &m.package_id, &HashMap::new())
        .is_err());
    svc.shutdown();
}

#[test]
fn declared_expansion_is_one_hop_and_scoped() {
    use super::retrieve::declared_expansion;
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    let e = |a: &str, b: &str| (a.to_string(), b.to_string());
    // web -> api -> shared; web -> lib (out of scope); self edge ignored.
    let edges = vec![
        e("web", "api"),
        e("api", "shared"),
        e("web", "lib"),
        e("api", "api"),
    ];
    let (dependents, outside) = declared_expansion(&s(&["web", "api"]), &edges);
    assert_eq!(dependents.get("api"), Some(&s(&["web"])));
    assert!(
        !dependents.contains_key("shared"),
        "never expands out of scope"
    );
    assert!(!dependents.contains_key("web"));
    assert_eq!(outside.get("api"), Some(&s(&["shared"])));
    assert_eq!(outside.get("web"), Some(&s(&["lib"])));
    // One hop only: shared in scope but web does not depend on it directly.
    let (dependents, _) = declared_expansion(&s(&["web", "shared"]), &edges);
    assert!(dependents.is_empty());
}

#[test]
fn cross_repo_retrieval_marks_declared_dependencies_in_scope_only() {
    use crate::storage::{StorageService, WorkspaceGroupRepoUpdate};
    let (_a, web) = canon_tmp();
    let (_b, api) = canon_tmp();
    let (_c, shared) = canon_tmp();
    write(
        &web,
        "src/client.rs",
        "pub fn call_orders_endpoint() { fetch_orders(); }\n",
    );
    write(
        &api,
        "src/orders.rs",
        "pub fn fetch_orders() -> Vec<Order> { load_orders() }\n",
    );
    write(
        &shared,
        "src/orders_model.rs",
        "pub struct Order; pub fn fetch_orders_model() {}\n",
    );

    let storage = StorageService::open_in_memory().unwrap();
    let g = storage.create_workspace_group("W").unwrap();
    let mut ids = Vec::new();
    for (p, name) in [(&web, "web"), (&api, "api"), (&shared, "shared")] {
        let g2 = storage
            .add_repo_to_workspace_group(&g.id, &p.to_string_lossy(), name)
            .unwrap();
        ids.push(
            g2.repos
                .iter()
                .find(|r| r.name == name)
                .unwrap()
                .workspace_id
                .clone(),
        );
    }
    let (web_id, api_id, shared_id) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
    for (repo, dep) in [(&web_id, &api_id), (&api_id, &shared_id)] {
        storage
            .update_workspace_group_repo(
                &g.id,
                repo,
                &WorkspaceGroupRepoUpdate {
                    depends_on: vec![dep.clone()],
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let db = ContextDb::open_in_memory().unwrap();
    indexed(&db, &g.id, &web_id, &web);
    indexed(&db, &g.id, &api_id, &api);
    indexed(&db, &g.id, &shared_id, &shared);

    let request = req(
        &g.id,
        &[&web_id, &api_id],
        "fetch_orders",
        ContextStrategy::Balanced,
    );
    let resolved = crate::commands::context::resolve_request_roots(&storage, &request).unwrap();
    let (mut dependents, mut outside) =
        crate::commands::context::declared_edges(&storage, &g.id, &request.repo_ids);
    let roots: Vec<RetrievalRoot> = resolved
        .into_iter()
        .map(|r| RetrievalRoot {
            declared_dependents: dependents.remove(&r.repo_id).unwrap_or_default(),
            declared_out_of_scope: outside.remove(&r.repo_id).unwrap_or_default(),
            repo_id: r.repo_id,
            canonical_root: r.canonical_root,
            ..Default::default()
        })
        .collect();
    let a = run(&db, &roots, &request);
    let api_items: Vec<_> = a.evidence.iter().filter(|e| e.repo_id == api_id).collect();
    assert!(!api_items.is_empty(), "{:?}", paths(&a));
    assert!(api_items.iter().all(|e| e
        .reason_codes
        .iter()
        .any(|r| r == reason::DECLARED_DEPENDENCY)));
    assert!(a.evidence.iter().filter(|e| e.repo_id == web_id).all(|e| !e
        .reason_codes
        .iter()
        .any(|r| r == reason::DECLARED_DEPENDENCY)));
    // The declared dependency outside the scope is never included.
    assert!(a.evidence.iter().all(|e| e.repo_id != shared_id));
    assert!(a.repo_ids.iter().all(|r| r != &shared_id));
    assert!(a
        .warnings
        .iter()
        .any(|w| w.starts_with("declared_dependency_out_of_scope") && w.contains(&shared_id)));

    // A repository of another workspace cannot be added to the scope.
    let (_d, foreign) = canon_tmp();
    let o = storage.create_workspace_group("Other").unwrap();
    let o = storage
        .add_repo_to_workspace_group(&o.id, &foreign.to_string_lossy(), "foreign")
        .unwrap();
    let foreign_id = o.repos[0].workspace_id.clone();
    let bad = req(
        &g.id,
        &[&web_id, &foreign_id],
        "x",
        ContextStrategy::Balanced,
    );
    assert!(crate::commands::context::resolve_request_roots(&storage, &bad).is_err());
    let (d, out) = crate::commands::context::declared_edges(&storage, &g.id, &bad.repo_ids);
    assert!(d.is_empty() && out.values().flatten().all(|x| x != &foreign_id));
}
