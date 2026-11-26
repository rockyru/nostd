use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::AppError;
use crate::workspace::MAX_FILE_BYTES;

const DEFAULT_SETTINGS_KEY: &str = "workbench";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecord {
    pub id: String,
    pub canonical_path: String,
    pub name: String,
    pub pinned: bool,
    pub last_opened_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PersistedTab {
    pub relative_path: String,
    pub tab_order: i64,
    pub cursor_line: u32,
    pub cursor_col: u32,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DirtyBufferRecord {
    pub relative_path: String,
    pub content: String,
    pub base_modified_ms: Option<u64>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSessionState {
    pub workspace: WorkspaceRecord,
    pub tabs: Vec<PersistedTab>,
    pub dirty_buffers: Vec<DirtyBufferRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub theme: String,
    pub editor_font_size: u16,
    pub terminal_font_size: u16,
    pub show_terminal: bool,
    pub sidebar_panel: String,
    pub last_workspace_path: Option<String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            editor_font_size: 13,
            terminal_font_size: 12,
            show_terminal: true,
            sidebar_panel: "explorer".to_string(),
            last_workspace_path: None,
        }
    }
}

impl AppSettings {
    pub fn sanitized(&self) -> Self {
        let theme = if self.theme == "light" {
            "light".to_string()
        } else {
            "dark".to_string()
        };

        let sidebar_panel = match self.sidebar_panel.as_str() {
            "explorer" | "search" | "git" | "settings" => self.sidebar_panel.clone(),
            _ => "explorer".to_string(),
        };

        let last_workspace_path = self
            .last_workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains('\0'))
            .map(ToString::to_string);

        Self {
            theme,
            editor_font_size: self.editor_font_size.clamp(10, 24),
            terminal_font_size: self.terminal_font_size.clamp(10, 24),
            show_terminal: self.show_terminal,
            sidebar_panel,
            last_workspace_path,
        }
    }
}

pub struct StorageService {
    conn: Mutex<Connection>,
}

impl StorageService {
    pub fn open_path(db_path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                AppError::StorageError(format!(
                    "Failed creating database directory {}: {e}",
                    parent.display()
                ))
            })?;
        }
        let conn = Connection::open(db_path).map_err(|e| {
            AppError::StorageError(format!(
                "Failed opening SQLite DB {}: {e}",
                db_path.display()
            ))
        })?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> Result<Self, AppError> {
        let conn = Connection::open_in_memory().map_err(|e| {
            AppError::StorageError(format!("Failed opening in-memory SQLite DB: {e}"))
        })?;
        Self::init(conn)
    }

    fn init(mut conn: Connection) -> Result<Self, AppError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(|e| AppError::StorageError(format!("Failed configuring SQLite pragmas: {e}")))?;

        apply_migrations(&mut conn)?;

        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|_| AppError::StorageError("Storage mutex poisoned".into()))
    }

    pub fn upsert_workspace(
        &self,
        canonical_path: &str,
        name: &str,
    ) -> Result<WorkspaceRecord, AppError> {
        if canonical_path.is_empty() || canonical_path.contains('\0') {
            return Err(AppError::InvalidPath(
                "Workspace canonical path cannot be empty or contain NUL".into(),
            ));
        }

        let now = now_ms();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;

        let existing: Option<(String, bool)> = tx
            .query_row(
                "SELECT id, pinned FROM workspaces WHERE canonical_path = ?1",
                params![canonical_path],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)? != 0)),
            )
            .optional()
            .map_err(map_sqlite_err)?;

        let record = match existing {
            Some((id, pinned)) => {
                tx.execute(
                    "UPDATE workspaces SET name = ?1, last_opened_ms = ?2 WHERE id = ?3",
                    params![name, now as i64, id],
                )
                .map_err(map_sqlite_err)?;
                WorkspaceRecord {
                    id,
                    canonical_path: canonical_path.to_string(),
                    name: name.to_string(),
                    pinned,
                    last_opened_ms: now,
                }
            }
            None => {
                let id = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO workspaces (id, canonical_path, name, pinned, last_opened_ms)
                     VALUES (?1, ?2, ?3, 0, ?4)",
                    params![id, canonical_path, name, now as i64],
                )
                .map_err(map_sqlite_err)?;
                WorkspaceRecord {
                    id,
                    canonical_path: canonical_path.to_string(),
                    name: name.to_string(),
                    pinned: false,
                    last_opened_ms: now,
                }
            }
        };

        tx.commit().map_err(map_sqlite_err)?;
        Ok(record)
    }

    pub fn list_workspaces(&self) -> Result<Vec<WorkspaceRecord>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, canonical_path, name, pinned, last_opened_ms
                 FROM workspaces
                 ORDER BY pinned DESC, last_opened_ms DESC, name ASC",
            )
            .map_err(map_sqlite_err)?;

        let rows = stmt
            .query_map([], row_to_workspace)
            .map_err(map_sqlite_err)?;

        let mut list = Vec::new();
        for row in rows {
            list.push(row.map_err(map_sqlite_err)?);
        }
        Ok(list)
    }

    pub fn set_workspace_pinned(
        &self,
        workspace_id: &str,
        pinned: bool,
    ) -> Result<WorkspaceRecord, AppError> {
        let conn = self.lock_conn()?;
        let updated = conn
            .execute(
                "UPDATE workspaces SET pinned = ?1 WHERE id = ?2",
                params![i64::from(pinned), workspace_id],
            )
            .map_err(map_sqlite_err)?;

        if updated == 0 {
            return Err(AppError::NotFound(format!("Workspace {workspace_id}")));
        }

        conn.query_row(
            "SELECT id, canonical_path, name, pinned, last_opened_ms
             FROM workspaces WHERE id = ?1",
            params![workspace_id],
            row_to_workspace,
        )
        .map_err(map_sqlite_err)
    }

    pub fn remove_workspace(&self, workspace_id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM workspaces WHERE id = ?1",
            params![workspace_id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn load_workspace_session(
        &self,
        canonical_path: &str,
    ) -> Result<Option<WorkspaceSessionState>, AppError> {
        let conn = self.lock_conn()?;
        let workspace = conn
            .query_row(
                "SELECT id, canonical_path, name, pinned, last_opened_ms
                 FROM workspaces WHERE canonical_path = ?1",
                params![canonical_path],
                row_to_workspace,
            )
            .optional()
            .map_err(map_sqlite_err)?;

        let Some(workspace) = workspace else {
            return Ok(None);
        };

        let mut tab_stmt = conn
            .prepare(
                "SELECT relative_path, tab_order, cursor_line, cursor_col, is_active
                 FROM editor_tabs
                 WHERE workspace_id = ?1
                 ORDER BY tab_order ASC, relative_path ASC",
            )
            .map_err(map_sqlite_err)?;

        let tab_rows = tab_stmt
            .query_map(params![&workspace.id], |row| {
                Ok(PersistedTab {
                    relative_path: row.get(0)?,
                    tab_order: row.get(1)?,
                    cursor_line: row.get::<_, i64>(2)?.max(1) as u32,
                    cursor_col: row.get::<_, i64>(3)?.max(1) as u32,
                    is_active: row.get::<_, i64>(4)? != 0,
                })
            })
            .map_err(map_sqlite_err)?;

        let mut tabs = Vec::new();
        for tab in tab_rows {
            tabs.push(tab.map_err(map_sqlite_err)?);
        }

        let mut buf_stmt = conn
            .prepare(
                "SELECT relative_path, content, base_modified_ms, updated_at_ms
                 FROM dirty_buffers
                 WHERE workspace_id = ?1
                 ORDER BY updated_at_ms DESC",
            )
            .map_err(map_sqlite_err)?;

        let buf_rows = buf_stmt
            .query_map(params![&workspace.id], |row| {
                Ok(DirtyBufferRecord {
                    relative_path: row.get(0)?,
                    content: row.get(1)?,
                    base_modified_ms: row.get::<_, Option<i64>>(2)?.map(|v| v.max(0) as u64),
                    updated_at_ms: row.get::<_, i64>(3)?.max(0) as u64,
                })
            })
            .map_err(map_sqlite_err)?;

        let mut dirty_buffers = Vec::new();
        for buf in buf_rows {
            dirty_buffers.push(buf.map_err(map_sqlite_err)?);
        }

        Ok(Some(WorkspaceSessionState {
            workspace,
            tabs,
            dirty_buffers,
        }))
    }

    pub fn save_open_tabs(
        &self,
        workspace_id: &str,
        tabs: &[PersistedTab],
    ) -> Result<(), AppError> {
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;

        tx.execute(
            "DELETE FROM editor_tabs WHERE workspace_id = ?1",
            params![workspace_id],
        )
        .map_err(map_sqlite_err)?;

        {
            let mut stmt = tx
                .prepare(
                    "INSERT INTO editor_tabs
                     (workspace_id, relative_path, tab_order, cursor_line, cursor_col, is_active)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )
                .map_err(map_sqlite_err)?;

            for tab in tabs {
                if tab.relative_path.is_empty() || tab.relative_path.contains('\0') {
                    return Err(AppError::InvalidPath(
                        "Tab relative path cannot be empty or contain NUL".into(),
                    ));
                }
                stmt.execute(params![
                    workspace_id,
                    &tab.relative_path,
                    tab.tab_order,
                    i64::from(tab.cursor_line.max(1)),
                    i64::from(tab.cursor_col.max(1)),
                    i64::from(tab.is_active),
                ])
                .map_err(map_sqlite_err)?;
            }
        }

        tx.commit().map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn upsert_dirty_buffer(
        &self,
        workspace_id: &str,
        relative_path: &str,
        content: &str,
        base_modified_ms: Option<u64>,
    ) -> Result<(), AppError> {
        if relative_path.is_empty() || relative_path.contains('\0') {
            return Err(AppError::InvalidPath(
                "Dirty buffer relative path cannot be empty or contain NUL".into(),
            ));
        }

        let actual_bytes = content.len() as u64;
        if actual_bytes > MAX_FILE_BYTES {
            return Err(AppError::FileTooLarge {
                max_bytes: MAX_FILE_BYTES,
                actual_bytes,
            });
        }

        let now = now_ms();
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO dirty_buffers (workspace_id, relative_path, content, base_modified_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(workspace_id, relative_path) DO UPDATE SET
               content = excluded.content,
               base_modified_ms = excluded.base_modified_ms,
               updated_at_ms = excluded.updated_at_ms",
            params![
                workspace_id,
                relative_path,
                content,
                base_modified_ms.map(|v| v as i64),
                now as i64,
            ],
        )
        .map_err(map_sqlite_err)?;

        Ok(())
    }

    pub fn delete_dirty_buffer(
        &self,
        workspace_id: &str,
        relative_path: &str,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM dirty_buffers WHERE workspace_id = ?1 AND relative_path = ?2",
            params![workspace_id, relative_path],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn get_settings(&self) -> Result<AppSettings, AppError> {
        let conn = self.lock_conn()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value_json FROM app_settings WHERE key = ?1",
                params![DEFAULT_SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()
            .map_err(map_sqlite_err)?;

        match raw {
            Some(json) => {
                let parsed: AppSettings = serde_json::from_str(&json).map_err(|e| {
                    AppError::StorageError(format!("Failed parsing settings JSON: {e}"))
                })?;
                Ok(parsed.sanitized())
            }
            None => Ok(AppSettings::default()),
        }
    }

    pub fn update_settings(&self, settings: &AppSettings) -> Result<AppSettings, AppError> {
        let clean = settings.sanitized();
        let json = serde_json::to_string(&clean).map_err(|e| {
            AppError::StorageError(format!("Failed serializing settings JSON: {e}"))
        })?;
        let now = now_ms();

        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO app_settings (key, value_json, updated_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
               value_json = excluded.value_json,
               updated_at_ms = excluded.updated_at_ms",
            params![DEFAULT_SETTINGS_KEY, json, now as i64],
        )
        .map_err(map_sqlite_err)?;

        Ok(clean)
    }
}

fn apply_migrations(conn: &mut Connection) -> Result<(), AppError> {
    let tx = conn.transaction().map_err(map_sqlite_err)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at INTEGER NOT NULL
        );",
    )
    .map_err(map_sqlite_err)?;

    let has_v1: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v1.is_none() {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspaces (
                id TEXT PRIMARY KEY,
                canonical_path TEXT NOT NULL UNIQUE,
                name TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0,
                last_opened_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS editor_tabs (
                workspace_id TEXT NOT NULL,
                relative_path TEXT NOT NULL,
                tab_order INTEGER NOT NULL,
                cursor_line INTEGER NOT NULL DEFAULT 1,
                cursor_col INTEGER NOT NULL DEFAULT 1,
                is_active INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (workspace_id, relative_path),
                FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS dirty_buffers (
                workspace_id TEXT NOT NULL,
                relative_path TEXT NOT NULL,
                content TEXT NOT NULL,
                base_modified_ms INTEGER,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (workspace_id, relative_path),
                FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (1, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    tx.commit().map_err(map_sqlite_err)?;
    Ok(())
}

fn row_to_workspace(row: &rusqlite::Row<'_>) -> rusqlite::Result<WorkspaceRecord> {
    Ok(WorkspaceRecord {
        id: row.get(0)?,
        canonical_path: row.get(1)?,
        name: row.get(2)?,
        pinned: row.get::<_, i64>(3)? != 0,
        last_opened_ms: row.get::<_, i64>(4)?.max(0) as u64,
    })
}

fn map_sqlite_err(err: rusqlite::Error) -> AppError {
    AppError::StorageError(err.to_string())
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn migrations_are_idempotent_on_reopen() {
        let dir = tempdir().expect("tempdir");
        let db_path = dir.path().join("state").join("nostd.db");

        {
            let svc = StorageService::open_path(&db_path).expect("initial open");
            svc.upsert_workspace("/tmp/repo-a", "repo-a")
                .expect("upsert repo-a");
        }

        let reopened = StorageService::open_path(&db_path).expect("reopen existing db");
        let workspaces = reopened.list_workspaces().expect("list workspaces");
        assert_eq!(workspaces.len(), 1);
        assert_eq!(workspaces[0].name, "repo-a");
    }

    #[test]
    fn workspace_upsert_pin_and_cascade_remove() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        let ws_a = svc
            .upsert_workspace("/tmp/project-a", "project-a")
            .expect("upsert a");
        let ws_b = svc
            .upsert_workspace("/tmp/project-b", "project-b")
            .expect("upsert b");

        svc.set_workspace_pinned(&ws_a.id, true).expect("pin a");
        svc.save_open_tabs(
            &ws_a.id,
            &[PersistedTab {
                relative_path: "README.md".into(),
                tab_order: 0,
                cursor_line: 3,
                cursor_col: 5,
                is_active: true,
            }],
        )
        .expect("save tabs");
        svc.upsert_dirty_buffer(&ws_a.id, "README.md", "unsaved draft", Some(1000))
            .expect("save dirty buffer");

        let list = svc.list_workspaces().expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, ws_a.id);
        assert!(list[0].pinned);
        assert_eq!(list[1].id, ws_b.id);

        svc.remove_workspace(&ws_a.id).expect("remove a");
        assert!(svc
            .load_workspace_session("/tmp/project-a")
            .expect("load deleted")
            .is_none());
    }

    #[test]
    fn restores_tabs_and_dirty_buffers_and_enforces_size_limit() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        let ws = svc
            .upsert_workspace("/tmp/vue-app", "vue-app")
            .expect("upsert");

        let tabs = vec![
            PersistedTab {
                relative_path: "src/App.vue".into(),
                tab_order: 0,
                cursor_line: 12,
                cursor_col: 4,
                is_active: false,
            },
            PersistedTab {
                relative_path: "src/main.ts".into(),
                tab_order: 1,
                cursor_line: 1,
                cursor_col: 1,
                is_active: true,
            },
        ];
        svc.save_open_tabs(&ws.id, &tabs).expect("save tabs");
        svc.upsert_dirty_buffer(
            &ws.id,
            "src/App.vue",
            "<template>draft</template>",
            Some(55),
        )
        .expect("dirty buffer");

        let session = svc
            .load_workspace_session("/tmp/vue-app")
            .expect("load")
            .expect("exists");
        assert_eq!(session.tabs, tabs);
        assert_eq!(session.dirty_buffers.len(), 1);
        assert_eq!(session.dirty_buffers[0].relative_path, "src/App.vue");
        assert_eq!(
            session.dirty_buffers[0].content,
            "<template>draft</template>"
        );
        assert_eq!(session.dirty_buffers[0].base_modified_ms, Some(55));

        svc.delete_dirty_buffer(&ws.id, "src/App.vue")
            .expect("delete dirty buffer");
        let after_delete = svc
            .load_workspace_session("/tmp/vue-app")
            .expect("load")
            .expect("exists");
        assert!(after_delete.dirty_buffers.is_empty());

        let too_large = "x".repeat((MAX_FILE_BYTES as usize) + 1);
        let err = svc
            .upsert_dirty_buffer(&ws.id, "big.txt", &too_large, None)
            .expect_err("oversized dirty buffer rejected");
        assert_eq!(err.code(), "FILE_TOO_LARGE");
    }

    #[test]
    fn settings_round_trip_and_clamp_values() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        assert_eq!(svc.get_settings().expect("default"), AppSettings::default());

        let saved = svc
            .update_settings(&AppSettings {
                theme: "light".into(),
                editor_font_size: 40,
                terminal_font_size: 4,
                show_terminal: false,
                sidebar_panel: "unknown-panel".into(),
                last_workspace_path: Some("  /tmp/my-repo  ".into()),
            })
            .expect("update settings");

        assert_eq!(saved.theme, "light");
        assert_eq!(saved.editor_font_size, 24);
        assert_eq!(saved.terminal_font_size, 10);
        assert!(!saved.show_terminal);
        assert_eq!(saved.sidebar_panel, "explorer");
        assert_eq!(saved.last_workspace_path.as_deref(), Some("/tmp/my-repo"));
        assert_eq!(svc.get_settings().expect("get persisted"), saved);
    }
}
