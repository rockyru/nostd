//! Cross-repository orchestrations (W8): one task, one agent session per
//! repository, started layer by layer in dependency order. Only the plan and
//! progress are stored; the task text is redacted and no secrets are kept.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{map_sqlite_err, now_ms, StorageService};
use crate::agents::protocol::Provider;
use crate::agents::redaction::redact_secrets;
use crate::error::AppError;

const MAX_TASK_CHARS: usize = 20_000;
const MAX_SESSION_ID_LEN: usize = 200;
const MAX_PROFILE_ID_LEN: usize = 200;
/// Oldest orchestrations beyond this count are pruned per workspace.
const MAX_ORCHESTRATIONS_PER_GROUP: usize = 50;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum OrchestrationRepoStatus {
    Pending,
    Running,
    Done,
    Failed,
}

impl OrchestrationRepoStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "running" => Self::Running,
            "done" => Self::Done,
            "failed" => Self::Failed,
            _ => Self::Pending,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OrchestrationRepo {
    pub repo_id: String,
    /// Dependency layer (0 = no dependencies among the workspace's repositories).
    pub layer: u32,
    pub status: OrchestrationRepoStatus,
    pub session_id: Option<String>,
    /// The task run this repository's session records (task-linked
    /// orchestrations only, SC-12).
    #[serde(default)]
    pub task_run_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Orchestration {
    pub id: String,
    pub group_id: String,
    /// Redacted task text.
    pub task: String,
    pub provider: Provider,
    pub profile_id: Option<String>,
    /// Layers up to and including this one may start even if earlier layers
    /// are not done ("continue anyway"); `-1` = none released.
    pub released_layer: i64,
    /// The SC-02 task this orchestration runs (SC-12); `None` for plain W8.
    #[serde(default)]
    pub task_id: Option<String>,
    pub repos: Vec<OrchestrationRepo>,
    /// Set by `workspace_orchestration_update_repo` when the task-run sync
    /// failed (the W8 status was still recorded). Never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_error: Option<String>,
    pub created_ms: u64,
    pub updated_ms: u64,
}

fn validate_session_id(id: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(id) = id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if id.len() > MAX_SESSION_ID_LEN || id.chars().any(char::is_control) {
        return Err(AppError::InvalidInput("Invalid session id".into()));
    }
    Ok(Some(id.to_string()))
}

impl StorageService {
    /// Creates an orchestration for `repo_ids` (all in the workspace), with
    /// each repository's layer taken from the workspace's dependency order so
    /// transitive dependencies through unselected repositories still count.
    pub fn create_orchestration(
        &self,
        group_id: &str,
        task: &str,
        provider: Provider,
        profile_id: Option<&str>,
        repo_ids: &[String],
    ) -> Result<Orchestration, AppError> {
        self.create_orchestration_for(group_id, task, provider, profile_id, repo_ids, None)
    }

    /// [`Self::create_orchestration`], optionally for an SC-02 task of the
    /// same workspace (SC-12): its repositories must be in the task's scope
    /// and not marked out of scope.
    pub fn create_orchestration_for(
        &self,
        group_id: &str,
        task: &str,
        provider: Provider,
        profile_id: Option<&str>,
        repo_ids: &[String],
        task_id: Option<&str>,
    ) -> Result<Orchestration, AppError> {
        if let Some(tid) = task_id {
            let t = self.get_task(group_id, tid)?;
            for id in repo_ids {
                match t.repos.iter().find(|r| &r.repo_id == id) {
                    None => {
                        return Err(AppError::InvalidInput(format!(
                            "{id} is not in the scope of task {}",
                            t.summary.stable_key
                        )))
                    }
                    Some(r) if r.out_of_scope_reason.is_some() => {
                        return Err(AppError::InvalidInput(format!(
                            "{id} was marked out of scope for task {}",
                            t.summary.stable_key
                        )))
                    }
                    Some(_) => {}
                }
            }
        }
        let task = task.trim();
        if task.is_empty() || task.chars().count() > MAX_TASK_CHARS {
            return Err(AppError::InvalidInput(format!(
                "Task must be 1–{MAX_TASK_CHARS} characters"
            )));
        }
        let profile_id = profile_id.map(str::trim).filter(|p| !p.is_empty());
        if profile_id.is_some_and(|p| p.len() > MAX_PROFILE_ID_LEN || p.contains('\0')) {
            return Err(AppError::InvalidInput("Invalid profile id".into()));
        }
        let group = self.get_workspace_group(group_id)?;
        let mut selected: Vec<&String> = Vec::new();
        for id in repo_ids {
            if !group.repos.iter().any(|r| &r.workspace_id == id) {
                return Err(AppError::InvalidInput(format!(
                    "{id} is not a repository of workspace {}",
                    group.name
                )));
            }
            if !selected.contains(&id) {
                selected.push(id);
            }
        }
        if selected.is_empty() {
            return Err(AppError::InvalidInput(
                "Pick at least one repository".into(),
            ));
        }
        let order = self.workspace_group_dependency_order(group_id)?;
        let mut repos: Vec<OrchestrationRepo> = Vec::new();
        let mut layer = 0u32;
        for full_layer in &order.layers {
            let mut any = false;
            for id in full_layer.iter().filter(|id| selected.contains(id)) {
                repos.push(OrchestrationRepo {
                    repo_id: id.clone(),
                    layer,
                    status: OrchestrationRepoStatus::Pending,
                    session_id: None,
                    task_run_id: None,
                });
                any = true;
            }
            if any {
                layer += 1;
            }
        }

        let id = Uuid::new_v4().to_string();
        let now = now_ms() as i64;
        let redacted = redact_secrets(task);
        let provider_s = serde_json::to_value(provider)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default();
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            tx.execute(
                "INSERT INTO workspace_orchestrations
                 (id, group_id, task, provider, profile_id, released_layer, created_ms, updated_ms,
                  task_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, -1, ?6, ?6, ?7)",
                params![id, group_id, redacted, provider_s, profile_id, now, task_id],
            )
            .map_err(map_sqlite_err)?;
            for (pos, r) in repos.iter().enumerate() {
                tx.execute(
                    "INSERT INTO workspace_orchestration_repos
                     (orchestration_id, repo_id, position, layer, status, session_id)
                     VALUES (?1, ?2, ?3, ?4, 'pending', NULL)",
                    params![id, r.repo_id, pos as i64, r.layer as i64],
                )
                .map_err(map_sqlite_err)?;
            }
            tx.execute(
                "DELETE FROM workspace_orchestrations WHERE group_id = ?1 AND id NOT IN (
                   SELECT id FROM workspace_orchestrations WHERE group_id = ?1
                   ORDER BY created_ms DESC, rowid DESC LIMIT ?2)",
                params![group_id, MAX_ORCHESTRATIONS_PER_GROUP as i64],
            )
            .map_err(map_sqlite_err)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_orchestration(&id)
    }

    /// Orchestrations of a workspace, newest first.
    pub fn list_orchestrations(&self, group_id: &str) -> Result<Vec<Orchestration>, AppError> {
        let ids: Vec<String> = {
            let conn = self.lock_conn()?;
            let mut stmt = conn
                .prepare(
                    "SELECT id FROM workspace_orchestrations WHERE group_id = ?1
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
        ids.iter().map(|id| self.get_orchestration(id)).collect()
    }

    pub fn get_orchestration(&self, id: &str) -> Result<Orchestration, AppError> {
        let conn = self.lock_conn()?;
        let head = conn
            .query_row(
                "SELECT group_id, task, provider, profile_id, released_layer, created_ms, updated_ms,
                    task_id
                 FROM workspace_orchestrations WHERE id = ?1",
                params![id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, i64>(6)?,
                        row.get::<_, Option<String>>(7)?,
                    ))
                },
            )
            .optional()
            .map_err(map_sqlite_err)?
            .ok_or_else(|| AppError::NotFound(format!("Orchestration {id}")))?;
        let provider: Provider = serde_json::from_value(serde_json::Value::String(head.2))
            .map_err(|_| AppError::InvalidInput("Unknown provider".into()))?;
        let mut stmt = conn
            .prepare(
                "SELECT repo_id, layer, status, session_id, task_run_id
                 FROM workspace_orchestration_repos
                 WHERE orchestration_id = ?1 ORDER BY position",
            )
            .map_err(map_sqlite_err)?;
        let repos = stmt
            .query_map(params![id], |row| {
                Ok(OrchestrationRepo {
                    repo_id: row.get(0)?,
                    layer: row.get::<_, i64>(1)? as u32,
                    status: OrchestrationRepoStatus::parse(&row.get::<_, String>(2)?),
                    session_id: row.get(3)?,
                    task_run_id: row.get(4)?,
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(Orchestration {
            id: id.to_string(),
            group_id: head.0,
            task: head.1,
            provider,
            profile_id: head.3,
            released_layer: head.4,
            task_id: head.7,
            repos,
            sync_error: None,
            created_ms: head.5 as u64,
            updated_ms: head.6 as u64,
        })
    }

    /// Records a repository's status and (once started) its agent session.
    pub fn update_orchestration_repo(
        &self,
        id: &str,
        repo_id: &str,
        status: OrchestrationRepoStatus,
        session_id: Option<&str>,
    ) -> Result<Orchestration, AppError> {
        let session_id = validate_session_id(session_id)?;
        {
            let conn = self.lock_conn()?;
            let n = conn
                .execute(
                    "UPDATE workspace_orchestration_repos
                     SET status = ?3, session_id = COALESCE(?4, session_id)
                     WHERE orchestration_id = ?1 AND repo_id = ?2",
                    params![id, repo_id, status.as_str(), session_id],
                )
                .map_err(map_sqlite_err)?;
            if n == 0 {
                return Err(AppError::NotFound(format!(
                    "Repository {repo_id} in orchestration {id}"
                )));
            }
            conn.execute(
                "UPDATE workspace_orchestrations SET updated_ms = ?2 WHERE id = ?1",
                params![id, now_ms() as i64],
            )
            .map_err(map_sqlite_err)?;
        }
        self.get_orchestration(id)
    }

    /// Lets `layer` start before earlier layers are done ("continue anyway").
    pub fn release_orchestration_layer(
        &self,
        id: &str,
        layer: u32,
    ) -> Result<Orchestration, AppError> {
        let current = self.get_orchestration(id)?;
        let max = current.repos.iter().map(|r| r.layer).max().unwrap_or(0);
        if layer > max {
            return Err(AppError::InvalidInput(format!("No layer {layer}")));
        }
        {
            let conn = self.lock_conn()?;
            conn.execute(
                "UPDATE workspace_orchestrations
                 SET released_layer = MAX(released_layer, ?2), updated_ms = ?3 WHERE id = ?1",
                params![id, layer as i64, now_ms() as i64],
            )
            .map_err(map_sqlite_err)?;
        }
        self.get_orchestration(id)
    }

    /// Links (or unlinks) the task run of one repository row (SC-12).
    pub fn set_orchestration_repo_run(
        &self,
        id: &str,
        repo_id: &str,
        task_run_id: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE workspace_orchestration_repos SET task_run_id = ?3
             WHERE orchestration_id = ?1 AND repo_id = ?2",
            params![id, repo_id, task_run_id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    /// Retry: a failed repository row goes back to pending (no session, no
    /// run), so the next scheduling pass starts it again (SC-12).
    pub fn retry_orchestration_repo(
        &self,
        id: &str,
        repo_id: &str,
    ) -> Result<Orchestration, AppError> {
        {
            let conn = self.lock_conn()?;
            let n = conn
                .execute(
                    "UPDATE workspace_orchestration_repos
                     SET status = 'pending', session_id = NULL, task_run_id = NULL
                     WHERE orchestration_id = ?1 AND repo_id = ?2 AND status = 'failed'",
                    params![id, repo_id],
                )
                .map_err(map_sqlite_err)?;
            if n == 0 {
                return Err(AppError::InvalidInput(
                    "Only a failed repository can be retried".into(),
                ));
            }
            conn.execute(
                "UPDATE workspace_orchestrations SET updated_ms = ?2 WHERE id = ?1",
                params![id, now_ms() as i64],
            )
            .map_err(map_sqlite_err)?;
        }
        self.get_orchestration(id)
    }

    pub fn delete_orchestration(&self, id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM workspace_orchestrations WHERE id = ?1",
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

    #[test]
    fn orchestration_persists_layers_status_and_redacts_task() {
        let dir = tempfile::tempdir().expect("tmp");
        let db = dir.path().join("o.db");
        let (gid, api, web, docs, oid) = {
            let svc = StorageService::open_path(&db).expect("open");
            let g = svc.create_workspace_group("W").expect("group");
            for name in ["web", "api", "docs"] {
                svc.add_repo_to_workspace_group(&g.id, &format!("/tmp/o-{name}"), name)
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
            // web -> api, docs -> web (docs transitively after api).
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

            assert!(svc
                .create_orchestration(
                    &g.id,
                    "  ",
                    Provider::Codex,
                    None,
                    std::slice::from_ref(&api)
                )
                .is_err());
            assert!(svc
                .create_orchestration(&g.id, "t", Provider::Codex, None, &[])
                .is_err());
            assert!(svc
                .create_orchestration(&g.id, "t", Provider::Codex, None, &["nope".into()])
                .is_err());

            // Unselected `web` still separates api and docs into two layers.
            let o = svc
                .create_orchestration(
                    &g.id,
                    "Rename field; token=ghp_abcdefghijklmnopqrstuvwxyz0123456789",
                    Provider::ClaudeTerminal,
                    Some("work"),
                    &[docs.clone(), api.clone(), api.clone()],
                )
                .expect("create");
            assert!(!o.task.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
            assert!(o.task.starts_with("Rename field"));
            assert_eq!(
                o.repos
                    .iter()
                    .map(|r| (r.repo_id.clone(), r.layer))
                    .collect::<Vec<_>>(),
                vec![(api.clone(), 0), (docs.clone(), 1)]
            );
            assert_eq!(o.released_layer, -1);

            svc.update_orchestration_repo(
                &o.id,
                &api,
                OrchestrationRepoStatus::Running,
                Some("sess-1"),
            )
            .expect("run");
            svc.update_orchestration_repo(&o.id, &api, OrchestrationRepoStatus::Done, None)
                .expect("done");
            assert!(svc
                .update_orchestration_repo(&o.id, &web, OrchestrationRepoStatus::Done, None)
                .is_err());
            assert!(svc.release_orchestration_layer(&o.id, 9).is_err());
            svc.release_orchestration_layer(&o.id, 1).expect("release");
            (g.id.clone(), api, web, docs, o.id)
        };

        // Survives restart.
        let svc = StorageService::open_path(&db).expect("reopen");
        let list = svc.list_orchestrations(&gid).expect("list");
        assert_eq!(list.len(), 1);
        let o = &list[0];
        assert_eq!(o.id, oid);
        assert_eq!(o.provider, Provider::ClaudeTerminal);
        assert_eq!(o.profile_id.as_deref(), Some("work"));
        assert_eq!(o.released_layer, 1);
        assert_eq!(o.repos[0].status, OrchestrationRepoStatus::Done);
        assert_eq!(o.repos[0].session_id.as_deref(), Some("sess-1"));
        assert_eq!(o.repos[1].repo_id, docs);
        assert_eq!(o.repos[1].status, OrchestrationRepoStatus::Pending);
        let _ = (api, web);

        // Deleting removes it with its repositories.
        svc.delete_orchestration(&oid).expect("delete");
        assert!(svc.list_orchestrations(&gid).expect("list").is_empty());
    }
}
