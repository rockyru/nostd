//! Spec Kit discovery / preview / import tests (SC-05). Each test copies a
//! fixture from `tests/fixtures/speckit/` into a temp repository.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::*;
use crate::specs::{get_spec, list_specs, save_spec_file, transition_spec};
use crate::storage::{SpecListFilter, SpecState, StorageService};

struct Fx {
    svc: StorageService,
    _tmp: TempDir,
    root: PathBuf,
    ws: String,
    repo: String,
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for e in fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dest = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dest);
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}

fn fx(name: &str) -> Fx {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    let root = base.join("repo");
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/speckit")
        .join(name);
    copy_dir(&src, &root);
    let svc = StorageService::open_in_memory().unwrap();
    let g = svc.create_workspace_group("W").unwrap();
    let g = svc
        .add_repo_to_workspace_group(&g.id, root.to_str().unwrap(), "repo")
        .unwrap();
    Fx {
        repo: g.repos[0].workspace_id.clone(),
        ws: g.id,
        svc,
        root,
        _tmp: tmp,
    }
}

/// Every path (with its kind, link target or content hash) under `root`.
fn tree_hash(root: &Path) -> String {
    fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap()).collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap().display().to_string();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.file_type().is_symlink() {
                out.push(format!("L {rel} {}", fs::read_link(&p).unwrap().display()));
            } else if m.is_dir() {
                out.push(format!("D {rel}"));
                walk(&p, root, out);
            } else {
                let bytes = fs::read(&p).unwrap();
                out.push(format!("F {rel} {}", files::sha256_hex(&bytes)));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    let mut h = Sha256::new();
    h.update(out.join("\n"));
    format!("{:x}", h.finalize())
}

fn no_cli() -> SpeckitCli {
    detect_cli(None, CLI_TIMEOUT)
}

fn disc(f: &Fx) -> SpeckitDiscovery {
    discover_root(&f.root, &f.repo, no_cli()).unwrap()
}

fn hashes(p: &ImportPreview) -> BTreeMap<String, String> {
    p.features
        .iter()
        .flat_map(|f| f.files.iter())
        .filter_map(|f| f.sha256.clone().map(|h| (f.rel_path.clone(), h)))
        .collect()
}

fn dirs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn basic_is_supported_with_constitution_active_feature_and_files() {
    let f = fx("basic");
    let d = disc(&f);
    assert_eq!(d.verdict, LayoutVerdict::Supported);
    assert!(d.specify_dir && d.scripts_dir && d.templates_dir && d.specs_dir);
    let c = d.constitution.as_ref().unwrap();
    assert_eq!(c.status, FileStatus::Ok);
    assert_eq!(c.sha256.as_ref().unwrap().len(), 64);
    let fj = d.feature_json.as_ref().unwrap();
    assert!(fj.valid && fj.feature_directory_valid);
    assert_eq!(fj.resolved_rel_dir.as_deref(), Some("specs/001-user-login"));
    assert_eq!(fj.unknown_fields.len(), 1);
    assert_eq!(fj.unknown_fields[0].key, "extra");
    assert!(fj.unknown_fields[0].raw.contains("kept raw"));
    let ij = d.integration_json.as_ref().unwrap();
    assert_eq!(ij.top_level_keys, vec!["integration", "version"]);
    assert_eq!(d.features.len(), 2);
    let a = &d.features[0];
    assert_eq!(a.rel_dir, "specs/001-user-login");
    assert!(a.active && !d.features[1].active);
    assert_eq!(a.verdict, LayoutVerdict::Supported);
    let names: Vec<&str> = a.files.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, FEATURE_FILES.to_vec());
    assert!(a.files.iter().all(|x| x.sha256.is_some()));
    assert_eq!(d.cli.status, CliStatus::NotInstalled);
}

#[test]
fn verdicts_for_each_fixture() {
    let cases = [
        (
            "no-feature-json",
            LayoutVerdict::Supported,
            "feature_json_missing",
        ),
        (
            "malformed-feature-json",
            LayoutVerdict::Partial,
            "json_invalid",
        ),
        (
            "feature-json-escape",
            LayoutVerdict::Partial,
            "feature_dir_invalid",
        ),
        ("empty-specs", LayoutVerdict::Partial, "no_features"),
        (
            "unknown-files",
            LayoutVerdict::Supported,
            "feature_json_missing",
        ),
    ];
    for (name, verdict, code) in cases {
        let f = fx(name);
        let d = disc(&f);
        assert_eq!(d.verdict, verdict, "{name}");
        if name != "unknown-files" {
            assert!(
                d.diagnostics.iter().any(|x| x.code == code),
                "{name}: {:?}",
                d.diagnostics
            );
        }
    }
    // Neither .specify nor specs/.
    let tmp = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(tmp.path()).unwrap();
    let d = discover_root(&root, "r", no_cli()).unwrap();
    assert_eq!(d.verdict, LayoutVerdict::Unsupported);
    assert!(!d.specify_dir);
}

#[test]
fn malformed_feature_json_is_reported_not_guessed() {
    let f = fx("malformed-feature-json");
    let fj = disc(&f).feature_json.unwrap();
    assert!(!fj.valid);
    assert_eq!(fj.feature_directory, None);
}

#[test]
fn escaping_feature_dir_is_invalid_and_not_followed() {
    let f = fx("feature-json-escape");
    fs::create_dir_all(f.root.parent().unwrap().join("outside")).unwrap();
    let d = disc(&f);
    let fj = d.feature_json.unwrap();
    assert_eq!(fj.feature_directory.as_deref(), Some("../outside"));
    assert!(!fj.feature_directory_valid);
    assert_eq!(fj.resolved_rel_dir, None);
    assert!(d.features.iter().all(|x| !x.active));
}

#[test]
fn unknown_files_are_listed_and_layouts_graded() {
    let f = fx("unknown-files");
    let d = disc(&f);
    let a = &d.features[0];
    assert_eq!(a.verdict, LayoutVerdict::Supported);
    for n in ["research.md", "contracts/", "checklists/ux.md"] {
        assert!(
            a.other_files.iter().any(|o| o == n),
            "{n}: {:?}",
            a.other_files
        );
    }
    assert_eq!(d.features[1].verdict, LayoutVerdict::Partial);
    assert_eq!(d.features[2].verdict, LayoutVerdict::Unsupported);
}

#[cfg(unix)]
#[test]
fn symlinks_are_reported_and_never_followed() {
    let f = fx("symlinked-feature");
    std::os::unix::fs::symlink("../elsewhere/feature", f.root.join("specs/002-linked")).unwrap();
    std::os::unix::fs::symlink(
        "../../elsewhere/feature/spec.md",
        f.root.join("specs/001-user-login/plan.md.link"),
    )
    .unwrap();
    // A symlinked known file inside a real feature.
    fs::remove_file(f.root.join("specs/001-user-login/tasks.md")).unwrap();
    std::os::unix::fs::symlink(
        "../../elsewhere/feature/spec.md",
        f.root.join("specs/001-user-login/tasks.md"),
    )
    .unwrap();
    let before = tree_hash(&f.root);
    let d = disc(&f);
    assert_eq!(d.features.len(), 1);
    assert!(d.skipped_symlinks.iter().any(|s| s == "specs/002-linked"));
    assert!(d.diagnostics.iter().any(|x| x.code == "symlink_skipped"));
    let tasks = d.features[0]
        .files
        .iter()
        .find(|x| x.name == "tasks.md")
        .unwrap();
    assert_eq!(tasks.status, FileStatus::Symlink);
    assert_eq!(tasks.sha256, None);
    // The linked folder cannot be previewed or imported.
    assert!(import_preview(&f.svc, &f.ws, &f.repo, &dirs(&["specs/002-linked"]), None).is_err());
    // The symlinked tasks.md is not bound.
    let p = import_preview(
        &f.svc,
        &f.ws,
        &f.repo,
        &dirs(&["specs/001-user-login"]),
        None,
    )
    .unwrap();
    assert!(!hashes(&p).contains_key("specs/001-user-login/tasks.md"));
    // A symlinked .specify is not followed either.
    let g = fx("no-feature-json");
    fs::rename(g.root.join(".specify"), g.root.join("real-specify")).unwrap();
    std::os::unix::fs::symlink("real-specify", g.root.join(".specify")).unwrap();
    let d = disc(&g);
    assert!(!d.specify_dir);
    assert!(d.diagnostics.iter().any(|x| x.code == "specify_symlink"));
    assert_eq!(before, tree_hash(&f.root));
}

#[test]
fn discover_preview_and_import_write_nothing() {
    for name in [
        "basic",
        "no-feature-json",
        "malformed-feature-json",
        "feature-json-escape",
        "empty-specs",
        "unknown-files",
        "symlinked-feature",
    ] {
        let f = fx(name);
        let before = tree_hash(&f.root);
        let d = disc(&f);
        let chosen: Vec<String> = d
            .features
            .iter()
            .filter(|x| x.verdict == LayoutVerdict::Supported)
            .map(|x| x.rel_dir.clone())
            .collect();
        if !chosen.is_empty() {
            let p = import_preview(&f.svc, &f.ws, &f.repo, &chosen, None).unwrap();
            let r = import(
                &f.svc,
                &f.ws,
                &f.repo,
                &chosen,
                &hashes(&p),
                None,
                &p.patterns_digest,
            )
            .unwrap();
            for x in &r {
                get_spec(&f.svc, &f.ws, &x.spec_id).unwrap();
            }
            list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
        }
        assert_eq!(before, tree_hash(&f.root), "{name}");
        assert!(!f.root.join(".nostd").exists(), "{name}");
    }
}

#[test]
fn preview_counts_ids_and_labels_conventions() {
    let f = fx("basic");
    let p = import_preview(
        &f.svc,
        &f.ws,
        &f.repo,
        &dirs(&["specs/001-user-login"]),
        None,
    )
    .unwrap();
    let x = &p.features[0];
    assert_eq!(x.title, "Feature Specification: User login");
    assert_eq!(x.status, ImportStatus::New);
    assert!(x.importable);
    let count = |pre: &str| x.counts.iter().find(|c| c.prefix == pre).unwrap().count;
    assert_eq!(count("FR-"), 2);
    assert_eq!(count("REQ-"), 1);
    assert_eq!(count("SC-"), 1);
    assert_eq!(count("AC-"), 1);
    assert_eq!(count("T"), 3);
    assert!(x
        .diagnostics
        .iter()
        .any(|d| d.code == "unverified_convention" && d.message.contains(UNVERIFIED)));
    assert_eq!(x.files.len(), 4);
}

#[test]
fn import_is_idempotent_preserves_ids_and_reimports_changes() {
    let f = fx("basic");
    let chosen = dirs(&["specs/001-user-login", "specs/002-password-reset"]);
    let p = import_preview(&f.svc, &f.ws, &f.repo, &chosen, None).unwrap();
    let r = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &hashes(&p),
        None,
        &p.patterns_digest,
    )
    .unwrap();
    assert!(r.iter().all(|x| x.changed));
    let page = list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
    assert_eq!(page.total, 2);
    assert!(page
        .specs
        .iter()
        .all(|s| s.source_kind == SpecSourceKind::Speckit && !s.missing));
    let d = get_spec(&f.svc, &f.ws, &r[0].spec_id).unwrap();
    assert_eq!(d.summary.rel_dir, "specs/001-user-login");
    assert_eq!(d.summary.spec_key, "001-user-login");
    assert_eq!(d.summary.current_revision, 1);
    let keys: Vec<&str> = d.requirements.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(keys, vec!["FR-001", "FR-011", "REQ-101"]);
    assert!(d.requirements[0].text.contains("**FR-001**"));
    let acs: Vec<&str> = d
        .acceptance_criteria
        .iter()
        .map(|a| a.key.as_str())
        .collect();
    assert_eq!(acs, vec!["SC-001", "AC-201"]);
    let info = d.speckit.as_ref().unwrap();
    assert!(!info.changed_on_disk);
    assert!(d.files.iter().any(|x| x.file == SpecFileKind::Plan));
    assert!(d.allowed_transitions == vec![SpecState::Archived]);

    // Unchanged hashes: no-op.
    let p2 = import_preview(&f.svc, &f.ws, &f.repo, &chosen, None).unwrap();
    assert!(p2
        .features
        .iter()
        .all(|x| x.status == ImportStatus::Unchanged && x.conflicts.is_empty()));
    let r2 = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &hashes(&p2),
        None,
        &p2.patterns_digest,
    )
    .unwrap();
    assert!(r2.iter().all(|x| !x.changed));
    assert_eq!(
        get_spec(&f.svc, &f.ws, &r[0].spec_id)
            .unwrap()
            .summary
            .current_revision,
        1
    );

    // Changed on disk: banner, conflict in preview, then a new revision.
    let tasks = f.root.join("specs/001-user-login/tasks.md");
    fs::write(&tasks, "# Tasks\n\n- [ ] T001 Only\n").unwrap();
    let stale = get_spec(&f.svc, &f.ws, &r[0].spec_id).unwrap();
    assert!(stale.speckit.as_ref().unwrap().changed_on_disk);
    assert!(stale
        .diagnostics
        .iter()
        .any(|x| x.code == "changed_on_disk"));
    let p3 = import_preview(&f.svc, &f.ws, &f.repo, &chosen[..1], None).unwrap();
    assert_eq!(p3.features[0].status, ImportStatus::Changed);
    assert_eq!(p3.features[0].conflicts.len(), 1);
    assert_eq!(
        p3.features[0].conflicts[0].rel_path,
        "specs/001-user-login/tasks.md"
    );
    let r3 = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen[..1],
        &hashes(&p3),
        None,
        &p3.patterns_digest,
    )
    .unwrap();
    assert!(r3[0].changed);
    assert_eq!(r3[0].spec_id, r[0].spec_id);
    let fresh = get_spec(&f.svc, &f.ws, &r[0].spec_id).unwrap();
    assert_eq!(fresh.summary.current_revision, 2);
    assert!(!fresh.speckit.unwrap().changed_on_disk);
    assert!(fresh.revisions[0]
        .note
        .as_deref()
        .unwrap()
        .contains("tasks.md"));
}

#[test]
fn import_refuses_a_hash_that_differs_from_the_preview() {
    let f = fx("basic");
    let chosen = dirs(&["specs/001-user-login"]);
    let p = import_preview(&f.svc, &f.ws, &f.repo, &chosen, None).unwrap();
    fs::write(f.root.join("specs/001-user-login/spec.md"), "# Changed\n").unwrap();
    let err = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &hashes(&p),
        None,
        &p.patterns_digest,
    )
    .unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)), "{err:?}");
    let page = list_specs(&f.svc, &f.ws, &SpecListFilter::default(), None, None).unwrap();
    assert_eq!(page.total, 0);
    // Missing expected hashes also conflict.
    let err = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &BTreeMap::new(),
        None,
        &p.patterns_digest,
    )
    .unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)));
}

#[test]
fn imports_are_read_only_but_can_be_archived() {
    let f = fx("basic");
    let chosen = dirs(&["specs/001-user-login"]);
    let p = import_preview(&f.svc, &f.ws, &f.repo, &chosen, None).unwrap();
    let r = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &hashes(&p),
        None,
        &p.patterns_digest,
    )
    .unwrap();
    let d = get_spec(&f.svc, &f.ws, &r[0].spec_id).unwrap();
    let spec = d
        .files
        .iter()
        .find(|x| x.file == SpecFileKind::Spec)
        .unwrap();
    assert!(save_spec_file(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecFileKind::Spec,
        "# x\n",
        Some(&spec.hash),
        None
    )
    .is_err());
    assert!(transition_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecState::Clarifying,
        d.summary.current_revision
    )
    .is_err());
    let a = transition_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecState::Archived,
        d.summary.current_revision,
    )
    .unwrap();
    assert!(a.summary.archived);
    let b = transition_spec(
        &f.svc,
        &f.ws,
        &d.summary.id,
        SpecState::Draft,
        a.summary.current_revision,
    )
    .unwrap();
    assert!(!b.summary.archived);
    assert!(!f.root.join(".nostd").exists());
}

#[test]
fn feature_dir_and_pattern_inputs_are_validated() {
    let f = fx("basic");
    for bad in [
        "../x",
        "specs/../x",
        "specs/a/b",
        "specs/.hidden",
        "other/001",
        "specs/",
    ] {
        assert!(
            import_preview(&f.svc, &f.ws, &f.repo, &dirs(&[bad]), None).is_err(),
            "{bad}"
        );
    }
    assert!(import_preview(&f.svc, &f.ws, &f.repo, &[], None).is_err());
    let bad = |prefix: &str, min: u8| {
        validate_patterns(Some(vec![IdPattern {
            prefix: prefix.into(),
            min_digits: min,
            kind: IdKind::Requirement,
            origin: PatternOrigin::Native,
        }]))
    };
    assert!(bad("", 3).is_err());
    assert!(bad("1A-", 3).is_err());
    assert!(bad("A.*", 3).is_err());
    assert!(bad("FR-", 0).is_err());
    assert!(validate_patterns(Some(vec![])).is_err());
    // Custom patterns are labelled custom regardless of the input origin.
    assert_eq!(bad("US-", 2).unwrap()[0].origin, PatternOrigin::Custom);
    assert_eq!(bad("FR-", 3).unwrap()[0].origin, PatternOrigin::Convention);
    let p = import_preview(
        &f.svc,
        &f.ws,
        &f.repo,
        &dirs(&["specs/001-user-login"]),
        Some(vec![IdPattern {
            prefix: "FR-".into(),
            min_digits: 3,
            kind: IdKind::Requirement,
            origin: PatternOrigin::Custom,
        }]),
    )
    .unwrap();
    assert_eq!(p.features[0].counts.len(), 1);
}

#[test]
fn extraction_keeps_ids_verbatim_at_word_boundaries() {
    let pats = default_patterns();
    let m = extract_ids(
        "- FR-001 and FR-0002, not XFR-001 or FR-01 or FR-001a\nplain line\nT010 T12 AT001 (T999)",
        &pats,
    );
    let ids: Vec<&str> = m.iter().map(|x| x.id.as_str()).collect();
    assert_eq!(ids, vec!["FR-001", "FR-0002", "T010", "T999"]);
    assert_eq!(m[2].line, 3);
    let parsed = parse_imported("# T\n- SC-001 x\n- SC-001 again\n", &pats);
    assert_eq!(parsed.acceptance.len(), 1);
    assert_eq!(parsed.title.as_deref(), Some("T"));
}

#[test]
fn missing_cli_is_not_installed() {
    let c = detect_cli(None, CLI_TIMEOUT);
    assert_eq!(c.status, CliStatus::NotInstalled);
    assert_eq!(c.output, None);
}

#[cfg(unix)]
#[test]
fn cli_version_output_is_captured_raw_and_bounded_in_time() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let ok = tmp.path().join("specify");
    fs::write(&ok, "#!/bin/sh\necho \"specify $1 0.0.0-test\"\n").unwrap();
    fs::set_permissions(&ok, fs::Permissions::from_mode(0o755)).unwrap();
    let c = detect_cli(Some(ok), CLI_TIMEOUT);
    assert_eq!(c.status, CliStatus::Ok);
    assert_eq!(c.output.as_deref(), Some("specify --version 0.0.0-test"));
    let fail = tmp.path().join("specify-fail");
    fs::write(&fail, "#!/bin/sh\necho 'no such option' >&2\nexit 2\n").unwrap();
    fs::set_permissions(&fail, fs::Permissions::from_mode(0o755)).unwrap();
    let c = detect_cli(Some(fail), CLI_TIMEOUT);
    assert_eq!(c.status, CliStatus::Failed);
    assert_eq!(c.output.as_deref(), Some("no such option"));
    let slow = tmp.path().join("specify-slow");
    fs::write(&slow, "#!/bin/sh\nexec sleep 10\n").unwrap();
    fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();
    let c = detect_cli(Some(slow), Duration::from_millis(200));
    assert_eq!(c.status, CliStatus::Timeout);
}

#[test]
fn upgrades_a_v15_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("v15.db");
    {
        let mut conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::storage::apply_migrations_through_for_tests(&mut conn, 15).unwrap();
        conn.execute_batch(
            "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                 VALUES ('g1', 'Old', NULL, 1, 1);
             INSERT INTO specifications (id, workspace_id, home_repo_id, spec_key, seq, title,
                 state, rel_dir, created_ms, updated_ms)
                 VALUES ('s1', 'g1', 'r1', 'SPEC-001', 1, 'Old', 'draft',
                 '.nostd/specs/SPEC-001-old', 1, 1);",
        )
        .unwrap();
    }
    let svc = StorageService::open_path(&db).unwrap();
    let s = svc.spec_summary("g1", "s1").unwrap();
    assert_eq!(s.source_kind, SpecSourceKind::Native);
}

#[test]
fn import_refuses_patterns_that_differ_from_the_preview() {
    let f = fx("basic");
    let chosen = dirs(&["specs/001-user-login"]);
    let p = import_preview(&f.svc, &f.ws, &f.repo, &chosen, None).unwrap();
    let other = Some(vec![IdPattern {
        prefix: "FR-".into(),
        min_digits: 3,
        kind: IdKind::Requirement,
        origin: PatternOrigin::Custom,
    }]);
    let err = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &hashes(&p),
        other,
        &p.patterns_digest,
    )
    .unwrap_err();
    assert!(matches!(err, AppError::Conflict(_)));
    import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &hashes(&p),
        Some(p.patterns.clone()),
        &p.patterns_digest,
    )
    .unwrap();
}

#[test]
fn absolute_and_dotdot_feature_dirs_are_rejected_before_canonicalizing() {
    let f = fx("basic");
    let inside = f.root.join("specs/001-user-login");
    assert_eq!(resolve_feature_dir(&f.root, inside.to_str().unwrap()), None);
    assert_eq!(
        resolve_feature_dir(&f.root, "specs/../specs/001-user-login"),
        None
    );
    assert_eq!(
        resolve_feature_dir(&f.root, "../repo/specs/001-user-login"),
        None
    );
    assert_eq!(
        resolve_feature_dir(&f.root, "./specs/001-user-login").as_deref(),
        Some("specs/001-user-login")
    );
}

#[test]
fn speckit_spec_and_plan_approval_write_no_files() {
    use crate::specs::workflow::{approve_plan, approve_spec};
    let f = fx("basic");
    let chosen = dirs(&["specs/001-user-login"]);
    let p = import_preview(&f.svc, &f.ws, &f.repo, &chosen, None).unwrap();
    let out = import(
        &f.svc,
        &f.ws,
        &f.repo,
        &chosen,
        &hashes(&p),
        None,
        &p.patterns_digest,
    )
    .unwrap();
    let id = out[0].spec_id.clone();
    let before = tree_hash(&f.root);
    let d = get_spec(&f.svc, &f.ws, &id).unwrap();
    let h = |d: &crate::specs::SpecDetail, k: SpecFileKind| {
        d.files.iter().find(|x| x.file == k).unwrap().hash.clone()
    };
    let d = approve_spec(&f.svc, &f.ws, &id, &h(&d, SpecFileKind::Spec), None).unwrap();
    assert_eq!(d.summary.state, SpecState::Approved);
    // The fingerprint is the external file's hash.
    assert_eq!(d.approvals[0].fingerprint, h(&d, SpecFileKind::Spec));
    assert!(d.plan.is_some());
    let d = approve_plan(&f.svc, &f.ws, &id, &h(&d, SpecFileKind::Plan), None).unwrap();
    assert_eq!(d.plan.unwrap().state, crate::storage::PlanState::Approved);
    assert_eq!(tree_hash(&f.root), before);
    // An edit outside nostd supersedes the approval on the next get.
    let spec = f.root.join("specs/001-user-login/spec.md");
    let text = fs::read_to_string(&spec).unwrap();
    fs::write(&spec, format!("{text}\nEdited.\n")).unwrap();
    let d = get_spec(&f.svc, &f.ws, &id).unwrap();
    assert_eq!(d.summary.state, SpecState::Clarifying);
    assert!(d.stale_reason.is_some());
}

#[test]
fn upgrades_a_v16_database() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("v16.db");
    {
        let mut conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::storage::apply_migrations_through_for_tests(&mut conn, 16).unwrap();
        conn.execute_batch(
            "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                 VALUES ('g1', 'Old', NULL, 1, 1);
             INSERT INTO specifications (id, workspace_id, home_repo_id, spec_key, seq, title,
                 state, rel_dir, created_ms, updated_ms)
                 VALUES ('s1', 'g1', 'r1', 'SPEC-001', 1, 'Old', 'approved',
                 '.nostd/specs/SPEC-001-old', 1, 1);
             INSERT INTO tasks (id, workspace_id, seq, stable_key, title, state, created_ms,
                 updated_ms) VALUES ('t1', 'g1', 1, 'TASK-0001', 'Old', 'backlog', 1, 1);",
        )
        .unwrap();
    }
    let svc = StorageService::open_path(&db).unwrap();
    assert!(svc.current_plan("s1").unwrap().is_none());
    assert!(svc.spec_approvals("s1").unwrap().is_empty());
    assert!(svc.task_stages("g1", "t1").unwrap().is_empty());
    assert_eq!(
        svc.get_task("g1", "t1").unwrap().summary.workflow_mode,
        "direct"
    );
}
