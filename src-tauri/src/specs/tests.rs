//! Storage, path and lifecycle tests for native specs (SC-04).

use std::fs;
use std::path::PathBuf;

use tempfile::TempDir;

use super::*;
use crate::storage::StorageService;

struct Fx {
    svc: StorageService,
    _tmp: TempDir,
    base: PathBuf,
    ws: String,
    repo: String,
    other_ws: String,
    other_repo: String,
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    for d in ["api", "other"] {
        fs::create_dir(base.join(d)).unwrap();
    }
    let svc = StorageService::open_in_memory().unwrap();
    let g = svc.create_workspace_group("W").unwrap();
    let g = svc
        .add_repo_to_workspace_group(&g.id, base.join("api").to_str().unwrap(), "api")
        .unwrap();
    let o = svc.create_workspace_group("O").unwrap();
    let o = svc
        .add_repo_to_workspace_group(&o.id, base.join("other").to_str().unwrap(), "other")
        .unwrap();
    Fx {
        repo: g.repos[0].workspace_id.clone(),
        ws: g.id,
        other_repo: o.repos[0].workspace_id.clone(),
        other_ws: o.id,
        svc,
        base,
        _tmp: tmp,
    }
}

fn spec_md(d: &SpecDetail) -> &SpecFileContent {
    d.files
        .iter()
        .find(|f| f.file == SpecFileKind::Spec)
        .unwrap()
}

fn save(f: &Fx, d: &SpecDetail, content: &str) -> Result<SpecDetail, AppError> {
    save_spec_file(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecFileKind::Spec,
        content,
        Some(&spec_md(d).hash),
        None,
    )
}

#[test]
fn create_uses_template_sequential_ids_and_manifest() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "Login rate limit").unwrap();
    assert_eq!(a.summary.spec_key, "SPEC-001");
    assert_eq!(a.summary.rel_dir, ".nostd/specs/SPEC-001-login-rate-limit");
    assert_eq!(a.summary.state, SpecState::Draft);
    assert_eq!(a.summary.current_revision, 1);
    assert_eq!(a.requirements.len(), 1);
    let dir = f.base.join("api").join(&a.summary.rel_dir);
    // Template round trip: bytes on disk are exactly the template.
    let bytes = fs::read(dir.join("spec.md")).unwrap();
    assert_eq!(bytes, parser::spec_template("Login rate limit").as_bytes());
    assert_eq!(spec_md(&a).content.as_bytes(), bytes.as_slice());
    let manifest = fs::read_to_string(dir.join("manifest.json")).unwrap();
    let m = files::parse_manifest(manifest.as_bytes()).unwrap();
    assert_eq!(m.id, "SPEC-001");
    assert_eq!(m.state, "draft");
    assert_eq!(m.scope[0].name, "api");
    assert!(!manifest.contains(f.base.to_str().unwrap()));
    // Only spec.md and manifest.json exist; optional files are not created.
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);

    let b = create_spec(&f.svc, &f.ws, &f.repo, "日本語").unwrap();
    assert_eq!(b.summary.spec_key, "SPEC-002");
    assert!(b.summary.rel_dir.ends_with("SPEC-002-spec"));
    // A folder created outside nostd counts for numbering.
    fs::create_dir_all(dir.parent().unwrap().join("SPEC-010-manual")).unwrap();
    fs::write(
        dir.parent().unwrap().join("SPEC-010-manual/spec.md"),
        "# Manual\n",
    )
    .unwrap();
    let c = create_spec(&f.svc, &f.ws, &f.repo, "Next").unwrap();
    assert_eq!(c.summary.spec_key, "SPEC-011");
    let page = list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
    assert_eq!(page.total, 4);
    assert!(page.specs.iter().any(|s| s.title == "Manual"));
}

#[test]
fn title_validation() {
    let f = fx();
    for bad in [
        "",
        "  ",
        "a\nb",
        &"x".repeat(201),
        "token ghp_abcdefghijklmnopqrstuvwxyz0123456789",
    ] {
        assert!(create_spec(&f.svc, &f.ws, &f.repo, bad).is_err(), "{bad}");
    }
}

#[test]
fn saving_is_byte_exact_and_extracts_requirements() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    // Saving the same bytes is not a new revision.
    let same = save(&f, &a, &spec_md(&a).content.clone()).unwrap();
    assert_eq!(same.summary.current_revision, 1);
    let text = "---\nowner: x\n---\r\n# T\r\n\r\n## Glossary\r\nunknown section ✓\r\n## Functional requirements\r\n- REQ-001: a\r\n- REQ-002: Users can log out\r\n## Assumptions and open questions\r\n- Q-001: Which IdP?\r\n";
    let b = save(&f, &a, text).unwrap();
    assert_eq!(b.summary.current_revision, 2);
    let disk = fs::read(f.base.join("api").join(&b.summary.rel_dir).join("spec.md")).unwrap();
    assert_eq!(disk, text.as_bytes());
    assert_eq!(b.requirements.len(), 2);
    assert_eq!(b.summary.requirement_count, 2);
    assert_eq!(b.summary.open_question_count, 1);
    assert_eq!(b.clarifications[0].key, "Q-001");
    assert_eq!(b.revisions.len(), 2);
    assert_eq!(b.revisions[0].parent_revision, Some(1));
    assert_eq!(b.revisions[0].sha256, files::sha256_hex(text.as_bytes()));
    // Manifest follows the revision.
    let m = fs::read_to_string(
        f.base
            .join("api")
            .join(&b.summary.rel_dir)
            .join("manifest.json"),
    )
    .unwrap();
    assert!(m.contains("\"revision\": 2"));
}

#[test]
fn stale_hash_is_a_conflict_with_the_current_hash() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let path = f.base.join("api").join(&a.summary.rel_dir).join("spec.md");
    fs::write(&path, "# Edited elsewhere\n- REQ-001: x\n").unwrap();
    let err = save(&f, &a, "# Mine\n").unwrap_err();
    match err {
        AppError::ArtifactConflict { current_hash, .. } => {
            assert_eq!(
                current_hash,
                Some(files::sha256_hex(b"# Edited elsewhere\n- REQ-001: x\n"))
            )
        }
        e => panic!("{e:?}"),
    }
    // The disk is untouched; the external edit is indexed lazily on get.
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "# Edited elsewhere\n- REQ-001: x\n"
    );
    let g = get_spec(&f.svc, &f.ws, &a.summary.id).unwrap();
    assert_eq!(g.summary.current_revision, 2);
    assert_eq!(g.summary.title, "Edited elsewhere");
    assert_eq!(g.revisions[0].note.as_deref(), Some("Changed on disk"));
    // Overwrite after an explicit confirm = save with the current hash.
    let s = save(&f, &g, "# Mine\n").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "# Mine\n");
    assert_eq!(s.summary.current_revision, 3);
    // A file that must not exist yet.
    let err = save_spec_file(
        &f.svc,
        &f.ws,
        &s.summary.id,
        SpecFileKind::Plan,
        "p",
        Some("abc"),
        None,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        AppError::ArtifactConflict {
            current_hash: None,
            ..
        }
    ));
    let p = save_spec_file(
        &f.svc,
        &f.ws,
        &s.summary.id,
        SpecFileKind::Plan,
        "# Plan\n",
        None,
        None,
    )
    .unwrap();
    assert_eq!(p.files.len(), 2);
}

#[test]
fn size_limit() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let big = "a".repeat(MAX_SPEC_FILE_BYTES as usize + 1);
    assert!(matches!(
        save(&f, &a, &big),
        Err(AppError::FileTooLarge { .. })
    ));
}

#[cfg(unix)]
#[test]
fn symlinks_and_other_workspaces_are_rejected() {
    use std::os::unix::fs::symlink;
    let f = fx();
    // Repository of another workspace.
    assert!(create_spec(&f.svc, &f.ws, &f.other_repo, "T").is_err());
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    assert!(matches!(
        get_spec(&f.svc, &f.other_ws, &a.summary.id),
        Err(AppError::NotFound(_))
    ));
    // The spec folder replaced by a symlink to outside the repository.
    let specs = f.base.join("api/.nostd/specs");
    let dir = specs.join("SPEC-001-t");
    fs::create_dir_all(f.base.join("other/evil")).unwrap();
    fs::write(f.base.join("other/evil/spec.md"), "# Evil\n").unwrap();
    fs::remove_dir_all(&dir).unwrap();
    symlink(f.base.join("other/evil"), &dir).unwrap();
    assert!(matches!(
        get_spec(&f.svc, &f.ws, &a.summary.id),
        Err(AppError::PathEscape(_))
    ));
    assert!(save(&f, &a, "# x\n").is_err());
    assert_eq!(
        fs::read_to_string(f.base.join("other/evil/spec.md")).unwrap(),
        "# Evil\n"
    );
    // A symlinked .nostd in a fresh repository.
    let f2 = fx();
    symlink(f2.base.join("other"), f2.base.join("api/.nostd")).unwrap();
    assert!(matches!(
        create_spec(&f2.svc, &f2.ws, &f2.repo, "T"),
        Err(AppError::PathEscape(_))
    ));
}

#[test]
fn transitions_archive_restore_and_approval_gate() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let id = a.summary.id.clone();
    assert!(!a.allowed_transitions.contains(&SpecState::Approved));
    let err = transition_spec(&f.svc, &f.ws, &id, SpecState::Approved, 1).unwrap_err();
    assert!(err.to_string().contains("Approve spec"));
    assert!(matches!(
        transition_spec(&f.svc, &f.ws, &id, SpecState::Clarifying, 7),
        Err(AppError::Conflict(_))
    ));
    let c = transition_spec(&f.svc, &f.ws, &id, SpecState::Clarifying, 1).unwrap();
    assert_eq!(c.summary.state, SpecState::Clarifying);
    let w = transition_spec(&f.svc, &f.ws, &id, SpecState::AwaitingApproval, 1).unwrap();
    assert_eq!(w.summary.state, SpecState::AwaitingApproval);
    let ar = transition_spec(&f.svc, &f.ws, &id, SpecState::Archived, 1).unwrap();
    assert!(ar.summary.archived);
    assert_eq!(ar.allowed_transitions, [SpecState::Draft]);
    assert!(save(&f, &ar, "# x\n").is_err());
    let list = list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
    assert_eq!(list.total, 0);
    let filter = SpecListFilter {
        include_archived: true,
        ..Default::default()
    };
    assert_eq!(
        list_specs(&f.svc, &f.ws, &filter, None, None)
            .unwrap()
            .total,
        1
    );
    let m = fs::read_to_string(
        f.base
            .join("api")
            .join(&ar.summary.rel_dir)
            .join("manifest.json"),
    )
    .unwrap();
    assert!(m.contains("\"archived\""));
    let r = transition_spec(&f.svc, &f.ws, &id, SpecState::Draft, 1).unwrap();
    assert_eq!(r.summary.state, SpecState::Draft);
    assert!(!r.summary.archived);
}

#[test]
fn table_is_sane() {
    for s in SpecState::ALL {
        assert!(!s.allowed_next().contains(&s));
        assert!(!spec_manual_targets(s).contains(&SpecState::Approved));
    }
    assert!(check_spec_transition(SpecState::Draft, SpecState::Superseded).is_err());
    assert_eq!(SpecState::trusted_from_manifest("approved"), None);
    assert_eq!(
        SpecState::trusted_from_manifest("clarifying"),
        Some(SpecState::Clarifying)
    );
}

#[test]
fn manifest_cannot_grant_approval() {
    let f = fx();
    let dir = f.base.join("api/.nostd/specs/SPEC-001-x");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("spec.md"), "# X\n").unwrap();
    fs::write(
        dir.join("manifest.json"),
        r#"{"schema":1,"id":"SPEC-001","title":"X","state":"approved","createdAt":1,"revision":9}"#,
    )
    .unwrap();
    let page = list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
    assert_eq!(page.specs[0].state, SpecState::Draft);
}

#[test]
fn clarifications_blocking_gate_and_file_answers() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let text = "# T\n## Assumptions and open questions\n- Q-001: Which IdP?\n- Q-002: Limit?\n  - Answer: 5 per minute\n";
    let b = save(&f, &a, text).unwrap();
    let id = b.summary.id.clone();
    assert_eq!(b.clarifications[1].status, ClarificationStatus::Answered);
    assert_eq!(b.clarifications[1].answer_source.as_deref(), Some("file"));
    let c = set_clarification(
        &f.svc,
        &f.ws,
        &id,
        "Q-001",
        None,
        ClarificationStatus::Blocking,
    )
    .unwrap();
    assert_eq!(c.summary.open_question_count, 1);
    let err = transition_spec(&f.svc, &f.ws, &id, SpecState::AwaitingApproval, 2).unwrap_err();
    assert!(err.to_string().contains("Q-001"));
    assert!(set_clarification(
        &f.svc,
        &f.ws,
        &id,
        "Q-001",
        None,
        ClarificationStatus::Answered
    )
    .is_err());
    let d = set_clarification(
        &f.svc,
        &f.ws,
        &id,
        "Q-001",
        Some("Okta"),
        ClarificationStatus::Answered,
    )
    .unwrap();
    assert_eq!(d.summary.open_question_count, 0);
    // A file answer is changed in the file only.
    assert!(set_clarification(
        &f.svc,
        &f.ws,
        &id,
        "Q-002",
        Some("10"),
        ClarificationStatus::Answered
    )
    .is_err());
    assert!(set_clarification(
        &f.svc,
        &f.ws,
        &id,
        "Q-002",
        None,
        ClarificationStatus::Assumed
    )
    .is_ok());
    assert!(set_clarification(
        &f.svc,
        &f.ws,
        &id,
        "Q-009",
        Some("x"),
        ClarificationStatus::Answered
    )
    .is_err());
    // Local answers survive edits elsewhere in the file; the markdown is untouched.
    let g = get_spec(&f.svc, &f.ws, &id).unwrap();
    let e = save(&f, &g, &format!("{text}\n## Notes\nmore\n")).unwrap();
    let q1 = e.clarifications.iter().find(|q| q.key == "Q-001").unwrap();
    assert_eq!(q1.answer.as_deref(), Some("Okta"));
    assert!(!spec_md(&e).content.contains("Okta"));
    assert!(transition_spec(
        &f.svc,
        &f.ws,
        &id,
        SpecState::AwaitingApproval,
        e.summary.current_revision
    )
    .is_ok());
}

#[test]
fn export_is_portable_and_refuses_secrets_and_paths() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let x = export_spec(&f.svc, &f.ws, &a.summary.id).unwrap();
    assert_eq!(x.dir_name, "SPEC-001-t");
    let names: Vec<_> = x.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["spec.md", "manifest.json"]);
    let root = f.base.to_string_lossy().into_owned();
    assert!(x.files.iter().all(|e| !e.content.contains(&root)));
    let b = save(&f, &a, &format!("# T\nSee {}/api/src\n", root)).unwrap();
    assert!(export_spec(&f.svc, &f.ws, &b.summary.id)
        .unwrap_err()
        .to_string()
        .contains("absolute path"));
    let c = save(
        &f,
        &b,
        "# T\nkey ghp_abcdefghijklmnopqrstuvwxyz0123456789\n",
    )
    .unwrap();
    assert!(export_spec(&f.svc, &f.ws, &c.summary.id)
        .unwrap_err()
        .to_string()
        .contains("secret"));
}

#[test]
fn missing_folder_and_list_search() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "Alpha login").unwrap();
    create_spec(&f.svc, &f.ws, &f.repo, "Beta").unwrap();
    let q = SpecListFilter {
        query: Some("LOGIN".into()),
        ..Default::default()
    };
    let page = list_specs(&f.svc, &f.ws, &q, None, None).unwrap();
    assert_eq!(page.total, 1);
    let q = SpecListFilter {
        query: Some("%".into()),
        ..Default::default()
    };
    assert_eq!(list_specs(&f.svc, &f.ws, &q, None, None).unwrap().total, 0);
    let page = list_specs(&f.svc, &f.ws, &SpecListFilter::default(), Some(1), None).unwrap();
    assert_eq!(page.next_offset, Some(1));
    fs::remove_dir_all(f.base.join("api").join(&a.summary.rel_dir)).unwrap();
    let page = list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
    assert!(
        page.specs
            .iter()
            .find(|s| s.id == a.summary.id)
            .unwrap()
            .missing
    );
    let g = get_spec(&f.svc, &f.ws, &a.summary.id).unwrap();
    assert!(g.diagnostics.iter().any(|d| d.code == "folder_missing"));
}

#[test]
fn task_links_only_to_specs_of_its_workspace() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let scope = crate::workspace::scope::resolve_scope(
        &f.svc,
        &RepoScope {
            workspace_id: f.ws.clone(),
            repo_ids: vec![f.repo.clone()],
            ..Default::default()
        },
    )
    .unwrap();
    let t = f.svc.create_task(&scope, "Task", "").unwrap();
    let linked = f
        .svc
        .set_task_spec(
            &f.ws,
            &t.summary.id,
            t.summary.revision,
            Some(&a.summary.id),
        )
        .unwrap();
    assert_eq!(linked.spec_id.as_deref(), Some(a.summary.id.as_str()));
    assert!(matches!(
        f.svc
            .set_task_spec(&f.ws, &t.summary.id, t.summary.revision, None),
        Err(AppError::Conflict(_))
    ));
    let g = get_spec(&f.svc, &f.ws, &a.summary.id).unwrap();
    assert_eq!(g.linked_tasks.len(), 1);
    // A spec of another workspace.
    let o = create_spec(&f.svc, &f.other_ws, &f.other_repo, "O").unwrap();
    assert!(f
        .svc
        .set_task_spec(
            &f.ws,
            &t.summary.id,
            linked.summary.revision,
            Some(&o.summary.id)
        )
        .is_err());
    let un = f
        .svc
        .set_task_spec(&f.ws, &t.summary.id, linked.summary.revision, None)
        .unwrap();
    assert_eq!(un.spec_id, None);
}

#[test]
fn upgrades_a_v14_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("v14.db");
    {
        let mut conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::storage::apply_migrations_through_for_tests(&mut conn, 14).unwrap();
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name = 'specifications'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(n, 0);
        conn.execute_batch(
            "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                 VALUES ('g1', 'Old', NULL, 1, 1);",
        )
        .unwrap();
    }
    let svc = StorageService::open_path(&db).unwrap();
    assert_eq!(
        svc.list_specs("g1", &SpecListFilter::default(), None, None)
            .unwrap()
            .total,
        0
    );
    assert_eq!(svc.list_tasks("g1", None, None, None).unwrap().total, 0);
}

#[test]
fn crlf_round_trip_keeps_the_bytes() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let crlf = "# T\r\n\r\n## Functional requirements\r\n- REQ-001: a\r\n";
    let b = save(&f, &a, crlf).unwrap();
    let path = f.base.join("api").join(&b.summary.rel_dir).join("spec.md");
    // The editor (a textarea) hands back LF text; the hint restores CRLF.
    let edited = spec_md(&b).content.replace("\r\n", "\n");
    let c = save_spec_file(
        &f.svc,
        &f.ws,
        &b.summary.id,
        SpecFileKind::Spec,
        &edited,
        Some(&spec_md(&b).hash),
        Some(LineEnding::Crlf),
    )
    .unwrap();
    assert_eq!(fs::read(&path).unwrap(), crlf.as_bytes());
    assert_eq!(c.summary.current_revision, b.summary.current_revision);
    assert_eq!(
        apply_line_ending("a\nb\r\nc", LineEnding::Crlf),
        "a\r\nb\r\nc"
    );
    assert_eq!(apply_line_ending("a\nb", LineEnding::Lf), "a\nb");
}

#[test]
fn non_utf8_spec_is_read_only() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let path = f.base.join("api").join(&a.summary.rel_dir).join("spec.md");
    fs::write(&path, b"# T\n\xff\xfe bad\n").unwrap();
    let g = get_spec(&f.svc, &f.ws, &a.summary.id).unwrap();
    assert!(!spec_md(&g).utf8);
    assert!(g.diagnostics.iter().any(|d| d.code == "invalid_utf8"));
    assert!(matches!(
        save(&f, &g, "# T\n"),
        Err(AppError::BinaryOrInvalidUtf8(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"# T\n\xff\xfe bad\n");
}

#[test]
fn concurrent_creates_get_distinct_numbers_and_saves_serialise() {
    let f = std::sync::Arc::new(fx());
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let f = f.clone();
            std::thread::spawn(move || {
                create_spec(&f.svc, &f.ws, &f.repo, &format!("Spec {i}"))
                    .unwrap()
                    .summary
                    .spec_key
            })
        })
        .collect();
    let mut keys: Vec<String> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 8);
    // Two saves from the same base hash: exactly one wins, one conflicts.
    let a = get_spec(
        &f.svc,
        &f.ws,
        &list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None)
            .unwrap()
            .specs[0]
            .id,
    )
    .unwrap();
    let results: Vec<_> = (0..2)
        .map(|i| {
            let f = f.clone();
            let a = a.clone();
            std::thread::spawn(move || save(&f, &a, &format!("# Writer {i}\n")))
        })
        .map(|h| h.join().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(results
        .iter()
        .any(|r| matches!(r, Err(AppError::ArtifactConflict { .. }))));
}

#[test]
fn duplicate_numbers_on_disk_are_diagnosed() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "First").unwrap();
    let dup = f.base.join("api/.nostd/specs/SPEC-001-copy");
    fs::create_dir_all(&dup).unwrap();
    fs::write(dup.join("spec.md"), "# Copy\n").unwrap();
    list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
    let g = get_spec(&f.svc, &f.ws, &a.summary.id).unwrap();
    let d = g
        .diagnostics
        .iter()
        .find(|d| d.code == "duplicate_spec_id")
        .unwrap();
    assert!(d.message.contains("SPEC-001-copy"));
    // The next number skips both.
    let n = create_spec(&f.svc, &f.ws, &f.repo, "Next").unwrap();
    assert_eq!(n.summary.spec_key, "SPEC-002");
}

#[test]
fn opening_a_missing_spec_marks_only_that_spec() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "A").unwrap();
    let b = create_spec(&f.svc, &f.ws, &f.repo, "B").unwrap();
    fs::remove_dir_all(f.base.join("api").join(&a.summary.rel_dir)).unwrap();
    get_spec(&f.svc, &f.ws, &a.summary.id).unwrap();
    assert!(f.svc.spec_summary(&f.ws, &a.summary.id).unwrap().missing);
    assert!(!f.svc.spec_summary(&f.ws, &b.summary.id).unwrap().missing);
}

#[test]
fn absolute_path_detection() {
    for yes in [
        "see /Users/alice/x",
        "(/home/bob/src)",
        "`/Volumes/Data/a`",
        "/private/var/x",
        "at /tmp/build",
        "C:\\Users\\bob",
        "path d:\\work",
    ] {
        assert!(contains_absolute_path(yes), "{yes}");
    }
    for no in [
        "https://example.com/Users/x",
        "relative src/Users/x",
        "/usr/bin",
        "a/tmp/b",
        "ratio 3:\\",
        "/Users/",
    ] {
        assert!(!contains_absolute_path(no), "{no}");
    }
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    let b = save(&f, &a, "# T\nLogs in /home/ci/build/out\n").unwrap();
    assert!(export_spec(&f.svc, &f.ws, &b.summary.id)
        .unwrap_err()
        .to_string()
        .contains("absolute path"));
}

#[test]
fn task_link_refuses_specs_whose_repo_left_the_workspace() {
    let f = fx();
    let a = create_spec(&f.svc, &f.ws, &f.repo, "T").unwrap();
    fs::create_dir(f.base.join("web")).unwrap();
    let g = f
        .svc
        .add_repo_to_workspace_group(&f.ws, f.base.join("web").to_str().unwrap(), "web")
        .unwrap();
    let web = g.repos[1].workspace_id.clone();
    let scope = crate::workspace::scope::resolve_scope(
        &f.svc,
        &RepoScope {
            workspace_id: f.ws.clone(),
            repo_ids: vec![web.clone()],
            ..Default::default()
        },
    )
    .unwrap();
    let t = f.svc.create_task(&scope, "Task", "").unwrap();
    f.svc
        .remove_repo_from_workspace_group(&f.ws, &f.repo)
        .unwrap();
    assert!(f
        .svc
        .set_task_spec(
            &f.ws,
            &t.summary.id,
            t.summary.revision,
            Some(&a.summary.id)
        )
        .is_err());
}
