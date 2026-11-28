//! Ops links (SC-16, SDD-016): pull requests, commits and CI runs that
//! came out of an approved review of a task run. Recorded only by Rust
//! from the actual result of the publish / commit / CI read, never from a
//! renderer-supplied URL.

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{map_sqlite_err, now_ms, StorageService};
use crate::error::AppError;

const MAX_URL_LEN: usize = 2_000;
const MAX_LOOKUP_URLS: usize = 200;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskLinkKind {
    PullRequest,
    CiRun,
    Commit,
}

impl TaskLinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PullRequest => "pull_request",
            Self::CiRun => "ci_run",
            Self::Commit => "commit",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "pull_request" => Self::PullRequest,
            "ci_run" => Self::CiRun,
            _ => Self::Commit,
        }
    }
}

/// One link, with the task and spec keys the Ops chip shows.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskLink {
    pub id: String,
    pub task_id: String,
    pub task_key: String,
    pub task_title: String,
    pub spec_id: Option<String>,
    pub spec_key: Option<String>,
    pub kind: TaskLinkKind,
    /// The URL, or the commit sha for `commit`.
    pub url: String,
    pub repo_id: String,
    pub review_run_id: Option<String>,
    pub created_ms: i64,
}

/// `https://github.com/<owner>/<repo>/pull/<n>` or `/actions/runs/<id>`:
/// GitHub web URLs only, no query, fragment or credentials.
pub fn validate_github_url(url: &str) -> Result<(), AppError> {
    let ok = url.len() <= MAX_URL_LEN
        && url.strip_prefix("https://github.com/").is_some_and(|rest| {
            !rest.is_empty()
                && rest
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c))
                && !rest
                    .split('/')
                    .any(|p| p.is_empty() || p == "." || p == "..")
        });
    if !ok {
        return Err(AppError::InvalidInput("Not a GitHub web URL".into()));
    }
    Ok(())
}

fn validate_sha(sha: &str) -> Result<(), AppError> {
    if !(7..=64).contains(&sha.len()) || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AppError::InvalidInput("Invalid commit sha".into()));
    }
    Ok(())
}

/// `owner/repo` and the PR number of a GitHub pull request URL.
pub fn pull_slug(url: &str) -> Result<(String, u64), AppError> {
    validate_github_url(url)?;
    let rest = url.trim_start_matches("https://github.com/");
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [owner, repo, "pull", n] => n
            .parse::<u64>()
            .map(|n| (format!("{owner}/{repo}"), n))
            .map_err(|_| AppError::InvalidInput("Not a pull request URL".into())),
        _ => Err(AppError::InvalidInput("Not a pull request URL".into())),
    }
}

const LINK_SELECT: &str = "SELECT l.id, l.task_id, t.stable_key, t.title, t.spec_id, s.spec_key,
        l.kind, l.url, l.repo_id, l.review_run_id, l.created_ms
     FROM task_links l
     JOIN tasks t ON t.id = l.task_id
     LEFT JOIN specifications s ON s.id = t.spec_id";

fn row_to_link(r: &rusqlite::Row<'_>) -> rusqlite::Result<TaskLink> {
    Ok(TaskLink {
        id: r.get(0)?,
        task_id: r.get(1)?,
        task_key: r.get(2)?,
        task_title: r.get(3)?,
        spec_id: r.get(4)?,
        spec_key: r.get(5)?,
        kind: TaskLinkKind::parse(&r.get::<_, String>(6)?),
        url: r.get(7)?,
        repo_id: r.get(8)?,
        review_run_id: r.get(9)?,
        created_ms: r.get(10)?,
    })
}

impl StorageService {
    /// Records `kind`/`url` against the task of the review run's task run.
    /// The review must be approved, with its approval consumed by the
    /// commit `approved_sha` (as `commit_approved_review` records it);
    /// otherwise the call is refused. `None` when the review is not linked
    /// to a task run (nothing to do). Idempotent per (task, kind, url).
    pub fn record_review_task_link(
        &self,
        review_run_id: &str,
        approved_sha: &str,
        kind: TaskLinkKind,
        url: &str,
    ) -> Result<Option<TaskLink>, AppError> {
        validate_sha(approved_sha)?;
        match kind {
            TaskLinkKind::Commit if !url.eq_ignore_ascii_case(approved_sha) => {
                return Err(AppError::InvalidInput(
                    "Commit link must be the approved commit".into(),
                ))
            }
            TaskLinkKind::Commit => validate_sha(url)?,
            _ => validate_github_url(url)?,
        }
        let conn = self.lock_conn()?;
        let approved: Option<String> = conn
            .query_row(
                "SELECT a.id FROM review_approvals a JOIN review_runs v ON v.id = a.run_id
                 WHERE a.run_id = ?1 AND a.decision = 'approved' AND v.state = 'done'
                   AND a.consumed_ms IS NOT NULL AND lower(a.target_ref) = lower(?2)
                 LIMIT 1",
                params![review_run_id, approved_sha],
                |r| r.get(0),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        if approved.is_none() {
            return Err(AppError::Conflict(
                "No consumed approval of this review for that commit".into(),
            ));
        }
        let found: Option<(String, String)> = conn
            .query_row(
                "SELECT r.task_id, r.repo_id FROM review_runs v
                 JOIN task_runs r ON r.id = v.task_run_id WHERE v.id = ?1",
                params![review_run_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(map_sqlite_err)?;
        let Some((task_id, repo_id)) = found else {
            return Ok(None);
        };
        Self::insert_link(&conn, &task_id, kind, url, &repo_id, Some(review_run_id))
    }

    fn insert_link(
        conn: &rusqlite::Connection,
        task_id: &str,
        kind: TaskLinkKind,
        url: &str,
        repo_id: &str,
        review_run_id: Option<&str>,
    ) -> Result<Option<TaskLink>, AppError> {
        conn.execute(
            "INSERT OR IGNORE INTO task_links
                (id, task_id, kind, url, repo_id, review_run_id, created_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                Uuid::new_v4().to_string(),
                task_id,
                kind.as_str(),
                url,
                repo_id,
                review_run_id,
                now_ms() as i64
            ],
        )
        .map_err(map_sqlite_err)?;
        conn.query_row(
            &format!("{LINK_SELECT} WHERE l.task_id = ?1 AND l.kind = ?2 AND l.url = ?3"),
            params![task_id, kind.as_str(), url],
            row_to_link,
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    /// A CI run link of a task that already has the pull request link.
    pub fn record_ci_task_link(
        &self,
        task_id: &str,
        repo_id: &str,
        url: &str,
    ) -> Result<Option<TaskLink>, AppError> {
        validate_github_url(url)?;
        let conn = self.lock_conn()?;
        Self::insert_link(&conn, task_id, TaskLinkKind::CiRun, url, repo_id, None)
    }

    /// Links of every task of `workspace_id` whose URL is one of `urls`
    /// (the Ops pull request list). Unknown URLs are ignored.
    pub fn task_links_for_urls(
        &self,
        workspace_id: &str,
        urls: &[String],
    ) -> Result<Vec<TaskLink>, AppError> {
        if urls.len() > MAX_LOOKUP_URLS {
            return Err(AppError::InvalidInput(format!(
                "At most {MAX_LOOKUP_URLS} URLs"
            )));
        }
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(&format!(
                "{LINK_SELECT} WHERE t.workspace_id = ?1 AND l.url = ?2
                 ORDER BY l.created_ms DESC"
            ))
            .map_err(map_sqlite_err)?;
        let mut out = Vec::new();
        for url in urls {
            if url.len() > MAX_URL_LEN {
                continue;
            }
            let rows = stmt
                .query_map(params![workspace_id, url], row_to_link)
                .map_err(map_sqlite_err)?;
            for r in rows {
                out.push(r.map_err(map_sqlite_err)?);
            }
        }
        Ok(out)
    }

    /// Raw SQL for other modules' test fixtures.
    #[cfg(test)]
    pub(crate) fn exec_batch_for_tests(&self, sql: &str) {
        self.lock_conn().unwrap().execute_batch(sql).unwrap();
    }

    /// Every link of one task of `workspace_id`, newest first.
    pub fn task_links(&self, workspace_id: &str, task_id: &str) -> Result<Vec<TaskLink>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(&format!(
                "{LINK_SELECT} WHERE t.workspace_id = ?1 AND l.task_id = ?2
                 ORDER BY l.created_ms DESC, l.rowid DESC"
            ))
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![workspace_id, task_id], row_to_link)
            .map_err(map_sqlite_err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(map_sqlite_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v21_database_upgrades_to_v22_with_task_links() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("nostd.db");
        {
            let mut conn = rusqlite::Connection::open(&db).unwrap();
            crate::storage::apply_migrations_through_for_tests(&mut conn, 21).unwrap();
            conn.execute_batch(
                "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
                     VALUES ('g1', 'Old', NULL, 1, 1);
                 INSERT INTO tasks (id, workspace_id, seq, stable_key, title, state,
                     workflow_mode, created_ms, updated_ms)
                     VALUES ('t1', 'g1', 1, 'TASK-0001', 'T', 'running', 'direct', 1, 1);
                 INSERT INTO task_runs (id, task_id, repo_id, state, started_ms)
                     VALUES ('r1', 't1', 'repo', 'completed', 1);
                 INSERT INTO review_runs (id, source_session_id, chain_id, round, scope,
                     provider, state, created_ms, updated_ms, task_run_id, run_json)
                     VALUES ('v1', 's', 'c', 1, 'workingTree', 'codex', 'done', 1, 1, 'r1', '{}');
                 INSERT INTO review_approvals (id, run_id, tree_id, decision, decided_ms, consumed_ms, target_ref)
                     VALUES ('a1', 'v1', 't', 'approved', 1, 2, 'abc1234');",
            )
            .unwrap();
        }
        let svc = StorageService::open_path(&db).unwrap();
        assert!(svc.task_links("g1", "t1").unwrap().is_empty());
        let l = svc
            .record_review_task_link(
                "v1",
                "abc1234",
                TaskLinkKind::PullRequest,
                "https://github.com/o/r/pull/1",
            )
            .unwrap()
            .unwrap();
        assert_eq!(
            (l.task_key.as_str(), l.repo_id.as_str()),
            ("TASK-0001", "repo")
        );
        assert_eq!(l.spec_key, None);
        // Deleting the task deletes its links.
        svc.exec_batch_for_tests("DELETE FROM tasks WHERE id = 't1';");
        assert!(svc
            .task_links_for_urls("g1", &["https://github.com/o/r/pull/1".into()])
            .unwrap()
            .is_empty());
    }

    #[test]
    fn github_urls_are_validated() {
        assert!(validate_github_url("https://github.com/o/r/pull/12").is_ok());
        assert!(validate_github_url("https://github.com/o/r/actions/runs/99").is_ok());
        for bad in [
            "http://github.com/o/r/pull/1",
            "https://github.com.evil.io/o/r/pull/1",
            "https://github.com/o/r/pull/1?x=1",
            "https://github.com/o/../pull/1",
            "https://github.com/",
            "javascript:alert(1)",
            "https://user@github.com/o/r/pull/1",
        ] {
            assert!(validate_github_url(bad).is_err(), "{bad}");
        }
        assert_eq!(
            pull_slug("https://github.com/o/r/pull/12").unwrap(),
            ("o/r".to_string(), 12)
        );
        assert!(pull_slug("https://github.com/o/r/actions/runs/9").is_err());
        assert!(validate_sha("abc1234").is_ok());
        assert!(validate_sha("xyz1234").is_err());
    }
}
