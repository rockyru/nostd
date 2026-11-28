//! `context.db`: the opt-in context index (ADR 0003 §6, CE §10).
//!
//! A separate SQLite file with its own connection, never the `nostd.db`
//! mutex. Rows are keyed by `(workspace_id, repo_id)`, so the same
//! repository registered in two workspaces gets two isolated roots.
//!
//! FTS choice: `context_chunks_fts` is a **contentless** FTS5 table
//! (`content=''`, `contentless_delete=1`) whose rowid is
//! `context_chunks.id`. Source text is stored once, in `context_chunks.body`;
//! triggers keep the FTS index in step with inserts and deletes (including
//! cascades). FTS `snippet()` is unavailable on contentless tables, so
//! snippets are cut in Rust from `body`. Paths are immutable per file row
//! (a rename is delete + add), so no update trigger is needed.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{params, params_from_iter, Connection, OptionalExtension};

use crate::context::chunk::Chunk;
use crate::error::AppError;

pub const SCHEMA_VERSION: i64 = 3;
/// Package metadata rows kept per workspace (oldest are pruned).
pub const PACKAGE_RETENTION: usize = 200;

/// Index state of one root.
pub mod status {
    pub const NOT_INDEXED: &str = "not_indexed";
    pub const INDEXING: &str = "indexing";
    pub const READY: &str = "ready";
    pub const STALE: &str = "stale";
    pub const FAILED: &str = "failed";
    pub const CANCELED: &str = "canceled";
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootRow {
    pub id: i64,
    pub workspace_id: String,
    pub repo_id: String,
    pub canonical_root: String,
    pub generation: i64,
    pub head_oid: Option<String>,
    pub enabled: bool,
    pub last_scan_ms: Option<i64>,
    pub status: String,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub size: i64,
    pub mtime_ms: i64,
    pub content_hash: String,
}

#[derive(Debug, Clone)]
pub enum FileOp {
    /// New or changed content: replaces the file's chunks.
    Upsert {
        rel: String,
        content_hash: String,
        size: i64,
        mtime_ms: i64,
        language: Option<&'static str>,
        chunks: Vec<Chunk>,
    },
    /// Same content hash, new mtime/size.
    Touch {
        rel: String,
        size: i64,
        mtime_ms: i64,
    },
    Delete {
        rel: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchRow {
    pub repo_id: String,
    pub relative_path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub body: String,
    pub score: f64,
}

/// One indexed chunk of a file (SC-08 retrieval).
#[derive(Debug, Clone, PartialEq)]
pub struct IndexedChunk {
    pub repo_id: String,
    pub relative_path: String,
    pub start_line: i64,
    pub end_line: i64,
    pub content_hash: String,
    pub body: String,
    /// bm25 for lexical hits, 0 otherwise.
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRow {
    pub id: String,
    pub workspace_id: String,
    pub task_id: Option<String>,
    pub purpose: String,
    pub strategy: String,
    pub digest: String,
    pub manifest_json: String,
    pub created_at: i64,
}

pub struct ContextDb {
    conn: Mutex<Connection>,
}

pub(crate) fn db_err(e: rusqlite::Error) -> AppError {
    AppError::StorageError(format!("context index: {e}"))
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const ROOT_COLS: &str =
    "id, workspace_id, repo_id, canonical_root, generation, head_oid, enabled, \
                         last_scan_ms, status, message";

fn root_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<RootRow> {
    Ok(RootRow {
        id: r.get(0)?,
        workspace_id: r.get(1)?,
        repo_id: r.get(2)?,
        canonical_root: r.get(3)?,
        generation: r.get(4)?,
        head_oid: r.get(5)?,
        enabled: r.get::<_, i64>(6)? != 0,
        last_scan_ms: r.get(7)?,
        status: r.get(8)?,
        message: r.get(9)?,
    })
}

impl ContextDb {
    pub fn open_path(path: &Path) -> Result<Self, AppError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        #[cfg(unix)]
        {
            // The index holds source text: owner-only access (CE §10).
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        }
        let db = Self::init(conn)?;
        #[cfg(unix)]
        {
            // WAL and shared-memory files hold the same data.
            use std::os::unix::fs::PermissionsExt;
            for suffix in ["-wal", "-shm"] {
                let mut side = path.as_os_str().to_owned();
                side.push(suffix);
                let _ = std::fs::set_permissions(&side, std::fs::Permissions::from_mode(0o600));
            }
        }
        Ok(db)
    }

    /// Opens an existing `context.db` read-only (context CLI, SC-15): no
    /// migration and no status rewrite; the schema must match this build.
    /// The CLI never writes the index.
    pub fn open_read_only(path: &Path) -> Result<Self, AppError> {
        use rusqlite::OpenFlags;
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db_err)?;
        conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;")
            .map_err(db_err)?;
        let version: Option<i64> = conn
            .query_row("SELECT MAX(version) FROM schema_version", [], |r| r.get(0))
            .map_err(db_err)?;
        if version != Some(SCHEMA_VERSION) {
            return Err(AppError::StorageError(format!(
                "context.db schema {} does not match this build ({SCHEMA_VERSION})",
                version
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| "none".into())
            )));
        }
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open_in_memory() -> Result<Self, AppError> {
        Self::init(Connection::open_in_memory().map_err(db_err)?)
    }

    fn init(mut conn: Connection) -> Result<Self, AppError> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(db_err)?;
        migrate(&mut conn)?;
        // A previous session's results can no longer be trusted to be current
        // (no watcher ran while the app was closed); an interrupted scan is
        // reported as canceled.
        conn.execute_batch(
            "UPDATE context_roots SET status = 'stale' WHERE status = 'ready';
             UPDATE context_roots SET status = 'canceled' WHERE status = 'indexing';",
        )
        .map_err(db_err)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub(crate) fn lock(&self) -> Result<MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|_| AppError::StorageError("context index connection poisoned".into()))
    }

    pub fn root(&self, workspace_id: &str, repo_id: &str) -> Result<Option<RootRow>, AppError> {
        let conn = self.lock()?;
        conn.query_row(
            &format!(
                "SELECT {ROOT_COLS} FROM context_roots WHERE workspace_id = ?1 AND repo_id = ?2"
            ),
            params![workspace_id, repo_id],
            root_from_row,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn root_by_id(&self, root_id: i64) -> Result<Option<RootRow>, AppError> {
        let conn = self.lock()?;
        conn.query_row(
            &format!("SELECT {ROOT_COLS} FROM context_roots WHERE id = ?1"),
            params![root_id],
            root_from_row,
        )
        .optional()
        .map_err(db_err)
    }

    pub fn roots_for_workspace(&self, workspace_id: &str) -> Result<Vec<RootRow>, AppError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ROOT_COLS} FROM context_roots WHERE workspace_id = ?1 ORDER BY id"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![workspace_id], root_from_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn all_roots(&self) -> Result<Vec<RootRow>, AppError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {ROOT_COLS} FROM context_roots ORDER BY id"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], root_from_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Creates the root if needed. If the repository's canonical folder
    /// changed since it was indexed, the old rows are dropped (they describe
    /// another folder).
    pub fn ensure_root(
        &self,
        workspace_id: &str,
        repo_id: &str,
        canonical_root: &str,
    ) -> Result<RootRow, AppError> {
        {
            let mut conn = self.lock()?;
            let tx = conn.transaction().map_err(db_err)?;
            let existing: Option<(i64, String)> = tx
                .query_row(
                    "SELECT id, canonical_root FROM context_roots
                     WHERE workspace_id = ?1 AND repo_id = ?2",
                    params![workspace_id, repo_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()
                .map_err(db_err)?;
            match existing {
                None => {
                    tx.execute(
                        "INSERT INTO context_roots (workspace_id, repo_id, canonical_root, status)
                         VALUES (?1, ?2, ?3, 'not_indexed')",
                        params![workspace_id, repo_id, canonical_root],
                    )
                    .map_err(db_err)?;
                }
                Some((id, old)) if old != canonical_root => {
                    tx.execute("DELETE FROM context_files WHERE root_id = ?1", params![id])
                        .map_err(db_err)?;
                    tx.execute(
                        "UPDATE context_roots SET canonical_root = ?2, generation = 0,
                         head_oid = NULL, last_scan_ms = NULL, status = 'not_indexed',
                         message = NULL WHERE id = ?1",
                        params![id, canonical_root],
                    )
                    .map_err(db_err)?;
                }
                Some(_) => {}
            }
            tx.commit().map_err(db_err)?;
        }
        self.root(workspace_id, repo_id)?
            .ok_or_else(|| AppError::StorageError("context root vanished".into()))
    }

    pub fn set_enabled(&self, root_id: i64, enabled: bool) -> Result<(), AppError> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE context_roots SET enabled = ?2 WHERE id = ?1",
            params![root_id, enabled as i64],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn set_status(
        &self,
        root_id: i64,
        status: &str,
        message: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE context_roots SET status = ?2, message = ?3 WHERE id = ?1",
            params![root_id, status, message],
        )
        .map_err(db_err)?;
        Ok(())
    }

    /// Commits a completed full scan: new generation, head and status.
    pub fn finish_scan(
        &self,
        root_id: i64,
        head_oid: Option<&str>,
        message: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.lock()?;
        conn.execute(
            "UPDATE context_roots SET generation = generation + 1, head_oid = ?2,
             last_scan_ms = ?3, status = 'ready', message = ?4 WHERE id = ?1",
            params![root_id, head_oid, now_ms(), message],
        )
        .map_err(db_err)?;
        Ok(())
    }

    pub fn counts(&self, root_id: i64) -> Result<(i64, i64), AppError> {
        let conn = self.lock()?;
        let files: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM context_files WHERE root_id = ?1",
                params![root_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        let chunks: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM context_chunks c JOIN context_files f ON f.id = c.file_id
                 WHERE f.root_id = ?1",
                params![root_id],
                |r| r.get(0),
            )
            .map_err(db_err)?;
        Ok((files, chunks))
    }

    pub fn file_index(&self, root_id: i64) -> Result<HashMap<String, FileRow>, AppError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT relative_path, size, mtime_ms, content_hash FROM context_files
                 WHERE root_id = ?1",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![root_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    FileRow {
                        size: r.get(1)?,
                        mtime_ms: r.get(2)?,
                        content_hash: r.get(3)?,
                    },
                ))
            })
            .map_err(db_err)?
            .collect::<Result<HashMap<_, _>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn file(&self, root_id: i64, rel: &str) -> Result<Option<FileRow>, AppError> {
        let conn = self.lock()?;
        conn.query_row(
            "SELECT size, mtime_ms, content_hash FROM context_files
             WHERE root_id = ?1 AND relative_path = ?2",
            params![root_id, rel],
            |r| {
                Ok(FileRow {
                    size: r.get(0)?,
                    mtime_ms: r.get(1)?,
                    content_hash: r.get(2)?,
                })
            },
        )
        .optional()
        .map_err(db_err)
    }

    /// Indexed paths strictly under the directory `dir` (bounded).
    pub fn files_under(&self, root_id: i64, dir: &str) -> Result<Vec<String>, AppError> {
        let lower = format!("{dir}/");
        // '0' is the byte after '/', so this is the `dir/` prefix range.
        let upper = format!("{dir}0");
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT relative_path FROM context_files WHERE root_id = ?1
                 AND relative_path >= ?2 AND relative_path < ?3
                 ORDER BY relative_path LIMIT 100000",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![root_id, lower, upper], |r| r.get(0))
            .map_err(db_err)?
            .collect::<Result<Vec<String>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Applies one batch in a single transaction: readers see either the
    /// previous or the new state of every file in it, never a mix.
    pub fn apply_batch(&self, root_id: i64, ops: &[FileOp]) -> Result<(), AppError> {
        if ops.is_empty() {
            return Ok(());
        }
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(db_err)?;
        let now = now_ms();
        for op in ops {
            match op {
                FileOp::Delete { rel } => {
                    tx.execute(
                        "DELETE FROM context_files WHERE root_id = ?1 AND relative_path = ?2",
                        params![root_id, rel],
                    )
                    .map_err(db_err)?;
                }
                FileOp::Touch {
                    rel,
                    size,
                    mtime_ms,
                } => {
                    tx.execute(
                        "UPDATE context_files SET size = ?3, mtime_ms = ?4
                         WHERE root_id = ?1 AND relative_path = ?2",
                        params![root_id, rel, size, mtime_ms],
                    )
                    .map_err(db_err)?;
                }
                FileOp::Upsert {
                    rel,
                    content_hash,
                    size,
                    mtime_ms,
                    language,
                    chunks,
                } => {
                    tx.execute(
                        "DELETE FROM context_files WHERE root_id = ?1 AND relative_path = ?2",
                        params![root_id, rel],
                    )
                    .map_err(db_err)?;
                    tx.execute(
                        "INSERT INTO context_files
                         (root_id, relative_path, content_hash, size, language, mtime_ms, indexed_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                        params![root_id, rel, content_hash, size, language, mtime_ms, now],
                    )
                    .map_err(db_err)?;
                    let file_id = tx.last_insert_rowid();
                    let mut stmt = tx
                        .prepare_cached(
                            "INSERT INTO context_chunks
                             (file_id, start_line, end_line, content_hash, body)
                             VALUES (?1, ?2, ?3, ?4, ?5)",
                        )
                        .map_err(db_err)?;
                    for c in chunks {
                        stmt.execute(params![
                            file_id,
                            c.start_line,
                            c.end_line,
                            super::sha256_hex(c.body.as_bytes()),
                            c.body
                        ])
                        .map_err(db_err)?;
                    }
                }
            }
        }
        tx.commit().map_err(db_err)
    }

    /// Deletes a root's files and chunks but keeps the root (and its opt-in).
    pub fn clear_root(&self, root_id: i64) -> Result<(), AppError> {
        {
            let mut conn = self.lock()?;
            let tx = conn.transaction().map_err(db_err)?;
            tx.execute(
                "DELETE FROM context_files WHERE root_id = ?1",
                params![root_id],
            )
            .map_err(db_err)?;
            tx.execute(
                "UPDATE context_roots SET generation = 0, head_oid = NULL, last_scan_ms = NULL,
                 status = 'not_indexed', message = NULL WHERE id = ?1",
                params![root_id],
            )
            .map_err(db_err)?;
            tx.commit().map_err(db_err)?;
        }
        self.checkpoint()
    }

    /// Deletes roots (and, by cascade, their files and chunks).
    pub fn delete_roots(&self, root_ids: &[i64]) -> Result<(), AppError> {
        if root_ids.is_empty() {
            return Ok(());
        }
        {
            let mut conn = self.lock()?;
            let tx = conn.transaction().map_err(db_err)?;
            for id in root_ids {
                tx.execute("DELETE FROM context_roots WHERE id = ?1", params![id])
                    .map_err(db_err)?;
            }
            tx.commit().map_err(db_err)?;
        }
        self.checkpoint()
    }

    /// Moves WAL content into the main file and truncates the WAL, so
    /// deleted rows do not linger there. Not a secure erasure (SSDs, backups).
    pub fn checkpoint(&self) -> Result<(), AppError> {
        let conn = self.lock()?;
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .map_err(db_err)
    }

    /// BM25 search restricted to `root_ids`, which must belong to
    /// `workspace_id` (checked again in SQL).
    pub fn search(
        &self,
        workspace_id: &str,
        root_ids: &[i64],
        fts_query: &str,
        limit: usize,
    ) -> Result<Vec<SearchRow>, AppError> {
        if root_ids.is_empty() || fts_query.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (0..root_ids.len())
            .map(|i| format!("?{}", i + 4))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT r.repo_id, f.relative_path, c.start_line, c.end_line, c.body,
                    bm25(context_chunks_fts, 1.0, 2.0) AS score
             FROM context_chunks_fts
             JOIN context_chunks c ON c.id = context_chunks_fts.rowid
             JOIN context_files f ON f.id = c.file_id
             JOIN context_roots r ON r.id = f.root_id
             WHERE context_chunks_fts MATCH ?1 AND r.workspace_id = ?2 AND r.enabled = 1
               AND r.id IN ({placeholders})
             ORDER BY score ASC, r.repo_id ASC, f.relative_path ASC, c.start_line ASC
             LIMIT ?3"
        );
        let mut values: Vec<rusqlite::types::Value> = vec![
            fts_query.to_string().into(),
            workspace_id.to_string().into(),
            (limit as i64).into(),
        ];
        values.extend(root_ids.iter().map(|id| (*id).into()));
        let conn = self.lock()?;
        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map(params_from_iter(values), |r| {
                Ok(SearchRow {
                    repo_id: r.get(0)?,
                    relative_path: r.get(1)?,
                    start_line: r.get(2)?,
                    end_line: r.get(3)?,
                    body: r.get(4)?,
                    score: r.get(5)?,
                })
            })
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// BM25 search like [`Self::search`], with chunk hashes (SC-08).
    pub fn search_chunks(
        &self,
        workspace_id: &str,
        root_ids: &[i64],
        fts_query: &str,
        limit: usize,
    ) -> Result<Vec<IndexedChunk>, AppError> {
        if root_ids.is_empty() || fts_query.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = (0..root_ids.len())
            .map(|i| format!("?{}", i + 4))
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT r.repo_id, f.relative_path, c.start_line, c.end_line, c.content_hash, c.body,
                    bm25(context_chunks_fts, 1.0, 2.0) AS score
             FROM context_chunks_fts
             JOIN context_chunks c ON c.id = context_chunks_fts.rowid
             JOIN context_files f ON f.id = c.file_id
             JOIN context_roots r ON r.id = f.root_id
             WHERE context_chunks_fts MATCH ?1 AND r.workspace_id = ?2 AND r.enabled = 1
               AND r.id IN ({placeholders})
             ORDER BY score ASC, r.repo_id ASC, f.relative_path ASC, c.start_line ASC
             LIMIT ?3"
        );
        let mut values: Vec<rusqlite::types::Value> = vec![
            fts_query.to_string().into(),
            workspace_id.to_string().into(),
            (limit as i64).into(),
        ];
        values.extend(root_ids.iter().map(|id| (*id).into()));
        let conn = self.lock()?;
        let mut stmt = conn.prepare(&sql).map_err(db_err)?;
        let rows = stmt
            .query_map(params_from_iter(values), chunk_from_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Chunks of one indexed file in line order (bounded).
    pub fn chunks_for_file(
        &self,
        root_id: i64,
        rel: &str,
        limit: usize,
    ) -> Result<Vec<IndexedChunk>, AppError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT r.repo_id, f.relative_path, c.start_line, c.end_line, c.content_hash,
                        c.body, 0.0
                 FROM context_chunks c
                 JOIN context_files f ON f.id = c.file_id
                 JOIN context_roots r ON r.id = f.root_id
                 WHERE f.root_id = ?1 AND f.relative_path = ?2
                 ORDER BY c.start_line ASC LIMIT ?3",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![root_id, rel, limit as i64], chunk_from_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Indexed paths containing `needle` (case-insensitive, literal), in
    /// path order, bounded.
    pub fn paths_matching(
        &self,
        root_id: i64,
        needle: &str,
        limit: usize,
    ) -> Result<Vec<String>, AppError> {
        let escaped = needle
            .to_lowercase()
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(
                "SELECT relative_path FROM context_files
                 WHERE root_id = ?1 AND lower(relative_path) LIKE ?2 ESCAPE '\\'
                 ORDER BY length(relative_path) ASC, relative_path ASC LIMIT ?3",
            )
            .map_err(db_err)?;
        let rows = stmt
            .query_map(
                params![root_id, format!("%{escaped}%"), limit as i64],
                |r| r.get(0),
            )
            .map_err(db_err)?
            .collect::<Result<Vec<String>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    /// Stores a package's metadata and prunes the workspace's oldest rows
    /// beyond [`PACKAGE_RETENTION`].
    pub fn insert_package(&self, row: &PackageRow) -> Result<(), AppError> {
        let mut conn = self.lock()?;
        let tx = conn.transaction().map_err(db_err)?;
        tx.execute(
            "INSERT INTO context_packages
             (id, workspace_id, task_id, purpose, strategy, digest, manifest_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                row.id,
                row.workspace_id,
                row.task_id,
                row.purpose,
                row.strategy,
                row.digest,
                row.manifest_json,
                row.created_at
            ],
        )
        .map_err(db_err)?;
        tx.execute(
            "DELETE FROM context_packages WHERE workspace_id = ?1 AND rowid NOT IN (
                SELECT rowid FROM context_packages WHERE workspace_id = ?1
                ORDER BY created_at DESC, rowid DESC LIMIT ?2)",
            params![row.workspace_id, PACKAGE_RETENTION as i64],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)
    }

    pub fn package(&self, id: &str) -> Result<Option<PackageRow>, AppError> {
        let conn = self.lock()?;
        conn.query_row(
            &format!("SELECT {PACKAGE_COLS} FROM context_packages WHERE id = ?1"),
            params![id],
            package_from_row,
        )
        .optional()
        .map_err(db_err)
    }

    /// Newest first, bounded.
    pub fn packages_for_workspace(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<PackageRow>, AppError> {
        let conn = self.lock()?;
        let mut stmt = conn
            .prepare(&format!(
                "SELECT {PACKAGE_COLS} FROM context_packages WHERE workspace_id = ?1
                 ORDER BY created_at DESC, rowid DESC LIMIT ?2"
            ))
            .map_err(db_err)?;
        let rows = stmt
            .query_map(params![workspace_id, limit as i64], package_from_row)
            .map_err(db_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(db_err)?;
        Ok(rows)
    }

    pub fn delete_packages_for_workspace(&self, workspace_id: &str) -> Result<(), AppError> {
        let conn = self.lock()?;
        conn.execute(
            "DELETE FROM context_packages WHERE workspace_id = ?1",
            params![workspace_id],
        )
        .map_err(db_err)?;
        Ok(())
    }
}

const PACKAGE_COLS: &str =
    "id, workspace_id, task_id, purpose, strategy, digest, manifest_json, created_at";

fn package_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<PackageRow> {
    Ok(PackageRow {
        id: r.get(0)?,
        workspace_id: r.get(1)?,
        task_id: r.get(2)?,
        purpose: r.get(3)?,
        strategy: r.get(4)?,
        digest: r.get(5)?,
        manifest_json: r.get(6)?,
        created_at: r.get(7)?,
    })
}

fn chunk_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<IndexedChunk> {
    Ok(IndexedChunk {
        repo_id: r.get(0)?,
        relative_path: r.get(1)?,
        start_line: r.get(2)?,
        end_line: r.get(3)?,
        content_hash: r.get(4)?,
        body: r.get(5)?,
        score: r.get(6)?,
    })
}

fn migrate(conn: &mut Connection) -> Result<(), AppError> {
    let tx = conn.transaction().map_err(db_err)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);")
        .map_err(db_err)?;
    let current: Option<i64> = tx
        .query_row("SELECT MAX(version) FROM schema_version", [], |r| r.get(0))
        .map_err(db_err)?;
    let current = current.unwrap_or(0);
    if current > SCHEMA_VERSION {
        return Err(AppError::StorageError(format!(
            "context.db schema {current} is newer than this build ({SCHEMA_VERSION})"
        )));
    }
    if current < 1 {
        tx.execute_batch(
            "CREATE TABLE context_roots (
                id INTEGER PRIMARY KEY,
                workspace_id TEXT NOT NULL,
                repo_id TEXT NOT NULL,
                canonical_root TEXT NOT NULL,
                generation INTEGER NOT NULL DEFAULT 0,
                head_oid TEXT,
                enabled INTEGER NOT NULL DEFAULT 0,
                last_scan_ms INTEGER,
                status TEXT NOT NULL DEFAULT 'not_indexed' CHECK (status IN
                    ('not_indexed', 'indexing', 'ready', 'stale', 'failed', 'canceled')),
                message TEXT,
                UNIQUE (workspace_id, repo_id)
             );
             CREATE TABLE context_files (
                id INTEGER PRIMARY KEY,
                root_id INTEGER NOT NULL REFERENCES context_roots(id) ON DELETE CASCADE,
                relative_path TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                size INTEGER NOT NULL,
                language TEXT,
                mtime_ms INTEGER NOT NULL,
                indexed_at INTEGER NOT NULL,
                UNIQUE (root_id, relative_path)
             );
             CREATE TABLE context_chunks (
                id INTEGER PRIMARY KEY,
                file_id INTEGER NOT NULL REFERENCES context_files(id) ON DELETE CASCADE,
                start_line INTEGER NOT NULL,
                end_line INTEGER NOT NULL,
                content_hash TEXT NOT NULL,
                body TEXT NOT NULL
             );
             CREATE INDEX idx_context_chunks_file ON context_chunks(file_id);
             CREATE VIRTUAL TABLE context_chunks_fts USING fts5(
                body, path, content = '', contentless_delete = 1
             );
             CREATE TRIGGER context_chunks_ai AFTER INSERT ON context_chunks BEGIN
                INSERT INTO context_chunks_fts (rowid, body, path)
                SELECT new.id, new.body, f.relative_path FROM context_files f
                WHERE f.id = new.file_id;
             END;
             CREATE TRIGGER context_chunks_ad AFTER DELETE ON context_chunks BEGIN
                DELETE FROM context_chunks_fts WHERE rowid = old.id;
             END;
             INSERT INTO schema_version (version) VALUES (1);",
        )
        .map_err(db_err)?;
    }
    if current < 2 {
        // SC-08: package metadata only (never source bodies), bounded per
        // workspace by `PACKAGE_RETENTION`.
        tx.execute_batch(
            "CREATE TABLE context_packages (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL,
                task_id TEXT,
                purpose TEXT NOT NULL,
                strategy TEXT NOT NULL,
                digest TEXT NOT NULL,
                manifest_json TEXT NOT NULL,
                created_at INTEGER NOT NULL
             );
             CREATE INDEX idx_context_packages_ws
                ON context_packages(workspace_id, created_at DESC);
             INSERT INTO schema_version (version) VALUES (2);",
        )
        .map_err(db_err)?;
    }
    if current < 3 {
        // SC-14 / CE-07: approved engineering memory and checkpoints.
        // Bodies are redacted and bounded; source refs are relative.
        tx.execute_batch(
            "CREATE TABLE context_memory (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL,
                repo_id TEXT,
                kind TEXT NOT NULL CHECK (kind IN
                    ('decision', 'convention', 'fact', 'blocker', 'checkpoint', 'review_finding')),
                body TEXT NOT NULL CHECK (length(CAST(body AS BLOB)) <= 4096),
                source_refs TEXT NOT NULL DEFAULT '{}',
                origin TEXT NOT NULL CHECK (origin IN ('user', 'agent_proposal', 'review', 'task')),
                status TEXT NOT NULL CHECK (status IN
                    ('pending', 'approved', 'rejected', 'stale', 'superseded')),
                status_reason TEXT,
                supersedes_id TEXT REFERENCES context_memory(id) ON DELETE SET NULL,
                created_ms INTEGER NOT NULL,
                updated_ms INTEGER NOT NULL,
                expires_ms INTEGER
             );
             CREATE INDEX idx_context_memory_ws
                ON context_memory(workspace_id, status, updated_ms DESC);
             INSERT INTO schema_version (version) VALUES (3);",
        )
        .map_err(db_err)?;
    }
    tx.commit().map_err(db_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    /// FTS5 must be compiled into the bundled SQLite (ADR 0003 §6).
    #[test]
    fn fts5_is_available_in_bundled_sqlite() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5(body, path);
             INSERT INTO t(body, path) VALUES ('alpha beta gamma', 'a.rs'), ('beta delta', 'b.rs');",
        )
        .unwrap();
        let rows: Vec<(String, f64)> = conn
            .prepare("SELECT path, bm25(t) FROM t WHERE t MATCH 'beta' ORDER BY bm25(t)")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|(_, s)| s.is_finite()));
        // The shorter document ranks first for the shared term.
        assert_eq!(rows[0].0, "b.rs");
    }

    /// The contentless + delete variant used by the schema works too.
    #[test]
    fn contentless_fts5_with_delete_works() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5(body, path, content='', contentless_delete=1);
             INSERT INTO t(rowid, body, path) VALUES (7, 'needle here', 'a.rs'), (8, 'hay', 'b.rs');
             DELETE FROM t WHERE rowid = 7;",
        )
        .unwrap();
        let hits: i64 = conn
            .query_row("SELECT COUNT(*) FROM t WHERE t MATCH 'needle'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(hits, 0);
        let path_hit: i64 = conn
            .query_row("SELECT rowid FROM t WHERE t MATCH 'path:b'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(path_hit, 8);
    }

    fn chunk(body: &str) -> Chunk {
        Chunk {
            start_line: 1,
            end_line: 1,
            body: body.into(),
        }
    }

    fn upsert(rel: &str, body: &str) -> FileOp {
        FileOp::Upsert {
            rel: rel.into(),
            content_hash: "h".into(),
            size: body.len() as i64,
            mtime_ms: 1,
            language: None,
            chunks: vec![chunk(body)],
        }
    }

    #[test]
    fn schema_is_versioned_and_reopen_marks_ready_roots_stale() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context.db");
        {
            let db = ContextDb::open_path(&path).unwrap();
            let r = db.ensure_root("w", "r", "/x").unwrap();
            db.finish_scan(r.id, None, None).unwrap();
            assert_eq!(db.root("w", "r").unwrap().unwrap().status, status::READY);
        }
        let db = ContextDb::open_path(&path).unwrap();
        let r = db.root("w", "r").unwrap().unwrap();
        assert_eq!(r.status, status::STALE);
        assert_eq!(r.generation, 1);
        let conn = db.lock().unwrap();
        let v: i64 = conn
            .query_row("SELECT MAX(version) FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, SCHEMA_VERSION);
    }

    /// v2 -> v3 (SC-14) adds `context_memory` and keeps existing rows.
    #[test]
    fn upgrade_from_v2_adds_memory_table() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("context.db");
        {
            let db = ContextDb::open_path(&path).unwrap();
            db.ensure_root("w", "r", "/x").unwrap();
            let conn = db.lock().unwrap();
            conn.execute_batch(
                "DROP TABLE context_memory; DELETE FROM schema_version WHERE version = 3;",
            )
            .unwrap();
        }
        let db = ContextDb::open_path(&path).unwrap();
        assert!(db.root("w", "r").unwrap().is_some());
        let conn = db.lock().unwrap();
        let v: i64 = conn
            .query_row("SELECT MAX(version) FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(v, 3);
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM context_memory", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
        // The body bound is enforced by SQL too.
        let big = "x".repeat(4097);
        assert!(conn
            .execute(
                "INSERT INTO context_memory (id, workspace_id, kind, body, origin, status,
                 created_ms, updated_ms) VALUES ('m', 'w', 'fact', ?1, 'user', 'approved', 1, 1)",
                [&big],
            )
            .is_err());
    }

    #[test]
    fn cascades_keep_fts_in_sync_and_clear_removes_rows() {
        let db = ContextDb::open_in_memory().unwrap();
        let r = db.ensure_root("w", "r", "/x").unwrap();
        db.set_enabled(r.id, true).unwrap();
        db.apply_batch(
            r.id,
            &[upsert("a.rs", "needle one"), upsert("b.rs", "needle two")],
        )
        .unwrap();
        assert_eq!(db.search("w", &[r.id], "needle", 10).unwrap().len(), 2);
        db.apply_batch(r.id, &[FileOp::Delete { rel: "a.rs".into() }])
            .unwrap();
        let hits = db.search("w", &[r.id], "needle", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].relative_path, "b.rs");
        db.clear_root(r.id).unwrap();
        assert_eq!(db.counts(r.id).unwrap(), (0, 0));
        assert!(db.search("w", &[r.id], "needle", 10).unwrap().is_empty());
        let fts_rows: i64 = db
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM context_chunks_fts", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fts_rows, 0);
        // Root and its opt-in survive a clear.
        let after = db.root("w", "r").unwrap().unwrap();
        assert!(after.enabled);
        assert_eq!(after.status, status::NOT_INDEXED);
    }

    #[test]
    fn moved_root_drops_rows_and_other_workspace_is_isolated() {
        let db = ContextDb::open_in_memory().unwrap();
        let a = db.ensure_root("A", "repo", "/x").unwrap();
        let b = db.ensure_root("B", "repo", "/y").unwrap();
        db.set_enabled(a.id, true).unwrap();
        db.set_enabled(b.id, true).unwrap();
        db.apply_batch(a.id, &[upsert("a.rs", "shared token")])
            .unwrap();
        db.apply_batch(b.id, &[upsert("b.rs", "shared token")])
            .unwrap();
        // B's root id under A's workspace id: SQL rejects it.
        assert!(db.search("A", &[b.id], "shared", 10).unwrap().is_empty());
        let a_hits = db.search("A", &[a.id], "shared", 10).unwrap();
        assert_eq!(a_hits.len(), 1);
        assert_eq!(a_hits[0].relative_path, "a.rs");
        let moved = db.ensure_root("A", "repo", "/z").unwrap();
        assert_eq!(moved.id, a.id);
        assert_eq!(db.counts(a.id).unwrap(), (0, 0));
        db.delete_roots(&[b.id]).unwrap();
        assert!(db.root("B", "repo").unwrap().is_none());
    }
}
