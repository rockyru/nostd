//! Workspace templates and structure-based workspace creation (W12).
//!
//! A template keeps only structure (repository names, roles, default
//! branches, dependencies), never paths. Creating a workspace from a template
//! or an imported `.nostd/workspace.json` goes through
//! [`StorageService::create_workspace_from_structure`], which takes already
//! canonicalized folders and rolls the new workspace back on any error.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::WorkspaceGroupRepoUpdate;
use super::{map_sqlite_err, now_ms, validate_group_name, StorageService, WorkspaceGroup};
use crate::error::AppError;
use crate::workspace::portable::{validate_template_repos, TemplateRepo};

const MAX_TEMPLATES: usize = 50;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceTemplate {
    pub id: String,
    pub name: String,
    pub repositories: Vec<TemplateRepo>,
    pub created_ms: u64,
}

/// One repository to create: a structural key (portable id), a local
/// canonical folder (`None` = skip) and its metadata. `depends_on` holds keys.
#[derive(Debug, Clone)]
pub struct StructureEntry {
    pub key: String,
    pub name: String,
    pub canonical_path: Option<String>,
    pub role: Option<String>,
    pub default_branch: Option<String>,
    pub depends_on: Vec<String>,
}

impl StorageService {
    pub fn save_workspace_template(
        &self,
        name: &str,
        repositories: &[TemplateRepo],
    ) -> Result<WorkspaceTemplate, AppError> {
        let name = validate_group_name(name)?;
        validate_template_repos(repositories)?;
        let structure = serde_json::to_string(repositories)
            .map_err(|e| AppError::Io(format!("serialize template: {e}")))?;
        let id = Uuid::new_v4().to_string();
        let now = now_ms() as i64;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO workspace_templates (id, name, structure, created_ms) VALUES (?1, ?2, ?3, ?4)",
            params![id, name, structure, now],
        )
        .map_err(map_sqlite_err)?;
        conn.execute(
            "DELETE FROM workspace_templates WHERE id NOT IN (
               SELECT id FROM workspace_templates ORDER BY created_ms DESC, rowid DESC LIMIT ?1)",
            params![MAX_TEMPLATES as i64],
        )
        .map_err(map_sqlite_err)?;
        drop(conn);
        self.get_workspace_template(&id)
    }

    pub fn get_workspace_template(&self, id: &str) -> Result<WorkspaceTemplate, AppError> {
        let conn = self.lock_conn()?;
        let row: Option<(String, String, String, i64)> = conn
            .query_row(
                "SELECT id, name, structure, created_ms FROM workspace_templates WHERE id = ?1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let row = row.ok_or_else(|| AppError::NotFound(format!("Template {id}")))?;
        to_template(row)
    }

    /// Templates, newest first. Rows that fail validation are skipped.
    pub fn list_workspace_templates(&self) -> Result<Vec<WorkspaceTemplate>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, structure, created_ms FROM workspace_templates
                 ORDER BY created_ms DESC, rowid DESC",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;
        Ok(rows
            .into_iter()
            .filter_map(|r| to_template(r).ok())
            .collect())
    }

    pub fn delete_workspace_template(&self, id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM workspace_templates WHERE id = ?1", params![id])
            .map_err(map_sqlite_err)?;
        Ok(())
    }

    /// Creates a workspace, adds every entry that has a folder, then restores
    /// roles, default branches and dependencies between added repositories.
    /// The first added repository becomes active. Any error removes the new
    /// workspace again (registered folders stay in the recent list).
    pub fn create_workspace_from_structure(
        &self,
        name: &str,
        entries: &[StructureEntry],
    ) -> Result<WorkspaceGroup, AppError> {
        if !entries.iter().any(|e| e.canonical_path.is_some()) {
            return Err(AppError::InvalidInput(
                "Locate at least one repository folder".into(),
            ));
        }
        let group = self.create_workspace_group(name)?;
        let result = self.fill_workspace(&group.id, entries);
        if result.is_err() {
            let _ = self.delete_workspace_group(&group.id);
        }
        result
    }

    fn fill_workspace(
        &self,
        group_id: &str,
        entries: &[StructureEntry],
    ) -> Result<WorkspaceGroup, AppError> {
        let mut ids: Vec<(String, String)> = Vec::new();
        for e in entries {
            let Some(path) = &e.canonical_path else {
                continue;
            };
            let g = self.add_repo_to_workspace_group(group_id, path, &e.name)?;
            let added = g
                .repos
                .iter()
                .find(|r| &r.canonical_path == path)
                .ok_or_else(|| AppError::Io(format!("{path} was not added")))?;
            if ids.iter().any(|(_, id)| id == &added.workspace_id) {
                return Err(AppError::InvalidInput(format!(
                    "{path} is used for more than one repository"
                )));
            }
            ids.push((e.key.clone(), added.workspace_id.clone()));
        }
        let local = |key: &str| ids.iter().find(|(k, _)| k == key).map(|(_, id)| id.clone());
        for e in entries {
            let Some(id) = local(&e.key) else {
                continue;
            };
            let update = WorkspaceGroupRepoUpdate {
                role: e.role.clone(),
                default_branch: e.default_branch.clone(),
                depends_on: e.depends_on.iter().filter_map(|d| local(d)).collect(),
            };
            self.update_workspace_group_repo(group_id, &id, &update)?;
        }
        let first = ids.first().map(|(_, id)| id.as_str());
        self.activate_workspace_group(group_id, first)
    }
}

fn to_template(row: (String, String, String, i64)) -> Result<WorkspaceTemplate, AppError> {
    let (id, name, structure, created) = row;
    let repositories: Vec<TemplateRepo> = serde_json::from_str(&structure)
        .map_err(|e| AppError::InvalidInput(format!("Template {id} is corrupt: {e}")))?;
    validate_template_repos(&repositories)?;
    Ok(WorkspaceTemplate {
        id,
        name,
        repositories,
        created_ms: created as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, path: Option<&str>, deps: &[&str]) -> StructureEntry {
        StructureEntry {
            key: key.into(),
            name: key.into(),
            canonical_path: path.map(String::from),
            role: Some(format!("{key}-role")),
            default_branch: Some("main".into()),
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    #[test]
    fn templates_persist_and_create_workspaces() {
        let svc = StorageService::open_in_memory().unwrap();
        let repos = vec![
            TemplateRepo {
                id: "api".into(),
                name: "api".into(),
                role: Some("backend".into()),
                default_branch: Some("main".into()),
                depends_on: vec![],
            },
            TemplateRepo {
                id: "web".into(),
                name: "web".into(),
                role: None,
                default_branch: None,
                depends_on: vec!["api".into()],
            },
        ];
        let t = svc.save_workspace_template("Pulse", &repos).unwrap();
        assert_eq!(svc.list_workspace_templates().unwrap(), vec![t.clone()]);
        let mut cyclic = repos.clone();
        cyclic[0].depends_on = vec!["web".into()];
        assert!(svc.save_workspace_template("Bad", &cyclic).is_err());

        let g = svc
            .create_workspace_from_structure(
                "From template",
                &[
                    entry("api", Some("/tmp/t-api"), &[]),
                    entry("web", Some("/tmp/t-web"), &["api"]),
                    entry("docs", None, &["api"]),
                ],
            )
            .unwrap();
        assert_eq!(g.repos.len(), 2);
        assert_eq!(
            g.active_repo_id.as_deref(),
            Some(g.repos[0].workspace_id.as_str())
        );
        assert_eq!(g.repos[1].depends_on, vec![g.repos[0].workspace_id.clone()]);
        assert_eq!(g.repos[0].role.as_deref(), Some("api-role"));

        svc.delete_workspace_template(&t.id).unwrap();
        assert!(svc.list_workspace_templates().unwrap().is_empty());
    }

    #[test]
    fn failed_creation_rolls_back_the_workspace() {
        let svc = StorageService::open_in_memory().unwrap();
        let before = svc.list_workspace_groups().unwrap().len();
        let mut bad = entry("api", Some("/tmp/t-bad"), &[]);
        bad.default_branch = Some("..bad".into());
        assert!(svc.create_workspace_from_structure("W", &[bad]).is_err());
        assert!(svc
            .create_workspace_from_structure("W", &[entry("a", None, &[])])
            .is_err());
        assert_eq!(svc.list_workspace_groups().unwrap().len(), before);
    }
}
