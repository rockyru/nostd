//! Task -> requirement links (SC-09).
//!
//! A task addresses some requirement keys (`REQ-NNN`) of its linked spec.
//! Storage only checks the key format and the task's revision; that the
//! keys exist in the spec's current spec.md is checked by the caller
//! (`specs::stage_context::set_task_requirements`), which re-reads the file.

use rusqlite::{params, Connection};

use super::tasks::{bump, check_revision, task_head};
use super::{map_sqlite_err, now_ms, StorageService, TaskDetail};
use crate::error::AppError;

/// Links per task.
pub const MAX_TASK_REQUIREMENTS: usize = 200;

/// `REQ-` followed by 3-6 digits (the parser's key format).
pub fn validate_requirement_key(key: &str) -> Result<(), AppError> {
    let ok = key
        .strip_prefix("REQ-")
        .is_some_and(|d| (3..=6).contains(&d.len()) && d.bytes().all(|b| b.is_ascii_digit()));
    if !ok {
        return Err(AppError::InvalidInput(format!(
            "Invalid requirement key {}",
            key.chars().take(32).collect::<String>()
        )));
    }
    Ok(())
}

pub(super) fn task_requirement_keys(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<String>, AppError> {
    let mut stmt = conn
        .prepare(
            "SELECT requirement_key FROM task_requirements WHERE task_id = ?1
             ORDER BY requirement_key",
        )
        .map_err(map_sqlite_err)?;
    let rows = stmt
        .query_map(params![task_id], |r| r.get::<_, String>(0))
        .map_err(map_sqlite_err)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(map_sqlite_err);
    rows
}

impl StorageService {
    /// Replaces the task's requirement links. `keys` must already be checked
    /// against the linked spec; the task must still have a spec.
    pub fn set_task_requirements(
        &self,
        workspace_id: &str,
        task_id: &str,
        expected_revision: i64,
        keys: &[String],
    ) -> Result<TaskDetail, AppError> {
        if keys.len() > MAX_TASK_REQUIREMENTS {
            return Err(AppError::InvalidInput(format!(
                "At most {MAX_TASK_REQUIREMENTS} requirements per task"
            )));
        }
        for k in keys {
            validate_requirement_key(k)?;
        }
        let mut sorted: Vec<&String> = keys.iter().collect();
        sorted.sort();
        sorted.dedup();
        {
            let mut conn = self.lock_conn()?;
            let tx = conn.transaction().map_err(map_sqlite_err)?;
            let head = task_head(&tx, workspace_id, task_id)?;
            check_revision(head.revision, expected_revision)?;
            let has_spec: bool = tx
                .query_row(
                    "SELECT spec_id IS NOT NULL FROM tasks WHERE id = ?1",
                    params![task_id],
                    |r| r.get(0),
                )
                .map_err(map_sqlite_err)?;
            if !has_spec && !sorted.is_empty() {
                return Err(AppError::InvalidInput(
                    "Link a spec to the task before choosing requirements".into(),
                ));
            }
            tx.execute(
                "DELETE FROM task_requirements WHERE task_id = ?1",
                params![task_id],
            )
            .map_err(map_sqlite_err)?;
            let now = now_ms() as i64;
            for k in sorted {
                tx.execute(
                    "INSERT INTO task_requirements (task_id, requirement_key, created_ms)
                     VALUES (?1, ?2, ?3)",
                    params![task_id, k, now],
                )
                .map_err(map_sqlite_err)?;
            }
            bump(&tx, task_id, expected_revision)?;
            tx.commit().map_err(map_sqlite_err)?;
        }
        self.get_task(workspace_id, task_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspace::scope::{resolve_scope, RepoScope};

    #[test]
    fn requirement_key_format() {
        for ok in ["REQ-001", "REQ-999999"] {
            assert!(validate_requirement_key(ok).is_ok(), "{ok}");
        }
        for bad in [
            "REQ-",
            "REQ-1",
            "req-001",
            "REQ-1234567",
            "AC-001",
            "REQ-00a",
            " REQ-001",
        ] {
            assert!(validate_requirement_key(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn upgrades_a_v17_database() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("v17.db");
        {
            let mut conn = rusqlite::Connection::open(&db).unwrap();
            conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
            super::super::apply_migrations_through(&mut conn, 17).unwrap();
            let n: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'task_requirements'",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 0);
        }
        let s = StorageService::open_path(&db).unwrap();
        let repo_dir = std::fs::canonicalize(dir.path()).unwrap().join("api");
        std::fs::create_dir(&repo_dir).unwrap();
        let g = s.create_workspace_group("W").unwrap();
        let g = s
            .add_repo_to_workspace_group(&g.id, repo_dir.to_str().unwrap(), "api")
            .unwrap();
        let scope = resolve_scope(
            &s,
            &RepoScope {
                workspace_id: g.id.clone(),
                repo_ids: vec![g.repos[0].workspace_id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
        let t = s.create_task(&scope, "T", "").unwrap();
        assert!(t.requirement_keys.is_empty());
        // No spec linked: links are refused.
        let err = s
            .set_task_requirements(
                &g.id,
                &t.summary.id,
                t.summary.revision,
                &["REQ-001".into()],
            )
            .unwrap_err();
        assert!(matches!(err, AppError::InvalidInput(_)));
        let v: i64 = s
            .lock_conn()
            .unwrap()
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(v, super::super::LATEST_SCHEMA_VERSION as i64);
    }
}
