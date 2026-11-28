//! SC-14 memory and checkpoint tests on real temp folders.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tempfile::TempDir;

use super::*;
use crate::context::package;
use crate::context::retrieve::{ContextPurpose, ContextRequest, ContextStrategy, RetrievalRoot};
use crate::context::service::ContextService;

struct Fx {
    _tmp: TempDir,
    root: PathBuf,
    roots: Roots,
    db: ContextDb,
}

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    write(
        &root,
        "src/config.rs",
        "pub fn parse_config() {}\n// errors use AppError\nfn other() {}\n",
    );
    let roots: Roots = [("r".to_string(), root.clone())].into();
    Fx {
        _tmp: tmp,
        root,
        roots,
        db: ContextDb::open_in_memory().unwrap(),
    }
}

fn input(kind: MemoryKind, body: &str, propose: bool) -> MemoryInput {
    MemoryInput {
        repo_id: Some("r".into()),
        kind,
        body: body.into(),
        files: vec![SourceFileInput {
            repo_id: "r".into(),
            path: "src/config.rs".into(),
            start_line: 2,
            end_line: 2,
        }],
        task_id: None,
        review_run_id: None,
        propose,
        expires_ms: None,
    }
}

fn ids(f: &Fx) -> Vec<String> {
    retrieval_items(&f.db, "w", &["r".to_string()], None, &f.roots)
        .unwrap()
        .into_iter()
        .map(|e| e.relative_path)
        .collect()
}

#[test]
fn pending_is_not_retrieved_until_approved() {
    let f = fx();
    let c = create(
        &f.db,
        "w",
        &input(MemoryKind::Convention, "Errors use AppError", true),
        &f.roots,
    )
    .unwrap();
    assert_eq!(c.memory.status, MemoryStatus::Pending);
    assert_eq!(c.memory.origin, MemoryOrigin::User);
    assert_eq!(c.memory.source_refs.files[0].content_hash.len(), 64);
    assert!(ids(&f).is_empty());
    let a = approve(&f.db, "w", &c.memory.id, &f.roots).unwrap();
    assert_eq!(a.memory.status, MemoryStatus::Approved);
    assert_eq!(ids(&f), [format!("memory/{}", c.memory.id)]);
    // Rejected never shows up; only pending can be rejected.
    let p = create(
        &f.db,
        "w",
        &input(MemoryKind::Fact, "Something else", true),
        &f.roots,
    )
    .unwrap();
    reject(&f.db, "w", &p.memory.id).unwrap();
    assert!(reject(&f.db, "w", &p.memory.id).is_err());
    assert_eq!(ids(&f).len(), 1);
    // Another workspace sees nothing.
    assert!(get(&f.db, "other", &c.memory.id).is_err());
    assert!(
        retrieval_items(&f.db, "other", &["r".to_string()], None, &f.roots)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn approved_memory_enters_packages_with_reason_and_body() {
    let f = fx();
    let m = create(
        &f.db,
        "w",
        &input(MemoryKind::Decision, "Use SQLite FTS5", false),
        &f.roots,
    )
    .unwrap()
    .memory;
    let svc = ContextService::new(f.db, Arc::new(|_| {}));
    let req = ContextRequest {
        workspace_id: "w".into(),
        repo_ids: vec!["r".into()],
        task_id: None,
        purpose: ContextPurpose::Implement,
        query: "parse config".into(),
        budget_tokens: None,
        strategy: ContextStrategy::Balanced,
        explicit_paths: Vec::new(),
        include_diff: false,
        op_id: None,
    };
    let roots = [RetrievalRoot {
        repo_id: "r".into(),
        canonical_root: f.root.clone(),
        ..Default::default()
    }];
    let pkg = svc.retrieve(&roots, &req).unwrap();
    let ev = pkg
        .body
        .evidence
        .iter()
        .find(|e| e.kind == EvidenceKind::Memory)
        .expect("memory evidence");
    assert_eq!(ev.reason_codes, [reason::APPROVED_MEMORY]);
    let alloc = &pkg.body.allocation[category::MEMORY];
    assert_eq!(alloc.allocated, 1_000);
    assert!(alloc.used > 0 && alloc.used <= alloc.allocated);
    let map: HashMap<String, PathBuf> = [("r".to_string(), f.root.clone())].into();
    let md = package::render(
        &svc.package_preview("w", &pkg.package_id, &map).unwrap(),
        &HashMap::new(),
    );
    assert!(md.contains("[decision] Use SQLite FTS5"));
    // Deleted after packaging: the preview omits it.
    delete(svc.db(), "w", &m.id).unwrap();
    let pv = svc.package_preview("w", &pkg.package_id, &map).unwrap();
    let item = pv
        .items
        .iter()
        .find(|i| i.evidence.kind == EvidenceKind::Memory)
        .unwrap();
    assert!(item.body.is_none());
    svc.shutdown();
}

#[test]
fn source_edit_marks_stale_and_excludes() {
    let f = fx();
    let m = create(
        &f.db,
        "w",
        &input(MemoryKind::Convention, "Errors use AppError", false),
        &f.roots,
    )
    .unwrap()
    .memory;
    assert_eq!(ids(&f).len(), 1);
    write(
        &f.root,
        "src/config.rs",
        "pub fn parse_config() {}\n// errors use anyhow now\nfn other() {}\n",
    );
    assert!(ids(&f).is_empty());
    let after = get(&f.db, "w", &m.id).unwrap();
    assert_eq!(after.status, MemoryStatus::Stale);
    assert!(after
        .status_reason
        .unwrap()
        .contains("source changed: src/config.rs:2-2"));
    // Re-approving binds it to the current lines.
    approve(&f.db, "w", &m.id, &f.roots).unwrap();
    assert_eq!(ids(&f).len(), 1);
    // A removed file is stale too (on list).
    fs::remove_file(f.root.join("src/config.rs")).unwrap();
    let l = list(&f.db, "w", &f.roots).unwrap();
    assert_eq!(l[0].status, MemoryStatus::Stale);
}

#[test]
fn expired_memory_is_stale() {
    let f = fx();
    let mut i = input(MemoryKind::Fact, "Temporary fact", false);
    i.expires_ms = Some(1);
    create(&f.db, "w", &i, &f.roots).unwrap();
    assert!(ids(&f).is_empty());
    let l = list(&f.db, "w", &f.roots).unwrap();
    assert_eq!(l[0].status_reason.as_deref(), Some("expired"));
}

#[test]
fn secrets_and_bad_input_are_refused() {
    let f = fx();
    let token = ["ghp_", "abcdefghijklmnopqrstuvwxyz0123456789"].concat();
    let body = format!("Deploy with {token}");
    let err = create(&f.db, "w", &input(MemoryKind::Fact, &body, false), &f.roots).unwrap_err();
    assert!(err.to_string().contains("secret"));
    assert!(all(&f.db, "w").unwrap().is_empty());
    let big = "x".repeat(MAX_BODY_BYTES + 1);
    assert!(create(&f.db, "w", &input(MemoryKind::Fact, &big, false), &f.roots).is_err());
    assert!(create(&f.db, "w", &input(MemoryKind::Fact, "  ", false), &f.roots).is_err());
    for bad in ["../x", "/etc/passwd", ".env"] {
        let mut i = input(MemoryKind::Fact, "ok", false);
        i.files[0].path = bad.into();
        assert!(create(&f.db, "w", &i, &f.roots).is_err(), "{bad}");
    }
    let mut i = input(MemoryKind::Fact, "ok", false);
    i.files[0].repo_id = "elsewhere".into();
    assert!(create(&f.db, "w", &i, &f.roots).is_err());
    assert!(create(
        &f.db,
        "w",
        &input(MemoryKind::Checkpoint, "x", false),
        &f.roots
    )
    .is_err());
    let m = create(&f.db, "w", &input(MemoryKind::Fact, "ok", false), &f.roots)
        .unwrap()
        .memory;
    assert!(edit(&f.db, "w", &m.id, &body, None).is_err());
    let e = edit(&f.db, "w", &m.id, "better", Some(MemoryKind::Decision))
        .unwrap()
        .memory;
    assert_eq!((e.body.as_str(), e.kind), ("better", MemoryKind::Decision));
}

#[test]
fn contradiction_is_offered_and_supersede_chains() {
    let f = fx();
    let a = create(
        &f.db,
        "w",
        &input(MemoryKind::Convention, "Errors use AppError", false),
        &f.roots,
    )
    .unwrap();
    assert!(a.conflicts.is_empty());
    let b = create(
        &f.db,
        "w",
        &input(MemoryKind::Convention, "Errors use thiserror", false),
        &f.roots,
    )
    .unwrap();
    assert_eq!(b.conflicts.len(), 1);
    assert_eq!(b.conflicts[0].id, a.memory.id);
    // Not overwritten silently: both stay approved until the user chooses.
    assert_eq!(
        get(&f.db, "w", &a.memory.id).unwrap().status,
        MemoryStatus::Approved
    );
    // A different kind is not a contradiction.
    let other = create(
        &f.db,
        "w",
        &input(MemoryKind::Fact, "Some fact", false),
        &f.roots,
    )
    .unwrap();
    assert!(other.conflicts.is_empty());

    let s = supersede(&f.db, "w", &b.memory.id, &a.memory.id).unwrap();
    assert_eq!(s.supersedes_id.as_deref(), Some(a.memory.id.as_str()));
    let old = get(&f.db, "w", &a.memory.id).unwrap();
    assert_eq!(old.status, MemoryStatus::Superseded);
    assert!(supersede(&f.db, "w", &b.memory.id, &a.memory.id).is_err());
    let c = create(
        &f.db,
        "w",
        &input(MemoryKind::Convention, "Errors use AppError v2", false),
        &f.roots,
    )
    .unwrap();
    assert_eq!(c.conflicts.len(), 1);
    supersede(&f.db, "w", &c.memory.id, &b.memory.id).unwrap();
    let chain: Vec<Option<String>> = [&c.memory.id, &b.memory.id, &a.memory.id]
        .iter()
        .map(|id| get(&f.db, "w", id).unwrap().supersedes_id)
        .collect();
    assert_eq!(
        chain,
        [Some(b.memory.id.clone()), Some(a.memory.id.clone()), None]
    );
    assert_eq!(ids(&f).len(), 2); // c and the fact
    assert!(supersede(&f.db, "w", &c.memory.id, &c.memory.id).is_err());
    // A pending record cannot supersede.
    let p = create(
        &f.db,
        "w",
        &input(MemoryKind::Convention, "pending", true),
        &f.roots,
    )
    .unwrap();
    assert!(supersede(&f.db, "w", &p.memory.id, &c.memory.id).is_err());
}

#[test]
fn review_proposals_are_pending_with_origin_review() {
    let f = fx();
    let mut i = input(MemoryKind::Convention, "Remember: no unwrap in IPC", true);
    i.review_run_id = Some("run-1".into());
    let m = create(&f.db, "w", &i, &f.roots).unwrap().memory;
    assert_eq!(m.origin, MemoryOrigin::Review);
    assert_eq!(m.status, MemoryStatus::Pending);
    assert_eq!(m.source_refs.review_run_id.as_deref(), Some("run-1"));
}

fn facts(tree: &str, result: &str) -> CheckpointFacts {
    CheckpointFacts {
        task_title: "Login".into(),
        requirement_keys: vec!["REQ-001".into()],
        change_set: vec![ChangeSetFact {
            repo_id: "r".into(),
            tree_id: Some(tree.into()),
        }],
        validation: vec![ValidationFact {
            label: "unit".into(),
            result: result.into(),
        }],
        blockers: vec!["Waiting on API".into()],
        next_steps: "Wire the form".into(),
    }
}

#[test]
fn checkpoint_create_and_restore() {
    let f = fx();
    assert!(restore(&f.db, "w", "t1", &facts("a", "passed"))
        .unwrap()
        .checkpoint
        .is_none());
    let c = create_checkpoint(&f.db, "w", Some("r".into()), "t1", facts("a", "passed")).unwrap();
    assert_eq!(c.kind, MemoryKind::Checkpoint);
    assert!(c.body.contains("Task: Login"));
    assert!(c.body.contains("REQ-001"));
    assert!(c.body.contains("Next steps: Wire the form"));
    let same = restore(&f.db, "w", "t1", &facts("a", "passed")).unwrap();
    assert_eq!(same.checkpoint.unwrap().id, c.id);
    assert!(same.stale_items.is_empty());
    let mut now = facts("b", "failed");
    now.blockers.clear();
    let r = restore(&f.db, "w", "t1", &now).unwrap();
    assert_eq!(r.stale_items.len(), 3, "{:?}", r.stale_items);
    // The checkpoint only reaches packages of its own task.
    let only = |task: Option<&str>| {
        retrieval_items(&f.db, "w", &["r".to_string()], task, &f.roots)
            .unwrap()
            .len()
    };
    assert_eq!(only(None), 0);
    assert_eq!(only(Some("t2")), 0);
    assert_eq!(only(Some("t1")), 1);
    // A secret in the note is refused.
    let mut bad = facts("a", "passed");
    bad.next_steps = ["password=", "hunter2hunter2"].concat();
    assert!(create_checkpoint(&f.db, "w", None, "t1", bad).is_err());
}

#[test]
fn delete_and_export() {
    let f = fx();
    let a = create(
        &f.db,
        "w",
        &input(MemoryKind::Decision, "Keep IPC typed", false),
        &f.roots,
    )
    .unwrap()
    .memory;
    create(
        &f.db,
        "w",
        &input(MemoryKind::Fact, "Pending fact", true),
        &f.roots,
    )
    .unwrap();
    create(
        &f.db,
        "x",
        &input(MemoryKind::Fact, "Other workspace", false),
        &f.roots,
    )
    .unwrap();
    let json = export(&f.db, "w").unwrap();
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["memories"].as_array().unwrap().len(), 2);
    assert!(json.contains("Keep IPC typed"));
    assert!(!json.contains("Other workspace"));
    assert!(!json.contains(&*f.root.to_string_lossy()));
    assert!(!json.contains("workspaceId"));
    delete(&f.db, "w", &a.id).unwrap();
    assert!(get(&f.db, "w", &a.id).is_err());
    assert!(delete(&f.db, "w", &a.id).is_err());
    assert_eq!(delete_all(&f.db, "w").unwrap(), 1);
    assert!(all(&f.db, "w").unwrap().is_empty());
    assert_eq!(all(&f.db, "x").unwrap().len(), 1);
}

#[test]
fn task_proposals_have_origin_task_and_edits_recheck_conflicts() {
    let f = fx();
    let mut i = input(MemoryKind::Decision, "From the task", true);
    i.task_id = Some("t1".into());
    let p = create(&f.db, "w", &i, &f.roots).unwrap().memory;
    assert_eq!(
        (p.origin, p.status),
        (MemoryOrigin::Task, MemoryStatus::Pending)
    );
    let a = create(
        &f.db,
        "w",
        &input(MemoryKind::Convention, "One", false),
        &f.roots,
    )
    .unwrap()
    .memory;
    let b = create(&f.db, "w", &input(MemoryKind::Fact, "Two", false), &f.roots)
        .unwrap()
        .memory;
    // Editing b into a convention on the same range now contradicts a.
    let e = edit(
        &f.db,
        "w",
        &b.id,
        "Two, now a convention",
        Some(MemoryKind::Convention),
    )
    .unwrap();
    assert_eq!(e.conflicts.len(), 1);
    assert_eq!(e.conflicts[0].id, a.id);
}

#[test]
fn retrieval_and_staleness_are_not_capped() {
    let f = fx();
    for n in 0..(MAX_LIST + 20) {
        let mut i = input(MemoryKind::Fact, &format!("fact {n}"), n % 2 == 0);
        i.files.clear();
        create(&f.db, "w", &i, &f.roots).unwrap();
    }
    let approved = retrieval_items(&f.db, "w", &["r".to_string()], None, &f.roots).unwrap();
    assert_eq!(approved.len(), (MAX_LIST + 20) / 2);
    assert_eq!(live(&f.db, "w").unwrap().len(), MAX_LIST + 20);
    assert_eq!(all(&f.db, "w").unwrap().len(), MAX_LIST);
}

#[test]
fn hash_cache_follows_size_and_mtime() {
    let f = fx();
    let r = SourceFileRef {
        repo_id: "r".into(),
        path: "src/config.rs".into(),
        start_line: 2,
        end_line: 2,
        content_hash: String::new(),
    };
    let h1 = hash_lines(&f.roots, &r).unwrap();
    assert_eq!(hash_lines(&f.roots, &r).unwrap(), h1);
    write(
        &f.root,
        "src/config.rs",
        "pub fn parse_config() {}\n// changed line here!!\nfn other() {}\n",
    );
    assert_ne!(hash_lines(&f.roots, &r).unwrap(), h1);
}
