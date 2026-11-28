use std::path::PathBuf;

use super::*;
use crate::agents::protocol::Provider;
use crate::storage::{TaskState, WorkflowMode};
use crate::workspace::scope::{ResolvedRepo, ResolvedScope};

struct Fx {
    svc: StorageService,
    ws: String,
    api: String,
    web: String,
}

fn fx() -> Fx {
    let svc = StorageService::open_in_memory().unwrap();
    let g = svc.create_workspace_group("W").unwrap();
    svc.add_repo_to_workspace_group(&g.id, "/tmp/sc12-api", "api")
        .unwrap();
    let g = svc
        .add_repo_to_workspace_group(&g.id, "/tmp/sc12-web", "web")
        .unwrap();
    Fx {
        api: g.repos[0].workspace_id.clone(),
        web: g.repos[1].workspace_id.clone(),
        ws: g.id,
        svc,
    }
}

fn task(f: &Fx) -> TaskDetail {
    let scope = ResolvedScope {
        workspace_id: f.ws.clone(),
        repos: [&f.api, &f.web]
            .iter()
            .map(|id| ResolvedRepo {
                id: id.to_string(),
                canonical_root: PathBuf::from("/tmp"),
                name: id.to_string(),
            })
            .collect(),
        primary: None,
        base_refs: Default::default(),
    };
    let t = f
        .svc
        .create_task(&scope, "Ship orders", "Both repos")
        .unwrap();
    f.svc
        .transition_task(
            &f.ws,
            &t.summary.id,
            t.summary.revision,
            TaskState::Ready,
            None,
        )
        .unwrap()
}

/// What `task_run_start` does after its scope / gate checks.
fn start<'a>(f: &'a Fx) -> impl Fn(&TaskRunStartInput) -> Result<TaskDetail, AppError> + 'a {
    move |input| {
        let t = f.svc.get_task(&input.workspace_id, &input.task_id)?;
        crate::specs::workflow::require_gates(&f.svc, &t)?;
        f.svc.start_task_run_latest(input, Some("abc1234"))
    }
}

fn orch(f: &Fx, t: &TaskDetail) -> Orchestration {
    f.svc
        .create_orchestration_for(
            &f.ws,
            "Ship orders",
            Provider::Codex,
            None,
            &[f.api.clone(), f.web.clone()],
            Some(&t.summary.id),
        )
        .unwrap()
}

fn set(
    f: &Fx,
    o: &Orchestration,
    repo: &str,
    s: OrchestrationRepoStatus,
    sid: Option<&str>,
) -> Orchestration {
    let o = f.svc.get_orchestration(&o.id).unwrap();
    sync_orchestration_run(&f.svc, &o, repo, s, sid, &start(f)).unwrap();
    f.svc
        .update_orchestration_repo(&o.id, repo, s, sid)
        .unwrap()
}

#[test]
fn an_orchestration_from_a_task_creates_and_finishes_linked_runs() {
    let f = fx();
    let t = task(&f);
    let o = orch(&f, &t);
    assert_eq!(o.task_id.as_deref(), Some(t.summary.id.as_str()));
    let o = set(
        &f,
        &o,
        &f.api,
        OrchestrationRepoStatus::Running,
        Some("sess-api"),
    );
    let o = set(
        &f,
        &o,
        &f.web,
        OrchestrationRepoStatus::Running,
        Some("sess-web"),
    );
    let d = f.svc.get_task(&f.ws, &t.summary.id).unwrap();
    assert_eq!(d.summary.state, TaskState::Running);
    assert_eq!(d.runs.len(), 2);
    for r in &o.repos {
        let run = d
            .runs
            .iter()
            .find(|x| Some(&x.id) == r.task_run_id.as_ref())
            .unwrap();
        assert_eq!(run.repo_id, r.repo_id);
        assert_eq!(run.checkpoint_base.as_deref(), Some("abc1234"));
        assert!(run.session_id.as_deref().unwrap().starts_with("sess-"));
    }
    // W8 status changes update the run state; the W8 row keeps its own.
    let o = set(&f, &o, &f.api, OrchestrationRepoStatus::Done, None);
    let o = set(&f, &o, &f.web, OrchestrationRepoStatus::Failed, None);
    let d = f.svc.get_task(&f.ws, &t.summary.id).unwrap();
    let state_of = |repo: &str| d.runs.iter().find(|r| r.repo_id == repo).unwrap().state;
    assert_eq!(state_of(&f.api), RunState::Completed);
    assert_eq!(state_of(&f.web), RunState::Failed);
    assert_eq!(o.repos[1].status, OrchestrationRepoStatus::Failed);
    // Retry: back to pending without a run; the next start records a new run.
    let o = f.svc.retry_orchestration_repo(&o.id, &f.web).unwrap();
    assert_eq!(o.repos[1].status, OrchestrationRepoStatus::Pending);
    assert!(o.repos[1].task_run_id.is_none());
    assert!(
        f.svc.retry_orchestration_repo(&o.id, &f.api).is_err(),
        "only failed rows"
    );
    set(
        &f,
        &o,
        &f.web,
        OrchestrationRepoStatus::Running,
        Some("sess-web-2"),
    );
    let d = f.svc.get_task(&f.ws, &t.summary.id).unwrap();
    assert_eq!(d.runs.iter().filter(|r| r.repo_id == f.web).count(), 2);
}

#[test]
fn gates_block_layer_release_and_run_start() {
    let f = fx();
    let t = task(&f);
    let t = f
        .svc
        .set_task_workflow_mode(
            &f.ws,
            &t.summary.id,
            WorkflowMode::SpecLean,
            t.summary.revision,
        )
        .unwrap();
    let o = orch(&f, &t);
    assert!(matches!(
        require_orchestration_gates(&f.svc, &o),
        Err(AppError::GatesUnmet { .. })
    ));
    let err = sync_orchestration_run(
        &f.svc,
        &o,
        &f.api,
        OrchestrationRepoStatus::Running,
        Some("s"),
        &start(&f),
    )
    .unwrap_err();
    assert!(matches!(err, AppError::GatesUnmet { .. }));
    assert!(f
        .svc
        .get_task(&f.ws, &t.summary.id)
        .unwrap()
        .runs
        .is_empty());
}

#[test]
fn w8_without_a_task_is_unchanged() {
    let f = fx();
    let o = f
        .svc
        .create_orchestration(
            &f.ws,
            "Plain",
            Provider::Codex,
            None,
            &[f.api.clone(), f.web.clone()],
        )
        .unwrap();
    assert!(o.task_id.is_none());
    require_orchestration_gates(&f.svc, &o).unwrap();
    let never = |_: &TaskRunStartInput| -> Result<TaskDetail, AppError> { panic!("no task run") };
    sync_orchestration_run(
        &f.svc,
        &o,
        &f.api,
        OrchestrationRepoStatus::Running,
        Some("s"),
        &never,
    )
    .unwrap();
    let o = f
        .svc
        .update_orchestration_repo(&o.id, &f.api, OrchestrationRepoStatus::Running, Some("s"))
        .unwrap();
    assert!(o.repos[0].task_run_id.is_none());
    assert_eq!(o.repos[0].session_id.as_deref(), Some("s"));
}

#[test]
fn out_of_scope_repos_are_refused_and_scope_is_checked() {
    let f = fx();
    let t = task(&f);
    let t = f
        .svc
        .set_task_repo_scope(
            &f.ws,
            &t.summary.id,
            t.summary.revision,
            &f.web,
            Some("API only"),
        )
        .unwrap();
    assert_eq!(
        t.repos
            .iter()
            .find(|r| r.repo_id == f.web)
            .unwrap()
            .out_of_scope_reason
            .as_deref(),
        Some("API only")
    );
    let err = f
        .svc
        .create_orchestration_for(
            &f.ws,
            "x",
            Provider::Codex,
            None,
            std::slice::from_ref(&f.web),
            Some(&t.summary.id),
        )
        .unwrap_err();
    assert!(err.to_string().contains("out of scope"), "{err}");
    let mut input = TaskRunStartInput {
        workspace_id: f.ws.clone(),
        task_id: t.summary.id.clone(),
        expected_revision: t.summary.revision,
        repo_id: f.web.clone(),
        session_id: None,
        provider: None,
        profile_id: None,
    };
    assert!(f.svc.start_task_run(&input, None).is_err());
    // A reason is required; restoring clears it.
    assert!(f
        .svc
        .set_task_repo_scope(&f.ws, &t.summary.id, t.summary.revision, &f.web, Some("  "))
        .is_err());
    let t = f
        .svc
        .set_task_repo_scope(&f.ws, &t.summary.id, t.summary.revision, &f.web, None)
        .unwrap();
    input.expected_revision = t.summary.revision;
    f.svc.start_task_run(&input, None).unwrap();
    // A repository outside the task cannot be orchestrated for it.
    let g = f.svc.get_workspace_group(&f.ws).unwrap();
    let extra = f
        .svc
        .add_repo_to_workspace_group(&g.id, "/tmp/sc12-docs", "docs")
        .unwrap()
        .repos
        .iter()
        .find(|r| r.name == "docs")
        .unwrap()
        .workspace_id
        .clone();
    assert!(f
        .svc
        .create_orchestration_for(
            &f.ws,
            "x",
            Provider::Codex,
            None,
            &[extra],
            Some(&t.summary.id)
        )
        .is_err());
}

#[test]
fn interrupted_task_runs_mark_their_w8_rows_failed_on_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("n.db");
    let (oid, api) = {
        let svc = StorageService::open_path(&db).unwrap();
        let f = Fx {
            ws: String::new(),
            api: String::new(),
            web: String::new(),
            svc,
        };
        let g = f.svc.create_workspace_group("W").unwrap();
        f.svc
            .add_repo_to_workspace_group(&g.id, "/tmp/sc12-api", "api")
            .unwrap();
        let g = f
            .svc
            .add_repo_to_workspace_group(&g.id, "/tmp/sc12-web", "web")
            .unwrap();
        let f = Fx {
            api: g.repos[0].workspace_id.clone(),
            web: g.repos[1].workspace_id.clone(),
            ws: g.id,
            svc: f.svc,
        };
        let t = task(&f);
        let o = orch(&f, &t);
        set(&f, &o, &f.api, OrchestrationRepoStatus::Running, Some("s1"));
        (o.id, f.api.clone())
    };
    let svc = StorageService::open_path(&db).unwrap();
    let o = svc.get_orchestration(&oid).unwrap();
    let row = o.repos.iter().find(|r| r.repo_id == api).unwrap();
    assert_eq!(row.status, OrchestrationRepoStatus::Failed);
    assert!(row.task_run_id.is_some());
}

#[test]
fn upgrades_a_v20_database_with_an_orchestration() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("v20.db");
    {
        let mut conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        crate::storage::apply_migrations_through_for_tests(&mut conn, 20).unwrap();
        conn.execute_batch(
            "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                 VALUES ('g1', 'Old', NULL, 1, 1);
             INSERT INTO workspace_orchestrations
                 (id, group_id, task, provider, profile_id, released_layer, created_ms, updated_ms)
                 VALUES ('o1', 'g1', 'Old task', 'codex', NULL, -1, 1, 1);",
        )
        .unwrap();
    }
    let svc = StorageService::open_path(&db).unwrap();
    let o = svc.get_orchestration("o1").unwrap();
    assert!(o.task_id.is_none());
    assert!(o.repos.is_empty());
}

#[test]
fn two_repos_of_one_layer_start_concurrently_without_revision_conflicts() {
    let f = fx();
    let t = task(&f);
    let o = orch(&f, &t);
    let starter = start(&f);
    std::thread::scope(|s| {
        let a = s.spawn(|| {
            sync_orchestration_run(
                &f.svc,
                &o,
                &f.api,
                OrchestrationRepoStatus::Running,
                Some("sa"),
                &starter,
            )
        });
        let b = s.spawn(|| {
            sync_orchestration_run(
                &f.svc,
                &o,
                &f.web,
                OrchestrationRepoStatus::Running,
                Some("sb"),
                &starter,
            )
        });
        a.join().unwrap().unwrap();
        b.join().unwrap().unwrap();
    });
    let d = f.svc.get_task(&f.ws, &t.summary.id).unwrap();
    assert_eq!(d.runs.iter().filter(|r| r.state.is_active()).count(), 2);
    let o = f.svc.get_orchestration(&o.id).unwrap();
    assert!(o.repos.iter().all(|r| r.task_run_id.is_some()));
}
