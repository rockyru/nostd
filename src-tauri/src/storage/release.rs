//! Coordinated release plans (W11): one step per selected repository of a
//! workspace, sequenced by the dependency layers. A step either dispatches an
//! existing GitHub Actions workflow (`dispatch-workflow`) or is a manual
//! checklist item (`manual`). Nothing runs on its own: a dispatch step only
//! starts through an explicit, confirmed "Run", and a layer is locked until
//! every step of earlier layers succeeded or was skipped. Only the plan and
//! step state are stored; free text is redacted and no secrets are kept.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{map_sqlite_err, now_ms, StorageService};
use crate::agents::redaction::redact_secrets;
use crate::error::AppError;

const MAX_NAME_CHARS: usize = 200;
const MAX_LABEL_CHARS: usize = 500;
const MAX_NOTE_CHARS: usize = 1000;
const MAX_REF_LEN: usize = 200;
const MAX_ENV_CHARS: usize = 100;
const MAX_URL_LEN: usize = 500;
/// Oldest plans beyond this count are pruned per workspace.
const MAX_PLANS_PER_GROUP: usize = 50;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseStepKind {
    DispatchWorkflow,
    Manual,
}

impl ReleaseStepKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::DispatchWorkflow => "dispatch-workflow",
            Self::Manual => "manual",
        }
    }
    fn parse(s: &str) -> Self {
        if s == "dispatch-workflow" {
            Self::DispatchWorkflow
        } else {
            Self::Manual
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ReleaseStepStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Skipped,
}

impl ReleaseStepStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "succeeded" => Self::Succeeded,
            "failed" => Self::Failed,
            "skipped" => Self::Skipped,
            _ => Self::Pending,
        }
    }
    fn clears_gate(self) -> bool {
        matches!(self, Self::Succeeded | Self::Skipped)
    }
}

/// One repository's step as entered by the user.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseStepInput {
    pub repo_id: String,
    pub kind: Option<ReleaseStepKind>,
    pub workflow_id: Option<String>,
    pub workflow_name: Option<String>,
    pub git_ref: Option<String>,
    pub environment: Option<String>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseStep {
    pub repo_id: String,
    /// Dependency layer (0 = first); compressed over the selected repositories.
    pub layer: u32,
    pub kind: ReleaseStepKind,
    pub workflow_id: Option<String>,
    pub workflow_name: Option<String>,
    pub git_ref: Option<String>,
    pub environment: Option<String>,
    /// Manual checklist text (redacted).
    pub label: Option<String>,
    pub status: ReleaseStepStatus,
    pub run_id: Option<u64>,
    pub run_url: Option<String>,
    /// Redacted note (error message, skip reason, manual result).
    pub note: Option<String>,
    pub started_ms: Option<u64>,
    pub updated_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePlan {
    pub id: String,
    pub group_id: String,
    pub name: String,
    pub steps: Vec<ReleaseStep>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

/// A step may act only when every step of an earlier layer succeeded or was
/// skipped.
pub fn release_step_unlocked(steps: &[ReleaseStep], repo_id: &str) -> bool {
    let Some(step) = steps.iter().find(|s| s.repo_id == repo_id) else {
        return false;
    };
    steps
        .iter()
        .filter(|s| s.layer < step.layer)
        .all(|s| s.status.clears_gate())
}

fn clean_text(
    value: Option<&str>,
    max: usize,
    what: &str,
    required: bool,
) -> Result<Option<String>, AppError> {
    let v = value.map(str::trim).filter(|v| !v.is_empty());
    match v {
        None if required => Err(AppError::InvalidInput(format!("{what} is required"))),
        None => Ok(None),
        Some(v) => {
            if v.chars().count() > max || v.chars().any(|c| c.is_control() && c != '\n') {
                return Err(AppError::InvalidInput(format!(
                    "{what} must be at most {max} printable characters"
                )));
            }
            Ok(Some(redact_secrets(v)))
        }
    }
}

fn validate_workflow_id(id: Option<&str>) -> Result<String, AppError> {
    let id = id.map(str::trim).unwrap_or_default();
    if id.is_empty()
        || id.len() > 200
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(AppError::InvalidInput("Invalid workflow identifier".into()));
    }
    Ok(id.to_string())
}

fn validate_git_ref(r: Option<&str>) -> Result<String, AppError> {
    let r = r.map(str::trim).unwrap_or_default();
    if r.is_empty()
        || r.len() > MAX_REF_LEN
        || r.starts_with('-')
        || r.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput("Invalid git ref".into()));
    }
    Ok(r.to_string())
}

/// Only `https://` links without embedded credentials are kept.
fn validate_url(url: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) else {
        return Ok(None);
    };
    let authority = url
        .strip_prefix("https://")
        .map(|rest| rest.split('/').next().unwrap_or(""))
        .unwrap_or("");
    if authority.is_empty()
        || authority.contains('@')
        || url.len() > MAX_URL_LEN
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput(
            "Link must be an https:// URL without credentials".into(),
        ));
    }
    Ok(Some(url.to_string()))
}

fn normalize_step(input: &ReleaseStepInput) -> Result<ReleaseStep, AppError> {
    let kind = input.kind.unwrap_or(ReleaseStepKind::Manual);
    let mut step = ReleaseStep {
        repo_id: input.repo_id.clone(),
        layer: 0,
        kind,
        workflow_id: None,
        workflow_name: None,
        git_ref: None,
        environment: None,
        label: None,
        status: ReleaseStepStatus::Pending,
        run_id: None,
        run_url: None,
        note: None,
        started_ms: None,
        updated_ms: 0,
    };
    match kind {
        ReleaseStepKind::DispatchWorkflow => {
            step.workflow_id = Some(validate_workflow_id(input.workflow_id.as_deref())?);
            step.workflow_name = clean_text(
                input.workflow_name.as_deref(),
                MAX_NAME_CHARS,
                "Workflow name",
                false,
            )?;
            step.git_ref = Some(validate_git_ref(input.git_ref.as_deref())?);
            let env = clean_text(
                input.environment.as_deref(),
                MAX_ENV_CHARS,
                "Environment",
                true,
            )?;
            if env.as_deref().is_some_and(|e| e.contains('\n')) {
                return Err(AppError::InvalidInput("Invalid environment".into()));
            }
            step.environment = env;
        }
        ReleaseStepKind::Manual => {
            step.label = clean_text(
                input.label.as_deref(),
                MAX_LABEL_CHARS,
                "Checklist item",
                true,
            )?;
        }
    }
    Ok(step)
}

impl StorageService {
    /// Creates a release plan; each step's layer comes from the workspace's
    /// dependency order (transitive dependencies through unselected
    /// repositories still separate layers).
    pub fn create_release_plan(
        &self,
        group_id: &str,
        name: &str,
        steps: &[ReleaseStepInput],
    ) -> Result<ReleasePlan, AppError> {
        let name =
            clean_text(Some(name), MAX_NAME_CHARS, "Release name", true)?.unwrap_or_default();
        let group = self.get_workspace_group(group_id)?;
        let mut normalized: Vec<ReleaseStep> = Vec::new();
        for input in steps {
            if !group.repos.iter().any(|r| r.workspace_id == input.repo_id) {
                return Err(AppError::InvalidInput(format!(
                    "{} is not a repository of workspace {}",
                    input.repo_id, group.name
                )));
            }
            if normalized.iter().any(|s| s.repo_id == input.repo_id) {
                return Err(AppError::InvalidInput(format!(
                    "{} has more than one step",
                    input.repo_id
                )));
            }
            normalized.push(normalize_step(input)?);
        }
        if normalized.is_empty() {
            return Err(AppError::InvalidInput(
                "Pick at least one repository".into(),
            ));
        }
        let order = self.workspace_group_dependency_order(group_id)?;
        let mut ordered: Vec<ReleaseStep> = Vec::new();
        let mut layer = 0u32;
        for full_layer in &order.layers {
            let mut any = false;
            for id in full_layer {
                if let Some(pos) = normalized.iter().position(|s| &s.repo_id == id) {
                    let mut s = normalized.remove(pos);
                    s.layer = layer;
                    ordered.push(s);
                    any = true;
                }
            }
            if any {
                layer += 1;
            }
        }

        let id = Uuid::new_v4().to_string();
        let now = now_ms() as i64;
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            tx.execute(
                "INSERT INTO workspace_release_plans (id, group_id, name, created_ms, updated_ms)
                 VALUES (?1, ?2, ?3, ?4, ?4)",
                params![id, group_id, name, now],
            )
            .map_err(map_sqlite_err)?;
            for (pos, s) in ordered.iter().enumerate() {
                tx.execute(
                    "INSERT INTO workspace_release_steps
                     (plan_id, repo_id, position, layer, kind, workflow_id, workflow_name,
                      git_ref, environment, label, status, updated_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', ?11)",
                    params![
                        id,
                        s.repo_id,
                        pos as i64,
                        s.layer as i64,
                        s.kind.as_str(),
                        s.workflow_id,
                        s.workflow_name,
                        s.git_ref,
                        s.environment,
                        s.label,
                        now
                    ],
                )
                .map_err(map_sqlite_err)?;
            }
            tx.execute(
                "DELETE FROM workspace_release_plans WHERE group_id = ?1 AND id NOT IN (
                   SELECT id FROM workspace_release_plans WHERE group_id = ?1
                   ORDER BY created_ms DESC, rowid DESC LIMIT ?2)",
                params![group_id, MAX_PLANS_PER_GROUP as i64],
            )
            .map_err(map_sqlite_err)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_release_plan(&id)
    }

    /// Release plans of a workspace, newest first.
    pub fn list_release_plans(&self, group_id: &str) -> Result<Vec<ReleasePlan>, AppError> {
        let ids: Vec<String> = {
            let conn = self.lock_conn()?;
            let mut stmt = conn
                .prepare(
                    "SELECT id FROM workspace_release_plans WHERE group_id = ?1
                     ORDER BY created_ms DESC, rowid DESC",
                )
                .map_err(map_sqlite_err)?;
            let rows = stmt
                .query_map(params![group_id], |row| row.get(0))
                .map_err(map_sqlite_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sqlite_err)?;
            rows
        };
        ids.iter().map(|id| self.get_release_plan(id)).collect()
    }

    pub fn get_release_plan(&self, id: &str) -> Result<ReleasePlan, AppError> {
        let conn = self.lock_conn()?;
        let head = conn
            .query_row(
                "SELECT group_id, name, created_ms, updated_ms
                 FROM workspace_release_plans WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(map_sqlite_err)?
            .ok_or_else(|| AppError::NotFound(format!("Release plan {id}")))?;
        let mut stmt = conn
            .prepare(
                "SELECT repo_id, layer, kind, workflow_id, workflow_name, git_ref, environment,
                        label, status, run_id, run_url, note, started_ms, updated_ms
                 FROM workspace_release_steps WHERE plan_id = ?1 ORDER BY position",
            )
            .map_err(map_sqlite_err)?;
        let steps = stmt
            .query_map(params![id], |row| {
                Ok(ReleaseStep {
                    repo_id: row.get(0)?,
                    layer: row.get::<_, i64>(1)? as u32,
                    kind: ReleaseStepKind::parse(&row.get::<_, String>(2)?),
                    workflow_id: row.get(3)?,
                    workflow_name: row.get(4)?,
                    git_ref: row.get(5)?,
                    environment: row.get(6)?,
                    label: row.get(7)?,
                    status: ReleaseStepStatus::parse(&row.get::<_, String>(8)?),
                    run_id: row.get::<_, Option<i64>>(9)?.map(|v| v as u64),
                    run_url: row.get(10)?,
                    note: row.get(11)?,
                    started_ms: row.get::<_, Option<i64>>(12)?.map(|v| v as u64),
                    updated_ms: row.get::<_, i64>(13)? as u64,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(ReleasePlan {
            id: id.to_string(),
            group_id: head.0,
            name: head.1,
            steps,
            created_ms: head.2 as u64,
            updated_ms: head.3 as u64,
        })
    }

    fn write_release_step(&self, plan_id: &str, step: &ReleaseStep) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        let now = now_ms() as i64;
        conn.execute(
            "UPDATE workspace_release_steps
             SET status = ?3, run_id = ?4, run_url = ?5, note = ?6, started_ms = ?7, updated_ms = ?8
             WHERE plan_id = ?1 AND repo_id = ?2",
            params![
                plan_id,
                step.repo_id,
                step.status.as_str(),
                step.run_id.map(|v| v as i64),
                step.run_url,
                step.note,
                step.started_ms.map(|v| v as i64),
                now
            ],
        )
        .map_err(map_sqlite_err)?;
        conn.execute(
            "UPDATE workspace_release_plans SET updated_ms = ?2 WHERE id = ?1",
            params![plan_id, now],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    fn release_step(
        &self,
        plan_id: &str,
        repo_id: &str,
    ) -> Result<(ReleasePlan, ReleaseStep), AppError> {
        let plan = self.get_release_plan(plan_id)?;
        let step = plan
            .steps
            .iter()
            .find(|s| s.repo_id == repo_id)
            .cloned()
            .ok_or_else(|| {
                AppError::NotFound(format!("Repository {repo_id} in release plan {plan_id}"))
            })?;
        Ok((plan, step))
    }

    /// Claims a dispatch step for running: it must be pending or failed and
    /// its layer unlocked. The caller dispatches only after this succeeds.
    pub fn claim_release_step(
        &self,
        plan_id: &str,
        repo_id: &str,
    ) -> Result<ReleaseStep, AppError> {
        let (plan, mut step) = self.release_step(plan_id, repo_id)?;
        if step.kind != ReleaseStepKind::DispatchWorkflow {
            return Err(AppError::InvalidInput(
                "Manual steps are marked done or failed, not run".into(),
            ));
        }
        if !matches!(
            step.status,
            ReleaseStepStatus::Pending | ReleaseStepStatus::Failed
        ) {
            return Err(AppError::InvalidInput(format!(
                "Step is {}; only pending or failed steps can run",
                step.status.as_str()
            )));
        }
        if !release_step_unlocked(&plan.steps, repo_id) {
            return Err(AppError::InvalidInput(
                "Earlier release steps have not succeeded or been skipped".into(),
            ));
        }
        step.status = ReleaseStepStatus::Running;
        step.run_id = None;
        step.run_url = None;
        step.note = None;
        step.started_ms = Some(now_ms());
        self.write_release_step(plan_id, &step)?;
        Ok(step)
    }

    /// Records a status change. `running` is only set by `claim_release_step`.
    /// Succeeded/failed: from running, or (manual steps) from pending/failed
    /// once unlocked. Skipped: from pending or failed. Pending (retry/undo):
    /// from failed or skipped.
    pub fn update_release_step(
        &self,
        plan_id: &str,
        repo_id: &str,
        status: ReleaseStepStatus,
        run_id: Option<u64>,
        run_url: Option<&str>,
        note: Option<&str>,
    ) -> Result<ReleasePlan, AppError> {
        let (plan, mut step) = self.release_step(plan_id, repo_id)?;
        use ReleaseStepStatus as S;
        let allowed = match status {
            S::Running => false,
            S::Succeeded | S::Failed => {
                step.status == S::Running
                    || (step.kind == ReleaseStepKind::Manual
                        && matches!(step.status, S::Pending | S::Failed)
                        && release_step_unlocked(&plan.steps, repo_id))
            }
            S::Skipped => matches!(step.status, S::Pending | S::Failed),
            S::Pending => matches!(step.status, S::Failed | S::Skipped),
        };
        if !allowed {
            return Err(AppError::InvalidInput(format!(
                "Cannot change a {} step to {}",
                step.status.as_str(),
                status.as_str()
            )));
        }
        step.status = status;
        if let Some(url) = validate_url(run_url)? {
            step.run_url = Some(url);
        }
        if run_id.is_some() {
            step.run_id = run_id;
        }
        if let Some(n) = clean_text(note, MAX_NOTE_CHARS, "Note", false)? {
            step.note = Some(n);
        }
        if status == S::Pending {
            step.run_id = None;
            step.run_url = None;
            step.note = None;
            step.started_ms = None;
        }
        self.write_release_step(plan_id, &step)?;
        self.get_release_plan(plan_id)
    }

    pub fn delete_release_plan(&self, id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM workspace_release_plans WHERE id = ?1",
            params![id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::WorkspaceGroupRepoUpdate;

    fn dispatch(repo: &str) -> ReleaseStepInput {
        ReleaseStepInput {
            repo_id: repo.into(),
            kind: Some(ReleaseStepKind::DispatchWorkflow),
            workflow_id: Some("42".into()),
            workflow_name: Some("Deploy".into()),
            git_ref: Some("main".into()),
            environment: Some("staging".into()),
            label: None,
        }
    }

    #[test]
    fn release_plan_orders_gates_persists_and_redacts() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = dir.path().join("r.db");
        let (gid, api, web, docs, pid) = {
            let svc = StorageService::open_path(&db).expect("open");
            let g = svc.create_workspace_group("W").expect("group");
            for name in ["web", "api", "docs"] {
                svc.add_repo_to_workspace_group(&g.id, &format!("/tmp/r-{name}"), name)
                    .expect("add");
            }
            let g = svc.get_workspace_group(&g.id).expect("get");
            let id = |n: &str| {
                g.repos
                    .iter()
                    .find(|r| r.name == n)
                    .unwrap()
                    .workspace_id
                    .clone()
            };
            let (web, api, docs) = (id("web"), id("api"), id("docs"));
            // web -> api, docs -> web.
            for (repo, dep) in [(&web, &api), (&docs, &web)] {
                svc.update_workspace_group_repo(
                    &g.id,
                    repo,
                    &WorkspaceGroupRepoUpdate {
                        depends_on: vec![dep.clone()],
                        ..Default::default()
                    },
                )
                .expect("deps");
            }

            // Validation.
            assert!(svc.create_release_plan(&g.id, "R", &[]).is_err());
            assert!(svc
                .create_release_plan(&g.id, "R", &[dispatch("nope")])
                .is_err());
            assert!(svc
                .create_release_plan(&g.id, "R", &[dispatch(&api), dispatch(&api)])
                .is_err());
            let mut bad = dispatch(&api);
            bad.workflow_id = Some("../x".into());
            assert!(svc.create_release_plan(&g.id, "R", &[bad]).is_err());
            let mut bad = dispatch(&api);
            bad.git_ref = Some("--force".into());
            assert!(svc.create_release_plan(&g.id, "R", &[bad]).is_err());
            let mut bad = dispatch(&api);
            bad.environment = None;
            assert!(svc.create_release_plan(&g.id, "R", &[bad]).is_err());
            let empty_manual = ReleaseStepInput {
                repo_id: docs.clone(),
                kind: Some(ReleaseStepKind::Manual),
                ..Default::default()
            };
            assert!(svc
                .create_release_plan(&g.id, "R", &[empty_manual])
                .is_err());

            // Docs (manual) given first still lands after api; unselected web
            // keeps them in separate layers.
            let manual = ReleaseStepInput {
                repo_id: docs.clone(),
                kind: Some(ReleaseStepKind::Manual),
                label: Some(format!(
                    "Publish docs {}={}",
                    "password",
                    ["hunter", "2secret"].concat()
                )),
                ..Default::default()
            };
            let p = svc
                .create_release_plan(
                    &g.id,
                    "v2 token=ghp_abcdefghijklmnopqrstuvwxyz0123456789",
                    &[manual, dispatch(&api)],
                )
                .expect("create");
            assert!(!p.name.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
            assert!(!p.steps[1]
                .label
                .as_deref()
                .unwrap()
                .contains("hunter2secret"));
            assert_eq!(
                p.steps
                    .iter()
                    .map(|s| (s.repo_id.clone(), s.layer))
                    .collect::<Vec<_>>(),
                vec![(api.clone(), 0), (docs.clone(), 1)]
            );

            // Gating: docs locked until api succeeds or is skipped.
            assert!(!release_step_unlocked(&p.steps, &docs));
            assert!(svc
                .update_release_step(&p.id, &docs, ReleaseStepStatus::Succeeded, None, None, None)
                .is_err());
            // Manual steps cannot be "run"; running is never set directly.
            assert!(svc.claim_release_step(&p.id, &docs).is_err());
            assert!(svc
                .update_release_step(&p.id, &api, ReleaseStepStatus::Running, None, None, None)
                .is_err());
            // Dispatch step cannot be marked succeeded before it ran.
            assert!(svc
                .update_release_step(&p.id, &api, ReleaseStepStatus::Succeeded, None, None, None)
                .is_err());

            let claimed = svc.claim_release_step(&p.id, &api).expect("claim");
            assert_eq!(claimed.status, ReleaseStepStatus::Running);
            assert!(claimed.started_ms.is_some());
            // Not twice.
            assert!(svc.claim_release_step(&p.id, &api).is_err());
            assert!(svc
                .update_release_step(
                    &p.id,
                    &api,
                    ReleaseStepStatus::Succeeded,
                    Some(7),
                    Some("https://user:pw@github.com/x"),
                    None
                )
                .is_err());
            let p2 = svc
                .update_release_step(
                    &p.id,
                    &api,
                    ReleaseStepStatus::Succeeded,
                    Some(7),
                    Some("https://github.com/o/api/actions/runs/7"),
                    None,
                )
                .expect("succeeded");
            assert!(release_step_unlocked(&p2.steps, &docs));
            (g.id.clone(), api, web, docs, p.id)
        };

        // Survives restart.
        let svc = StorageService::open_path(&db).expect("reopen");
        let list = svc.list_release_plans(&gid).expect("list");
        assert_eq!(list.len(), 1);
        let p = &list[0];
        assert_eq!(p.id, pid);
        assert_eq!(p.steps[0].status, ReleaseStepStatus::Succeeded);
        assert_eq!(p.steps[0].run_id, Some(7));
        assert_eq!(p.steps[0].git_ref.as_deref(), Some("main"));
        assert_eq!(p.steps[1].status, ReleaseStepStatus::Pending);
        let p = svc
            .update_release_step(
                &pid,
                &docs,
                ReleaseStepStatus::Failed,
                None,
                Some("https://docs.example.com/build/1"),
                Some("broken link"),
            )
            .expect("manual failed");
        assert_eq!(p.steps[1].note.as_deref(), Some("broken link"));
        let p = svc
            .update_release_step(&pid, &docs, ReleaseStepStatus::Skipped, None, None, None)
            .expect("skip");
        assert_eq!(p.steps[1].status, ReleaseStepStatus::Skipped);
        let p = svc
            .update_release_step(&pid, &docs, ReleaseStepStatus::Pending, None, None, None)
            .expect("undo skip");
        assert_eq!(p.steps[1].run_url, None);
        let _ = (api, web);

        // Deleting a plan removes its steps.
        svc.delete_release_plan(&pid).expect("delete");
        assert!(svc.list_release_plans(&gid).expect("list").is_empty());
    }

    #[test]
    fn skipping_unlocks_later_layers() {
        let mk = |repo: &str, layer: u32, status: ReleaseStepStatus| ReleaseStep {
            repo_id: repo.into(),
            layer,
            kind: ReleaseStepKind::Manual,
            workflow_id: None,
            workflow_name: None,
            git_ref: None,
            environment: None,
            label: Some("x".into()),
            status,
            run_id: None,
            run_url: None,
            note: None,
            started_ms: None,
            updated_ms: 0,
        };
        let steps = vec![
            mk("a", 0, ReleaseStepStatus::Skipped),
            mk("b", 0, ReleaseStepStatus::Running),
            mk("c", 1, ReleaseStepStatus::Pending),
        ];
        assert!(release_step_unlocked(&steps, "b"));
        assert!(!release_step_unlocked(&steps, "c"));
        assert!(!release_step_unlocked(&steps, "zzz"));
    }
}
