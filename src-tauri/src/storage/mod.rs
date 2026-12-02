use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::AppError;
use crate::ssh::metrics::{DiskMount, LinuxMetricsSnapshot};
use crate::ssh::validation::{validate_hostname, validate_port, validate_username};
use crate::workspace::dependency_graph::{dependency_order, DependencyOrder, GraphError, RepoNode};
use crate::workspace::MAX_FILE_BYTES;

mod orchestration;
pub use orchestration::{Orchestration, OrchestrationRepo, OrchestrationRepoStatus};
mod release;
pub use release::{
    release_step_unlocked, ReleasePlan, ReleaseStep, ReleaseStepInput, ReleaseStepKind,
    ReleaseStepStatus,
};
mod tasks;
pub use tasks::{
    RunState, TaskCreateInput, TaskDetail, TaskPage, TaskRepo, TaskRun, TaskRunFinishInput,
    TaskRunStartInput, TaskState, TaskSummary,
};
mod review;
pub use review::{
    ApprovalClaim, ApprovalDecision, FindingStatus, LegacyImportCounts, ReviewApprovalRow,
    ReviewFindingRow, ReviewRunRecord, ReviewTaskLink, TaskFingerprint,
};
mod specs;
pub use specs::{
    check_spec_transition, index_title, spec_manual_targets, validate_spec_title, BindingStat,
    ClarificationStatus, IndexedFile, SpecClarificationRecord, SpecIndexInput, SpecListFilter,
    SpecPage, SpecRevision, SpecSourceKind, SpecState, SpecSummary, SpecTaskRef, SpeckitBinding,
    SpeckitIndexFile, SpeckitIndexInput,
};
mod plans;
pub use plans::{
    evaluate_gates, unmet_lines, ApprovalRecord, ApprovalTargetKind, Gate, Plan, PlanState,
    SpecGateFacts, Stage, StageRun, StageState, TaskGates, WorkflowMode,
};
mod evidence;
mod links;
pub use links::{pull_slug, validate_github_url, TaskLink, TaskLinkKind};
mod remote;
pub use remote::{
    validate_public_url as remote_validate_public_url, RemoteAction, RemoteAuditEntry,
    RemoteDevice, RemoteScope, RemoteSettings,
};
mod templates;
mod traceability;
pub use evidence::{
    validate_spec_key, EvidenceInput, EvidenceKind, EvidenceResult, EvidenceRow, WaiverKind,
    WaiverRow,
};
pub use templates::{StructureEntry, WorkspaceTemplate};

const DEFAULT_SETTINGS_KEY: &str = "workbench";
const MAX_REPO_SLUG_PART_LEN: usize = 100;

/// A workspace's binding to a GitHub `owner/repo`. Stores no credentials.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryBinding {
    pub workspace_id: String,
    pub owner: String,
    pub repo: String,
    pub source: String,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentRecord {
    pub id: String,
    pub workspace_id: String,
    pub repo_slug: String,
    pub environment: String,
    pub git_ref: String,
    pub workflow_id: Option<String>,
    pub action: String,
    pub status: String,
    pub approved_by_user: bool,
    pub server_id: Option<String>,
    pub notes: Option<String>,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeploymentActionInput {
    pub repo_slug: String,
    pub environment: String,
    pub git_ref: String,
    pub workflow_id: Option<String>,
    pub action: String,
    pub status: String,
    pub approved_by_user: bool,
    pub server_id: Option<String>,
    pub notes: Option<String>,
}

/// Validates a GitHub owner or repository name segment.
pub fn validate_repo_slug_part(kind: &str, value: &str) -> Result<(), AppError> {
    let ok = !value.is_empty()
        && value.len() <= MAX_REPO_SLUG_PART_LEN
        && value != "."
        && value != ".."
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(())
    } else {
        Err(AppError::GitHubError {
            status: None,
            message: format!("invalid GitHub {kind} name"),
        })
    }
}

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
pub struct WorkspaceGroupRepo {
    pub workspace_id: String,
    pub name: String,
    pub canonical_path: String,
    pub role: Option<String>,
    pub default_branch: Option<String>,
    /// Ids of repositories in the same workspace this one depends on (W7).
    pub depends_on: Vec<String>,
}

/// Editable metadata of a repository inside a workspace.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceGroupRepoUpdate {
    pub role: Option<String>,
    pub default_branch: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

/// A named workspace: an ordered group of repositories, one of them active.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceGroup {
    pub id: String,
    pub name: String,
    pub active_repo_id: Option<String>,
    pub last_opened_ms: u64,
    pub repos: Vec<WorkspaceGroupRepo>,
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
    /// Terminal colours: "match" (follow `theme`), "dark" or "light".
    /// Defaulted so settings saved before this field still load.
    #[serde(default = "default_terminal_theme")]
    pub terminal_theme: String,
    /// Per-provider workflow & token optimization defaults.
    #[serde(default)]
    pub agent_workflow: crate::agents::workflow::AgentWorkflowConfig,
}

fn default_terminal_theme() -> String {
    "match".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerProfile {
    pub id: String,
    pub workspace_id: Option<String>,
    pub name: String,
    pub environment: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_mode: String,
    pub identity_file_path: Option<String>,
    pub default_remote_path: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InfraAuditRecord {
    pub id: String,
    pub server_id: String,
    pub category: String,
    pub action: String,
    pub target: String,
    pub environment: String,
    pub backup_path: Option<String>,
    pub approved_by_user: bool,
    pub status: String,
    pub output_summary: String,
    pub created_at_ms: u64,
}

pub struct InfraAuditInput<'a> {
    pub server_id: &'a str,
    pub category: &'a str,
    pub action: &'a str,
    pub target: &'a str,
    pub environment: &'a str,
    pub backup_path: Option<&'a str>,
    pub approved_by_user: bool,
    pub status: &'a str,
    pub output_summary: &'a str,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ServerProfileInput {
    pub id: Option<String>,
    pub workspace_id: Option<String>,
    pub name: String,
    pub environment: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_mode: String,
    pub identity_file_path: Option<String>,
    pub default_remote_path: String,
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
            terminal_theme: default_terminal_theme(),
            agent_workflow: Default::default(),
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
            "explorer" | "search" | "git" | "github" | "agents" | "servers" | "settings" => {
                self.sidebar_panel.clone()
            }
            _ => "explorer".to_string(),
        };

        let last_workspace_path = self
            .last_workspace_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains('\0'))
            .map(ToString::to_string);

        let terminal_theme = match self.terminal_theme.as_str() {
            "dark" | "light" | "match" => self.terminal_theme.clone(),
            _ => default_terminal_theme(),
        };

        Self {
            theme,
            terminal_theme,
            editor_font_size: self.editor_font_size.clamp(10, 24),
            terminal_font_size: self.terminal_font_size.clamp(10, 24),
            show_terminal: self.show_terminal,
            sidebar_panel,
            last_workspace_path,
            agent_workflow: self.agent_workflow.sanitized(),
        }
    }
}

/// Saved agent conversations kept per workspace (oldest pruned beyond this).
pub const MAX_SAVED_CONVERSATIONS_PER_WORKSPACE: usize = 30;
/// Upper bound on a single saved conversation's JSON (events + prompts).
pub const MAX_CONVERSATION_JSON_BYTES: usize = 32 * 1024 * 1024;

/// Listing entry for a saved agent conversation (no transcript payload).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentConversationSummary {
    pub id: String,
    pub provider: String,
    pub profile_id: Option<String>,
    pub title: String,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

/// A saved agent conversation with its transcript, for resume.
#[derive(Debug, Clone)]
pub struct AgentConversationRecord {
    pub summary: AgentConversationSummary,
    pub workspace_path: String,
    pub remote_session_id: String,
    pub events_json: String,
    pub prompts_json: String,
    /// Isolated worktree the session ran in (None = workspace root).
    pub workdir: Option<String>,
}

/// Fields written when saving a conversation.
pub struct AgentConversationInput<'a> {
    pub id: &'a str,
    pub workspace_path: &'a str,
    pub provider: &'a str,
    pub remote_session_id: &'a str,
    pub profile_id: Option<&'a str>,
    pub title: &'a str,
    pub events_json: &'a str,
    pub prompts_json: &'a str,
    pub workdir: Option<&'a str>,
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

    /// Opens an existing `nostd.db` read-only for the context CLI (SC-15):
    /// no migrations, no startup reconciliation, `query_only` set. The
    /// schema must be exactly the one this build migrates to (the app
    /// owns upgrades), otherwise the CLI refuses to read it.
    pub fn open_read_only(db_path: &Path) -> Result<Self, AppError> {
        use rusqlite::OpenFlags;
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| {
            AppError::StorageError(format!(
                "Failed opening SQLite DB {} read-only: {e}",
                db_path.display()
            ))
        })?;
        conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA query_only = ON;")
            .map_err(map_sqlite_err)?;
        let version: Option<u32> = conn
            .query_row("SELECT MAX(version) FROM schema_migrations", [], |r| {
                r.get(0)
            })
            .map_err(map_sqlite_err)?;
        if version != Some(LATEST_SCHEMA_VERSION) {
            return Err(AppError::StorageError(format!(
                "nostd.db schema {} does not match this build ({LATEST_SCHEMA_VERSION}); open the app first",
                version.map(|v| v.to_string()).unwrap_or_else(|| "none".into())
            )));
        }
        Ok(Self {
            conn: Mutex::new(conn),
        })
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

        let svc = Self {
            conn: Mutex::new(conn),
        };
        // Nothing can still be running in a fresh process (SC-02). A failure
        // must not keep the app from opening: log it and leave the rows; the
        // next start retries. Assumes one app instance per database (there is
        // no single-instance guard; a second instance would interrupt the
        // first one's runs).
        if let Err(e) = svc.reconcile_interrupted_task_runs() {
            eprintln!("nostd: task run reconciliation failed: {e}");
        }
        // Approvals have no FK (target is a spec or a plan): drop orphans.
        match svc.lock_conn() {
            Ok(c) => {
                if let Err(e) = plans::delete_orphan_approvals(&c) {
                    eprintln!("nostd: approval cleanup failed: {e}");
                }
            }
            Err(e) => eprintln!("nostd: approval cleanup failed: {e}"),
        }
        Ok(svc)
    }

    fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, AppError> {
        self.conn
            .lock()
            .map_err(|_| AppError::StorageError("Storage mutex poisoned".into()))
    }

    /// Inserts or updates a saved agent conversation, then prunes the
    /// workspace's oldest conversations beyond the retention cap.
    pub fn save_agent_conversation(
        &self,
        input: &AgentConversationInput<'_>,
    ) -> Result<(), AppError> {
        if input.events_json.len() + input.prompts_json.len() > MAX_CONVERSATION_JSON_BYTES {
            return Err(AppError::StorageError(
                "Conversation is too large to save".into(),
            ));
        }
        let title: String = input.title.trim().chars().take(120).collect();
        let now = now_ms() as i64;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO agent_conversations (
                id, workspace_path, provider, remote_session_id, profile_id, title,
                events_json, prompts_json, created_at_ms, updated_at_ms, workdir
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                remote_session_id = excluded.remote_session_id,
                workdir = excluded.workdir,
                profile_id = excluded.profile_id,
                title = excluded.title,
                events_json = excluded.events_json,
                prompts_json = excluded.prompts_json,
                updated_at_ms = excluded.updated_at_ms",
            params![
                input.id,
                input.workspace_path,
                input.provider,
                input.remote_session_id,
                input.profile_id,
                title,
                input.events_json,
                input.prompts_json,
                now,
                input.workdir,
            ],
        )
        .map_err(map_sqlite_err)?;
        conn.execute(
            "DELETE FROM agent_conversations
             WHERE workspace_path = ?1 AND id NOT IN (
                SELECT id FROM agent_conversations WHERE workspace_path = ?1
                ORDER BY updated_at_ms DESC LIMIT ?2
             )",
            params![
                input.workspace_path,
                MAX_SAVED_CONVERSATIONS_PER_WORKSPACE as i64
            ],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn list_agent_conversations(
        &self,
        workspace_path: &str,
    ) -> Result<Vec<AgentConversationSummary>, AppError> {
        self.list_agent_conversations_in(&[workspace_path.to_string()])
    }

    /// Saved conversations of any of `workspace_paths` (repositories), newest first.
    pub fn list_agent_conversations_in(
        &self,
        workspace_paths: &[String],
    ) -> Result<Vec<AgentConversationSummary>, AppError> {
        if workspace_paths.is_empty() {
            return Ok(Vec::new());
        }
        let placeholders = vec!["?"; workspace_paths.len()].join(", ");
        let sql = format!(
            "SELECT id, provider, profile_id, title, created_at_ms, updated_at_ms
             FROM agent_conversations
             WHERE workspace_path IN ({placeholders})
             ORDER BY updated_at_ms DESC, rowid DESC"
        );
        let conn = self.lock_conn()?;
        let mut stmt = conn.prepare(&sql).map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(workspace_paths.iter()), |row| {
                Ok(AgentConversationSummary {
                    id: row.get(0)?,
                    provider: row.get(1)?,
                    profile_id: row.get(2)?,
                    title: row.get(3)?,
                    created_at_ms: row.get::<_, i64>(4)?.max(0) as u64,
                    updated_at_ms: row.get::<_, i64>(5)?.max(0) as u64,
                })
            })
            .map_err(map_sqlite_err)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(map_sqlite_err)?);
        }
        Ok(out)
    }

    pub fn get_agent_conversation(
        &self,
        id: &str,
    ) -> Result<Option<AgentConversationRecord>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, provider, profile_id, title, created_at_ms, updated_at_ms,
                    workspace_path, remote_session_id, events_json, prompts_json, workdir
             FROM agent_conversations WHERE id = ?1",
            params![id],
            |row| {
                Ok(AgentConversationRecord {
                    summary: AgentConversationSummary {
                        id: row.get(0)?,
                        provider: row.get(1)?,
                        profile_id: row.get(2)?,
                        title: row.get(3)?,
                        created_at_ms: row.get::<_, i64>(4)?.max(0) as u64,
                        updated_at_ms: row.get::<_, i64>(5)?.max(0) as u64,
                    },
                    workspace_path: row.get(6)?,
                    remote_session_id: row.get(7)?,
                    events_json: row.get(8)?,
                    prompts_json: row.get(9)?,
                    workdir: row.get(10)?,
                })
            },
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    pub fn delete_agent_conversation(&self, id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute("DELETE FROM agent_conversations WHERE id = ?1", params![id])
            .map_err(map_sqlite_err)?;
        Ok(())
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

        let normalized_path = normalize_workspace_path(canonical_path);
        let now = now_ms();
        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;

        let existing: Option<(String, bool)> = tx
            .query_row(
                "SELECT id, pinned FROM workspaces WHERE canonical_path = ?1",
                params![normalized_path],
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
                    canonical_path: normalized_path.clone(),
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
                    params![id, normalized_path, name, now as i64],
                )
                .map_err(map_sqlite_err)?;
                WorkspaceRecord {
                    id,
                    canonical_path: normalized_path,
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
        let mut seen_paths = std::collections::HashSet::new();
        for row in rows {
            let mut ws = row.map_err(map_sqlite_err)?;
            let norm = normalize_workspace_path(&ws.canonical_path);
            if seen_paths.insert(norm.clone()) {
                ws.canonical_path = norm;
                list.push(ws);
            }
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

    pub fn list_workspace_groups(&self) -> Result<Vec<WorkspaceGroup>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, name, active_repo_id, last_opened_ms FROM workspace_groups
                 ORDER BY last_opened_ms DESC, name ASC",
            )
            .map_err(map_sqlite_err)?;
        let groups = stmt
            .query_map([], |row| {
                Ok(WorkspaceGroup {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    active_repo_id: row.get(2)?,
                    last_opened_ms: row.get::<_, i64>(3)?.max(0) as u64,
                    repos: Vec::new(),
                })
            })
            .map_err(map_sqlite_err)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(map_sqlite_err)?;

        let mut repo_stmt = conn
            .prepare(
                "SELECT w.id, w.name, w.canonical_path, r.role, r.default_branch
                 FROM workspace_group_repos r JOIN workspaces w ON w.id = r.workspace_id
                 WHERE r.group_id = ?1 ORDER BY r.position ASC",
            )
            .map_err(map_sqlite_err)?;
        let mut dep_stmt = conn
            .prepare(
                "SELECT d.workspace_id, d.depends_on_id
                 FROM workspace_group_repo_deps d
                 JOIN workspace_group_repos r
                   ON r.group_id = d.group_id AND r.workspace_id = d.depends_on_id
                 WHERE d.group_id = ?1 ORDER BY r.position ASC",
            )
            .map_err(map_sqlite_err)?;
        let mut out = Vec::with_capacity(groups.len());
        for mut g in groups {
            g.repos = repo_stmt
                .query_map(params![g.id], |row| {
                    Ok(WorkspaceGroupRepo {
                        workspace_id: row.get(0)?,
                        name: row.get(1)?,
                        canonical_path: row.get(2)?,
                        role: row.get(3)?,
                        default_branch: row.get(4)?,
                        depends_on: Vec::new(),
                    })
                })
                .map_err(map_sqlite_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sqlite_err)?;
            let edges = dep_stmt
                .query_map(params![g.id], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
                .map_err(map_sqlite_err)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(map_sqlite_err)?;
            for (from, to) in edges {
                if let Some(r) = g.repos.iter_mut().find(|r| r.workspace_id == from) {
                    r.depends_on.push(to);
                }
            }
            out.push(g);
        }
        Ok(out)
    }

    pub(crate) fn get_workspace_group(&self, group_id: &str) -> Result<WorkspaceGroup, AppError> {
        self.list_workspace_groups()?
            .into_iter()
            .find(|g| g.id == group_id)
            .ok_or_else(|| AppError::NotFound(format!("Workspace {group_id}")))
    }

    /// Canonical path of a repository, but only if some workspace contains it.
    pub fn grouped_repo_path(&self, workspace_id: &str) -> Result<Option<String>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT w.canonical_path FROM workspaces w
             WHERE w.id = ?1
               AND EXISTS (SELECT 1 FROM workspace_group_repos r WHERE r.workspace_id = w.id)",
            params![workspace_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    /// Whether a workspace (group) with this id exists.
    pub fn workspace_group_exists(&self, group_id: &str) -> Result<bool, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT 1 FROM workspace_groups WHERE id = ?1",
            params![group_id],
            |_| Ok(()),
        )
        .optional()
        .map(|r| r.is_some())
        .map_err(map_sqlite_err)
    }

    /// Stored canonical path and name of a repository, but only if it is a
    /// member of the given workspace (group). Stricter than
    /// [`Self::grouped_repo_path`], which accepts membership of any workspace.
    pub fn group_member_repo(
        &self,
        group_id: &str,
        workspace_id: &str,
    ) -> Result<Option<(String, String)>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT w.canonical_path, w.name FROM workspaces w
             JOIN workspace_group_repos r ON r.workspace_id = w.id
             WHERE r.group_id = ?1 AND w.id = ?2",
            params![group_id, workspace_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    pub fn create_workspace_group(&self, name: &str) -> Result<WorkspaceGroup, AppError> {
        let name = validate_group_name(name)?;
        let id = Uuid::new_v4().to_string();
        let now = now_ms() as i64;
        let conn = self.lock_conn()?;
        conn.execute(
            "INSERT INTO workspace_groups (id, name, active_repo_id, last_opened_ms, created_ms)
             VALUES (?1, ?2, NULL, ?3, ?3)",
            params![id, name, now],
        )
        .map_err(map_sqlite_err)?;
        drop(conn);
        self.get_workspace_group(&id)
    }

    pub fn rename_workspace_group(
        &self,
        group_id: &str,
        name: &str,
    ) -> Result<WorkspaceGroup, AppError> {
        let name = validate_group_name(name)?;
        let conn = self.lock_conn()?;
        let n = conn
            .execute(
                "UPDATE workspace_groups SET name = ?1 WHERE id = ?2",
                params![name, group_id],
            )
            .map_err(map_sqlite_err)?;
        drop(conn);
        if n == 0 {
            return Err(AppError::NotFound(format!("Workspace {group_id}")));
        }
        self.get_workspace_group(group_id)
    }

    /// Deletes the grouping only; repositories and their sessions stay.
    pub fn delete_workspace_group(&self, group_id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM workspace_groups WHERE id = ?1",
            params![group_id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    /// Adds a repository (registering its folder if new) and makes it active.
    pub fn add_repo_to_workspace_group(
        &self,
        group_id: &str,
        canonical_path: &str,
        name: &str,
    ) -> Result<WorkspaceGroup, AppError> {
        self.get_workspace_group(group_id)?;
        let repo = self.upsert_workspace(canonical_path, name)?;
        let conn = self.lock_conn()?;
        let next: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(position), -1) + 1 FROM workspace_group_repos WHERE group_id = ?1",
                params![group_id],
                |row| row.get(0),
            )
            .map_err(map_sqlite_err)?;
        conn.execute(
            "INSERT OR IGNORE INTO workspace_group_repos (group_id, workspace_id, position, role)
             VALUES (?1, ?2, ?3, NULL)",
            params![group_id, repo.id, next],
        )
        .map_err(map_sqlite_err)?;
        conn.execute(
            "UPDATE workspace_groups SET active_repo_id = ?1, last_opened_ms = ?2 WHERE id = ?3",
            params![repo.id, now_ms() as i64, group_id],
        )
        .map_err(map_sqlite_err)?;
        drop(conn);
        self.get_workspace_group(group_id)
    }

    pub fn remove_repo_from_workspace_group(
        &self,
        group_id: &str,
        workspace_id: &str,
    ) -> Result<WorkspaceGroup, AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM workspace_group_repos WHERE group_id = ?1 AND workspace_id = ?2",
            params![group_id, workspace_id],
        )
        .map_err(map_sqlite_err)?;
        // Fall back to the first remaining repository.
        conn.execute(
            "UPDATE workspace_groups SET active_repo_id = (
                SELECT workspace_id FROM workspace_group_repos
                WHERE group_id = ?1 ORDER BY position ASC LIMIT 1)
             WHERE id = ?1 AND (active_repo_id IS NULL OR active_repo_id = ?2)",
            params![group_id, workspace_id],
        )
        .map_err(map_sqlite_err)?;
        drop(conn);
        self.get_workspace_group(group_id)
    }

    /// Sets a repository's role, default branch and same-workspace dependencies.
    /// Rejects self-dependencies, repositories outside the workspace and cycles;
    /// nothing is written when validation fails.
    pub fn update_workspace_group_repo(
        &self,
        group_id: &str,
        workspace_id: &str,
        update: &WorkspaceGroupRepoUpdate,
    ) -> Result<WorkspaceGroup, AppError> {
        let group = self.get_workspace_group(group_id)?;
        if !group.repos.iter().any(|r| r.workspace_id == workspace_id) {
            return Err(AppError::NotFound(format!(
                "Repository {workspace_id} in workspace {group_id}"
            )));
        }
        let role = validate_repo_role(update.role.as_deref())?;
        let default_branch = validate_default_branch(update.default_branch.as_deref())?;
        let mut depends_on: Vec<String> = Vec::new();
        for d in &update.depends_on {
            if !depends_on.contains(d) {
                depends_on.push(d.clone());
            }
        }

        let name_of = |id: &str| {
            group
                .repos
                .iter()
                .find(|r| r.workspace_id == id)
                .map(|r| r.name.clone())
                .unwrap_or_else(|| id.to_string())
        };
        let nodes: Vec<RepoNode> = group
            .repos
            .iter()
            .map(|r| RepoNode {
                id: r.workspace_id.clone(),
                depends_on: if r.workspace_id == workspace_id {
                    depends_on.clone()
                } else {
                    r.depends_on.clone()
                },
            })
            .collect();
        dependency_order(&nodes).map_err(|e| {
            AppError::InvalidInput(match e {
                GraphError::SelfDependency(id) => {
                    format!("{} cannot depend on itself", name_of(&id))
                }
                GraphError::UnknownRepository { dependency, .. } => format!(
                    "{dependency} is not a repository of workspace {}",
                    group.name
                ),
                GraphError::Cycle(path) => format!(
                    "Dependency cycle: {}",
                    path.iter()
                        .map(|id| name_of(id))
                        .collect::<Vec<_>>()
                        .join(" -> ")
                ),
            })
        })?;

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        tx.execute(
            "UPDATE workspace_group_repos SET role = ?1, default_branch = ?2
             WHERE group_id = ?3 AND workspace_id = ?4",
            params![role, default_branch, group_id, workspace_id],
        )
        .map_err(map_sqlite_err)?;
        tx.execute(
            "DELETE FROM workspace_group_repo_deps WHERE group_id = ?1 AND workspace_id = ?2",
            params![group_id, workspace_id],
        )
        .map_err(map_sqlite_err)?;
        for d in &depends_on {
            tx.execute(
                "INSERT INTO workspace_group_repo_deps (group_id, workspace_id, depends_on_id)
                 VALUES (?1, ?2, ?3)",
                params![group_id, workspace_id, d],
            )
            .map_err(map_sqlite_err)?;
        }
        tx.commit().map_err(map_sqlite_err)?;
        drop(conn);
        self.get_workspace_group(group_id)
    }

    /// Dependencies-first order and layers of a workspace's repositories.
    pub fn workspace_group_dependency_order(
        &self,
        group_id: &str,
    ) -> Result<DependencyOrder, AppError> {
        let group = self.get_workspace_group(group_id)?;
        let nodes: Vec<RepoNode> = group
            .repos
            .iter()
            .map(|r| RepoNode {
                id: r.workspace_id.clone(),
                depends_on: r.depends_on.clone(),
            })
            .collect();
        dependency_order(&nodes).map_err(|e| AppError::InvalidInput(e.to_string()))
    }

    /// Marks a workspace as the most recently used and sets its active repository.
    pub fn activate_workspace_group(
        &self,
        group_id: &str,
        workspace_id: Option<&str>,
    ) -> Result<WorkspaceGroup, AppError> {
        let group = self.get_workspace_group(group_id)?;
        if let Some(wid) = workspace_id {
            if !group.repos.iter().any(|r| r.workspace_id == wid) {
                return Err(AppError::NotFound(format!(
                    "Repository {wid} in workspace {group_id}"
                )));
            }
        }
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE workspace_groups
             SET last_opened_ms = ?1, active_repo_id = COALESCE(?2, active_repo_id)
             WHERE id = ?3",
            params![now_ms() as i64, workspace_id, group_id],
        )
        .map_err(map_sqlite_err)?;
        drop(conn);
        self.get_workspace_group(group_id)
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

    pub fn list_server_profiles(
        &self,
        workspace_id: Option<&str>,
    ) -> Result<Vec<ServerProfile>, AppError> {
        let conn = self.lock_conn()?;
        let mut profiles = Vec::new();
        match workspace_id {
            Some(ws_id) => {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, workspace_id, name, environment, host, port, username, auth_mode,
                                identity_file_path, default_remote_path, created_at_ms, updated_at_ms
                         FROM server_profiles
                         WHERE workspace_id = ?1 OR workspace_id IS NULL
                         ORDER BY CASE environment
                             WHEN 'production' THEN 0
                             WHEN 'staging' THEN 1
                             WHEN 'development' THEN 2
                             ELSE 3
                           END, name ASC",
                    )
                    .map_err(map_sqlite_err)?;
                let rows = stmt
                    .query_map(params![ws_id], row_to_server_profile)
                    .map_err(map_sqlite_err)?;
                for row in rows {
                    profiles.push(row.map_err(map_sqlite_err)?);
                }
            }
            None => {
                let mut stmt = conn
                    .prepare(
                        "SELECT id, workspace_id, name, environment, host, port, username, auth_mode,
                                identity_file_path, default_remote_path, created_at_ms, updated_at_ms
                         FROM server_profiles
                         ORDER BY CASE environment
                             WHEN 'production' THEN 0
                             WHEN 'staging' THEN 1
                             WHEN 'development' THEN 2
                             ELSE 3
                           END, name ASC",
                    )
                    .map_err(map_sqlite_err)?;
                let rows = stmt
                    .query_map([], row_to_server_profile)
                    .map_err(map_sqlite_err)?;
                for row in rows {
                    profiles.push(row.map_err(map_sqlite_err)?);
                }
            }
        }
        Ok(profiles)
    }

    pub fn get_server_profile(&self, server_id: &str) -> Result<ServerProfile, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT id, workspace_id, name, environment, host, port, username, auth_mode,
                    identity_file_path, default_remote_path, created_at_ms, updated_at_ms
             FROM server_profiles
             WHERE id = ?1",
            params![server_id],
            row_to_server_profile,
        )
        .optional()
        .map_err(map_sqlite_err)?
        .ok_or_else(|| AppError::NotFound(format!("Server profile {server_id}")))
    }

    pub fn upsert_server_profile(
        &self,
        input: &ServerProfileInput,
    ) -> Result<ServerProfile, AppError> {
        let name = input.name.trim();
        if name.is_empty() || name.contains('\0') {
            return Err(AppError::InvalidPath(
                "Server profile name cannot be empty".into(),
            ));
        }
        let host = input.host.trim();
        validate_hostname(host)?;
        let username = input.username.trim();
        validate_username(username)?;
        validate_port(input.port)?;

        let environment = match input.environment.trim().to_lowercase().as_str() {
            "production" => "production",
            "staging" => "staging",
            "development" => "development",
            "custom" => "custom",
            other => {
                return Err(AppError::InvalidPath(format!(
                    "Invalid server environment '{other}'"
                )));
            }
        };

        let auth_mode = match input.auth_mode.trim() {
            "agent" => "agent",
            "key_path" => "key_path",
            other => {
                return Err(AppError::InvalidPath(format!(
                    "Invalid SSH auth mode '{other}' (expected 'agent' or 'key_path')"
                )));
            }
        };

        let identity_file_path = input
            .identity_file_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        if let Some(ref key_path) = identity_file_path {
            if key_path.contains('\0') || key_path.contains('\n') || key_path.contains('\r') {
                return Err(AppError::InvalidPath("Invalid identity file path".into()));
            }
        }
        if auth_mode == "key_path" && identity_file_path.is_none() {
            return Err(AppError::InvalidPath(
                "Key path is required when authMode is 'key_path'".into(),
            ));
        }

        let default_remote_path = {
            let trimmed = input.default_remote_path.trim();
            if trimmed.is_empty() {
                "/".to_string()
            } else {
                if !trimmed.starts_with('/')
                    || trimmed.contains('\0')
                    || trimmed.contains('\n')
                    || trimmed.contains('\r')
                {
                    return Err(AppError::InvalidPath(
                        "Default remote path must start with '/'".into(),
                    ));
                }
                trimmed.to_string()
            }
        };

        let workspace_id = input
            .workspace_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        let now = now_ms();
        let conn = self.lock_conn()?;
        if let Some(ref id) = input.id {
            let updated = conn
                .execute(
                    "UPDATE server_profiles
                     SET workspace_id = ?1, name = ?2, environment = ?3, host = ?4, port = ?5,
                         username = ?6, auth_mode = ?7, identity_file_path = ?8,
                         default_remote_path = ?9, updated_at_ms = ?10
                     WHERE id = ?11",
                    params![
                        workspace_id,
                        name,
                        environment,
                        host,
                        i64::from(input.port),
                        username,
                        auth_mode,
                        identity_file_path,
                        default_remote_path,
                        now as i64,
                        id,
                    ],
                )
                .map_err(map_sqlite_err)?;
            if updated == 0 {
                return Err(AppError::NotFound(format!("Server profile {id}")));
            }
            drop(conn);
            return self.get_server_profile(id);
        }

        let id = Uuid::new_v4().to_string();
        conn.execute(
            "INSERT INTO server_profiles
             (id, workspace_id, name, environment, host, port, username, auth_mode,
              identity_file_path, default_remote_path, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                id,
                workspace_id,
                name,
                environment,
                host,
                i64::from(input.port),
                username,
                auth_mode,
                identity_file_path,
                default_remote_path,
                now as i64,
                now as i64,
            ],
        )
        .map_err(map_sqlite_err)?;
        drop(conn);
        self.get_server_profile(&id)
    }

    pub fn delete_server_profile(&self, server_id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM server_profiles WHERE id = ?1",
            params![server_id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn record_health_sample(
        &self,
        server_id: &str,
        snap: &LinuxMetricsSnapshot,
    ) -> Result<(), AppError> {
        let disks_json = serde_json::to_string(&snap.disks)
            .map_err(|e| AppError::StorageError(format!("Failed serializing disks JSON: {e}")))?;

        let mut conn = self.lock_conn()?;
        let tx = conn.transaction().map_err(map_sqlite_err)?;
        tx.execute(
            "INSERT INTO health_samples
             (server_id, observed_at_ms, cpu_pct, mem_total_bytes, mem_available_bytes,
              mem_free_bytes, uptime_secs, disks_json, stale)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                server_id,
                snap.observed_at_ms as i64,
                snap.cpu_pct,
                snap.mem_total_bytes as i64,
                snap.mem_available_bytes as i64,
                snap.mem_free_bytes as i64,
                snap.uptime_secs,
                disks_json,
                i64::from(snap.stale),
            ],
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "DELETE FROM health_samples
             WHERE server_id = ?1
               AND id NOT IN (
                   SELECT id FROM health_samples
                   WHERE server_id = ?1
                   ORDER BY observed_at_ms DESC, id DESC
                   LIMIT 60
               )",
            params![server_id],
        )
        .map_err(map_sqlite_err)?;

        tx.commit().map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn list_health_samples(
        &self,
        server_id: &str,
        limit: usize,
    ) -> Result<Vec<LinuxMetricsSnapshot>, AppError> {
        let capped = limit.clamp(1, 60) as i64;
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT observed_at_ms, cpu_pct, mem_total_bytes, mem_available_bytes,
                        mem_free_bytes, uptime_secs, disks_json, stale
                 FROM health_samples
                 WHERE server_id = ?1
                 ORDER BY observed_at_ms DESC, id DESC
                 LIMIT ?2",
            )
            .map_err(map_sqlite_err)?;

        let rows = stmt
            .query_map(params![server_id, capped], |row| {
                let disks_raw: String = row.get(6)?;
                let disks: Vec<DiskMount> = serde_json::from_str(&disks_raw).unwrap_or_default();
                Ok(LinuxMetricsSnapshot {
                    observed_at_ms: row.get::<_, i64>(0)?.max(0) as u64,
                    cpu_pct: row.get(1)?,
                    mem_total_bytes: row.get::<_, i64>(2)?.max(0) as u64,
                    mem_available_bytes: row.get::<_, i64>(3)?.max(0) as u64,
                    mem_free_bytes: row.get::<_, i64>(4)?.max(0) as u64,
                    uptime_secs: row.get(5)?,
                    disks,
                    stale: row.get::<_, i64>(7)? != 0,
                })
            })
            .map_err(map_sqlite_err)?;

        let mut list = Vec::new();
        for row in rows {
            list.push(row.map_err(map_sqlite_err)?);
        }
        Ok(list)
    }

    pub fn get_repository_binding(
        &self,
        workspace_id: &str,
    ) -> Result<Option<RepositoryBinding>, AppError> {
        let conn = self.lock_conn()?;
        conn.query_row(
            "SELECT workspace_id, owner, repo, source, updated_at_ms
             FROM repository_bindings WHERE workspace_id = ?1",
            params![workspace_id],
            |row| {
                Ok(RepositoryBinding {
                    workspace_id: row.get(0)?,
                    owner: row.get(1)?,
                    repo: row.get(2)?,
                    source: row.get(3)?,
                    updated_at_ms: row.get::<_, i64>(4)?.max(0) as u64,
                })
            },
        )
        .optional()
        .map_err(map_sqlite_err)
    }

    pub fn set_repository_binding(
        &self,
        workspace_id: &str,
        owner: &str,
        repo: &str,
        source: &str,
    ) -> Result<RepositoryBinding, AppError> {
        validate_repo_slug_part("owner", owner)?;
        validate_repo_slug_part("repository", repo)?;
        if !matches!(source, "detected" | "manual") {
            return Err(AppError::StorageError(
                "invalid repository binding source".into(),
            ));
        }
        let updated_at_ms = now_ms();
        {
            let conn = self.lock_conn()?;
            conn.execute(
                "INSERT INTO repository_bindings (workspace_id, owner, repo, source, updated_at_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(workspace_id) DO UPDATE SET
                    owner = excluded.owner,
                    repo = excluded.repo,
                    source = excluded.source,
                    updated_at_ms = excluded.updated_at_ms",
                params![workspace_id, owner, repo, source, updated_at_ms as i64],
            )
            .map_err(map_sqlite_err)?;
        }
        Ok(RepositoryBinding {
            workspace_id: workspace_id.to_string(),
            owner: owner.to_string(),
            repo: repo.to_string(),
            source: source.to_string(),
            updated_at_ms,
        })
    }

    pub fn delete_repository_binding(&self, workspace_id: &str) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "DELETE FROM repository_bindings WHERE workspace_id = ?1",
            params![workspace_id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn record_deployment_action(
        &self,
        workspace_id: &str,
        input: &DeploymentActionInput,
    ) -> Result<DeploymentRecord, AppError> {
        let env_clean = input.environment.trim();
        if env_clean.is_empty() {
            return Err(AppError::InvalidPath("environment cannot be empty".into()));
        }
        if env_clean.eq_ignore_ascii_case("production") && !input.approved_by_user {
            return Err(AppError::GitHubError {
                status: Some(403),
                message: "Explicit production approval is required before deploying or rolling back production".into(),
            });
        }
        if !matches!(input.action.as_str(), "deploy" | "rollback" | "rerun") {
            return Err(AppError::StorageError("invalid deployment action".into()));
        }
        let id = Uuid::new_v4().to_string();
        let created_at_ms = now_ms();
        {
            let conn = self.lock_conn()?;
            conn.execute(
                "INSERT INTO deployment_records (
                    id, workspace_id, repo_slug, environment, git_ref, workflow_id,
                    action, status, approved_by_user, server_id, notes, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    id,
                    workspace_id,
                    input.repo_slug.trim(),
                    env_clean,
                    input.git_ref.trim(),
                    input.workflow_id,
                    input.action,
                    input.status,
                    if input.approved_by_user { 1 } else { 0 },
                    input.server_id,
                    input.notes,
                    created_at_ms as i64,
                ],
            )
            .map_err(map_sqlite_err)?;
        }
        Ok(DeploymentRecord {
            id,
            workspace_id: workspace_id.to_string(),
            repo_slug: input.repo_slug.trim().to_string(),
            environment: env_clean.to_string(),
            git_ref: input.git_ref.trim().to_string(),
            workflow_id: input.workflow_id.clone(),
            action: input.action.clone(),
            status: input.status.clone(),
            approved_by_user: input.approved_by_user,
            server_id: input.server_id.clone(),
            notes: input.notes.clone(),
            created_at_ms,
        })
    }

    pub fn list_deployment_records(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<DeploymentRecord>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, workspace_id, repo_slug, environment, git_ref, workflow_id,
                        action, status, approved_by_user, server_id, notes, created_at_ms
                 FROM deployment_records
                 WHERE workspace_id = ?1
                 ORDER BY created_at_ms DESC, rowid DESC
                 LIMIT ?2",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![workspace_id, limit.clamp(1, 200) as i64], |row| {
                Ok(DeploymentRecord {
                    id: row.get(0)?,
                    workspace_id: row.get(1)?,
                    repo_slug: row.get(2)?,
                    environment: row.get(3)?,
                    git_ref: row.get(4)?,
                    workflow_id: row.get(5)?,
                    action: row.get(6)?,
                    status: row.get(7)?,
                    approved_by_user: row.get::<_, i64>(8)? != 0,
                    server_id: row.get(9)?,
                    notes: row.get(10)?,
                    created_at_ms: row.get::<_, i64>(11)?.max(0) as u64,
                })
            })
            .map_err(map_sqlite_err)?;

        let mut list = Vec::new();
        for row in rows {
            list.push(row.map_err(map_sqlite_err)?);
        }
        Ok(list)
    }

    pub fn update_deployment_status(
        &self,
        id: &str,
        status: &str,
        notes: Option<&str>,
    ) -> Result<(), AppError> {
        let conn = self.lock_conn()?;
        conn.execute(
            "UPDATE deployment_records SET status = ?1, notes = COALESCE(?2, notes) WHERE id = ?3",
            params![status, notes, id],
        )
        .map_err(map_sqlite_err)?;
        Ok(())
    }

    pub fn record_infra_audit(
        &self,
        input: &InfraAuditInput<'_>,
    ) -> Result<InfraAuditRecord, AppError> {
        let id = Uuid::new_v4().to_string();
        let created_at_ms = now_ms();
        let summary_clean: String = input.output_summary.chars().take(1000).collect();
        {
            let conn = self.lock_conn()?;
            conn.execute(
                "INSERT INTO infra_audit_logs (
                    id, server_id, category, action, target, environment,
                    backup_path, approved_by_user, status, output_summary, created_at_ms
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![
                    id,
                    input.server_id,
                    input.category,
                    input.action,
                    input.target,
                    input.environment,
                    input.backup_path,
                    if input.approved_by_user { 1 } else { 0 },
                    input.status,
                    summary_clean,
                    created_at_ms as i64,
                ],
            )
            .map_err(map_sqlite_err)?;
        }
        Ok(InfraAuditRecord {
            id,
            server_id: input.server_id.to_string(),
            category: input.category.to_string(),
            action: input.action.to_string(),
            target: input.target.to_string(),
            environment: input.environment.to_string(),
            backup_path: input.backup_path.map(ToString::to_string),
            approved_by_user: input.approved_by_user,
            status: input.status.to_string(),
            output_summary: summary_clean,
            created_at_ms,
        })
    }

    pub fn list_infra_audit(
        &self,
        server_id: &str,
        limit: usize,
    ) -> Result<Vec<InfraAuditRecord>, AppError> {
        let conn = self.lock_conn()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, server_id, category, action, target, environment,
                        backup_path, approved_by_user, status, output_summary, created_at_ms
                 FROM infra_audit_logs
                 WHERE server_id = ?1
                 ORDER BY created_at_ms DESC, rowid DESC
                 LIMIT ?2",
            )
            .map_err(map_sqlite_err)?;
        let rows = stmt
            .query_map(params![server_id, limit.clamp(1, 200) as i64], |row| {
                Ok(InfraAuditRecord {
                    id: row.get(0)?,
                    server_id: row.get(1)?,
                    category: row.get(2)?,
                    action: row.get(3)?,
                    target: row.get(4)?,
                    environment: row.get(5)?,
                    backup_path: row.get(6)?,
                    approved_by_user: row.get::<_, i64>(7)? != 0,
                    status: row.get(8)?,
                    output_summary: row.get(9)?,
                    created_at_ms: row.get::<_, i64>(10)?.max(0) as u64,
                })
            })
            .map_err(map_sqlite_err)?;

        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(map_sqlite_err)?);
        }
        Ok(out)
    }
}

/// Newest schema version [`apply_migrations`] brings a database to.
const LATEST_SCHEMA_VERSION: u32 = 24;

fn apply_migrations(conn: &mut Connection) -> Result<(), AppError> {
    apply_migrations_through(conn, LATEST_SCHEMA_VERSION)
}

/// Test hook for other modules' upgrade tests.
#[cfg(test)]
pub(crate) fn apply_migrations_through_for_tests(
    conn: &mut Connection,
    max_version: u32,
) -> Result<(), AppError> {
    apply_migrations_through(conn, max_version)
}

/// Applies every migration up to and including `max_version` (tests build
/// older schemas with a lower bound to exercise upgrades).
fn apply_migrations_through(conn: &mut Connection, max_version: u32) -> Result<(), AppError> {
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

    let has_v2: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 2",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v2.is_none() {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS server_profiles (
                id TEXT PRIMARY KEY,
                workspace_id TEXT,
                name TEXT NOT NULL,
                environment TEXT NOT NULL,
                host TEXT NOT NULL,
                port INTEGER NOT NULL DEFAULT 22,
                username TEXT NOT NULL,
                auth_mode TEXT NOT NULL DEFAULT 'agent',
                identity_file_path TEXT,
                default_remote_path TEXT NOT NULL DEFAULT '/',
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL,
                FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE SET NULL
            );
            CREATE TABLE IF NOT EXISTS health_samples (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                server_id TEXT NOT NULL,
                observed_at_ms INTEGER NOT NULL,
                cpu_pct REAL NOT NULL,
                mem_total_bytes INTEGER NOT NULL,
                mem_available_bytes INTEGER NOT NULL,
                mem_free_bytes INTEGER NOT NULL,
                uptime_secs REAL NOT NULL,
                disks_json TEXT NOT NULL,
                stale INTEGER NOT NULL DEFAULT 0,
                FOREIGN KEY (server_id) REFERENCES server_profiles(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_health_samples_server_time
                ON health_samples(server_id, observed_at_ms DESC);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (2, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v3: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 3",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v3.is_none() {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS repository_bindings (
                workspace_id TEXT PRIMARY KEY,
                owner TEXT NOT NULL,
                repo TEXT NOT NULL,
                source TEXT NOT NULL DEFAULT 'manual',
                updated_at_ms INTEGER NOT NULL,
                FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE CASCADE
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (3, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v4: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 4",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v4.is_none() {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS deployment_records (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL,
                repo_slug TEXT NOT NULL,
                environment TEXT NOT NULL,
                git_ref TEXT NOT NULL,
                workflow_id TEXT,
                action TEXT NOT NULL,
                status TEXT NOT NULL,
                approved_by_user INTEGER NOT NULL DEFAULT 0,
                server_id TEXT,
                notes TEXT,
                created_at_ms INTEGER NOT NULL,
                FOREIGN KEY (workspace_id) REFERENCES workspaces(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_deployment_records_ws_time
                ON deployment_records(workspace_id, created_at_ms DESC);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (4, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v5: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 5",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v5.is_none() {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS infra_audit_logs (
                id TEXT PRIMARY KEY,
                server_id TEXT NOT NULL,
                category TEXT NOT NULL,
                action TEXT NOT NULL,
                target TEXT NOT NULL,
                environment TEXT NOT NULL,
                backup_path TEXT,
                approved_by_user INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                output_summary TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                FOREIGN KEY (server_id) REFERENCES server_profiles(id) ON DELETE CASCADE
            );
            CREATE INDEX IF NOT EXISTS idx_infra_audit_server_time
                ON infra_audit_logs(server_id, created_at_ms DESC);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (5, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v6: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 6",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v6.is_none() {
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS agent_conversations (
                id TEXT PRIMARY KEY,
                workspace_path TEXT NOT NULL,
                provider TEXT NOT NULL,
                remote_session_id TEXT NOT NULL,
                profile_id TEXT,
                title TEXT NOT NULL,
                events_json TEXT NOT NULL,
                prompts_json TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_agent_conversations_ws_time
                ON agent_conversations(workspace_path, updated_at_ms DESC);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (6, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v7: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 7",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v7.is_none() {
        // Agent sessions may run in an isolated git worktree; remember it for resume.
        tx.execute_batch("ALTER TABLE agent_conversations ADD COLUMN workdir TEXT;")
            .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (7, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v8: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 8",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v8.is_none() {
        // Named workspaces group several repositories (each a `workspaces` row).
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspace_groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                active_repo_id TEXT REFERENCES workspaces(id) ON DELETE SET NULL,
                last_opened_ms INTEGER NOT NULL,
                created_ms INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS workspace_group_repos (
                group_id TEXT NOT NULL REFERENCES workspace_groups(id) ON DELETE CASCADE,
                workspace_id TEXT NOT NULL REFERENCES workspaces(id) ON DELETE CASCADE,
                position INTEGER NOT NULL,
                role TEXT,
                PRIMARY KEY (group_id, workspace_id)
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (8, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v9: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 9",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v9.is_none() {
        // Repository dependency graph (W7): default branch per repository and
        // same-workspace `dependsOn` edges, removed with either endpoint.
        tx.execute_batch(
            "ALTER TABLE workspace_group_repos ADD COLUMN default_branch TEXT;
            CREATE TABLE IF NOT EXISTS workspace_group_repo_deps (
                group_id TEXT NOT NULL,
                workspace_id TEXT NOT NULL,
                depends_on_id TEXT NOT NULL,
                PRIMARY KEY (group_id, workspace_id, depends_on_id),
                FOREIGN KEY (group_id, workspace_id)
                    REFERENCES workspace_group_repos(group_id, workspace_id) ON DELETE CASCADE,
                FOREIGN KEY (group_id, depends_on_id)
                    REFERENCES workspace_group_repos(group_id, workspace_id) ON DELETE CASCADE,
                CHECK (workspace_id <> depends_on_id)
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (9, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v10: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 10",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v10.is_none() {
        // Cross-repository orchestrations (W8): redacted task, provider and
        // per-repository layer/status/session. Removed with their workspace.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspace_orchestrations (
                id TEXT PRIMARY KEY,
                group_id TEXT NOT NULL REFERENCES workspace_groups(id) ON DELETE CASCADE,
                task TEXT NOT NULL,
                provider TEXT NOT NULL,
                profile_id TEXT,
                released_layer INTEGER NOT NULL DEFAULT -1,
                created_ms INTEGER NOT NULL,
                updated_ms INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_workspace_orchestrations_group
                ON workspace_orchestrations(group_id, created_ms DESC);
            CREATE TABLE IF NOT EXISTS workspace_orchestration_repos (
                orchestration_id TEXT NOT NULL
                    REFERENCES workspace_orchestrations(id) ON DELETE CASCADE,
                repo_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                layer INTEGER NOT NULL,
                status TEXT NOT NULL CHECK (status IN ('pending', 'running', 'done', 'failed')),
                session_id TEXT,
                PRIMARY KEY (orchestration_id, repo_id)
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (10, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v11: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 11",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v11.is_none() {
        // Coordinated release plans (W11): redacted name, per-repository
        // layer, action and step status. Removed with their workspace.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspace_release_plans (
                id TEXT PRIMARY KEY,
                group_id TEXT NOT NULL REFERENCES workspace_groups(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                created_ms INTEGER NOT NULL,
                updated_ms INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_workspace_release_plans_group
                ON workspace_release_plans(group_id, created_ms DESC);
            CREATE TABLE IF NOT EXISTS workspace_release_steps (
                plan_id TEXT NOT NULL
                    REFERENCES workspace_release_plans(id) ON DELETE CASCADE,
                repo_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                layer INTEGER NOT NULL,
                kind TEXT NOT NULL CHECK (kind IN ('dispatch-workflow', 'manual')),
                workflow_id TEXT,
                workflow_name TEXT,
                git_ref TEXT,
                environment TEXT,
                label TEXT,
                status TEXT NOT NULL
                    CHECK (status IN ('pending', 'running', 'succeeded', 'failed', 'skipped')),
                run_id INTEGER,
                run_url TEXT,
                note TEXT,
                started_ms INTEGER,
                updated_ms INTEGER NOT NULL,
                PRIMARY KEY (plan_id, repo_id)
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (11, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v12: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 12",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if has_v12.is_none() {
        // Workspace templates (W12): structure only (names, roles, default
        // branches, dependencies as JSON), never paths or credentials.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS workspace_templates (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                structure TEXT NOT NULL,
                created_ms INTEGER NOT NULL
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (12, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v13: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 13",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 13 && has_v13.is_none() {
        // Persistent tasks (SC-02, ADR 0003 decision 2): tasks with a stable
        // per-workspace key, their persisted repository scope, a prerequisite
        // DAG and runs (each linking an optional agent session). Removed with
        // their workspace. W8 orchestrations gain a nullable task link only.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL REFERENCES workspace_groups(id) ON DELETE CASCADE,
                seq INTEGER NOT NULL,
                stable_key TEXT NOT NULL,
                title TEXT NOT NULL,
                description TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL CHECK (state IN ('backlog', 'ready', 'running',
                    'awaiting_input', 'awaiting_approval', 'blocked', 'validating',
                    'reviewing', 'completed', 'failed', 'canceled', 'stale')),
                state_reason TEXT,
                workflow_mode TEXT NOT NULL DEFAULT 'direct',
                spec_id TEXT,
                plan_id TEXT,
                primary_repo_id TEXT,
                created_ms INTEGER NOT NULL,
                updated_ms INTEGER NOT NULL,
                revision INTEGER NOT NULL DEFAULT 1,
                UNIQUE (workspace_id, stable_key),
                UNIQUE (workspace_id, seq)
            );
            CREATE INDEX IF NOT EXISTS idx_tasks_workspace_state
                ON tasks(workspace_id, state, updated_ms DESC);
            CREATE TABLE IF NOT EXISTS task_repos (
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                repo_id TEXT NOT NULL,
                position INTEGER NOT NULL,
                base_ref TEXT,
                PRIMARY KEY (task_id, repo_id)
            );
            CREATE TABLE IF NOT EXISTS task_dependencies (
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                prerequisite_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                PRIMARY KEY (task_id, prerequisite_id),
                CHECK (task_id <> prerequisite_id)
            );
            CREATE INDEX IF NOT EXISTS idx_task_dependencies_prerequisite
                ON task_dependencies(prerequisite_id);
            CREATE TABLE IF NOT EXISTS task_runs (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                session_id TEXT,
                provider TEXT,
                profile_id TEXT,
                repo_id TEXT NOT NULL,
                state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'paused',
                    'awaiting_input', 'awaiting_approval', 'failed', 'canceled',
                    'completed', 'interrupted')),
                checkpoint_base TEXT,
                checkpoint_head TEXT,
                started_ms INTEGER NOT NULL,
                ended_ms INTEGER,
                error TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_task_runs_task
                ON task_runs(task_id, started_ms DESC);
            CREATE INDEX IF NOT EXISTS idx_task_runs_state ON task_runs(state);
            CREATE UNIQUE INDEX IF NOT EXISTS idx_task_runs_one_active
                ON task_runs(task_id, repo_id)
                WHERE state IN ('queued', 'running', 'paused', 'awaiting_input',
                    'awaiting_approval');
            ALTER TABLE workspace_orchestrations
                ADD COLUMN task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL;
            CREATE INDEX IF NOT EXISTS idx_workspace_orchestrations_task
                ON workspace_orchestrations(task_id);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (13, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v14: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 14",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 14 && has_v14.is_none() {
        // Review evidence in SQLite (SC-03, ADR 0003 decision 3): runs keep
        // the frontend's run document (with the full report) plus indexed
        // columns; findings and approvals are derived rows. An approval is
        // single use (`consumed_ms`). A run may link the task run it reviewed.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS review_runs (
                id TEXT PRIMARY KEY,
                source_session_id TEXT NOT NULL,
                workdir TEXT,
                chain_id TEXT NOT NULL,
                round INTEGER NOT NULL,
                scope TEXT NOT NULL CHECK (scope IN ('workingTree', 'staged', 'branch')),
                tree_id TEXT,
                branch TEXT,
                base_ref TEXT,
                head_ref TEXT,
                pull_number INTEGER,
                provider TEXT NOT NULL,
                model TEXT,
                state TEXT NOT NULL CHECK (state IN ('running', 'done', 'cancelled')),
                verdict TEXT,
                summary TEXT NOT NULL DEFAULT '',
                created_ms INTEGER NOT NULL,
                completed_ms INTEGER,
                updated_ms INTEGER NOT NULL,
                task_run_id TEXT REFERENCES task_runs(id) ON DELETE SET NULL,
                run_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_review_runs_created
                ON review_runs(created_ms DESC);
            CREATE INDEX IF NOT EXISTS idx_review_runs_source
                ON review_runs(source_session_id, created_ms DESC);
            CREATE INDEX IF NOT EXISTS idx_review_runs_workdir
                ON review_runs(workdir, created_ms DESC);
            CREATE INDEX IF NOT EXISTS idx_review_runs_chain ON review_runs(chain_id, round);
            CREATE INDEX IF NOT EXISTS idx_review_runs_task_run ON review_runs(task_run_id);
            CREATE TABLE IF NOT EXISTS review_findings (
                run_id TEXT NOT NULL REFERENCES review_runs(id) ON DELETE CASCADE,
                finding_id TEXT NOT NULL,
                severity TEXT NOT NULL,
                category TEXT NOT NULL,
                file TEXT,
                line INTEGER,
                title TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'open'
                    CHECK (status IN ('open', 'resolved', 'dismissed')),
                dismissal_reason TEXT,
                updated_ms INTEGER NOT NULL,
                PRIMARY KEY (run_id, finding_id)
            );
            CREATE TABLE IF NOT EXISTS review_approvals (
                id TEXT PRIMARY KEY,
                run_id TEXT NOT NULL REFERENCES review_runs(id) ON DELETE CASCADE,
                tree_id TEXT NOT NULL,
                decision TEXT NOT NULL CHECK (decision IN ('approved', 'rejected')),
                decided_ms INTEGER NOT NULL,
                consumed_ms INTEGER,
                target_ref TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_review_approvals_run
                ON review_approvals(run_id, decided_ms DESC);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (14, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v15: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 15",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 15 && has_v15.is_none() {
        // Native specifications (SC-04, ADR 0003 decision 4): a derived index
        // of `<repo>/.nostd/specs/SPEC-NNN-slug/`. Content hashes per revision,
        // never bodies; requirements / criteria of the current spec.md
        // revision; local clarification records; artifact bindings.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS specifications (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL REFERENCES workspace_groups(id) ON DELETE CASCADE,
                home_repo_id TEXT NOT NULL,
                spec_key TEXT NOT NULL,
                seq INTEGER NOT NULL,
                title TEXT NOT NULL,
                state TEXT NOT NULL CHECK (state IN ('draft', 'clarifying',
                    'awaiting_approval', 'approved', 'superseded', 'archived')),
                current_revision INTEGER NOT NULL DEFAULT 0,
                rel_dir TEXT NOT NULL,
                archived INTEGER NOT NULL DEFAULT 0,
                missing INTEGER NOT NULL DEFAULT 0,
                requirement_count INTEGER NOT NULL DEFAULT 0,
                created_ms INTEGER NOT NULL,
                updated_ms INTEGER NOT NULL,
                UNIQUE (workspace_id, home_repo_id, rel_dir)
            );
            CREATE INDEX IF NOT EXISTS idx_specifications_workspace
                ON specifications(workspace_id, archived, updated_ms DESC);
            CREATE TABLE IF NOT EXISTS spec_revisions (
                id TEXT PRIMARY KEY,
                spec_id TEXT NOT NULL REFERENCES specifications(id) ON DELETE CASCADE,
                revision INTEGER NOT NULL,
                file TEXT NOT NULL CHECK (file IN ('spec.md', 'plan.md', 'tasks.md',
                    'acceptance.md', 'decisions.md')),
                sha256 TEXT NOT NULL,
                parent_revision INTEGER,
                created_ms INTEGER NOT NULL,
                note TEXT,
                UNIQUE (spec_id, revision)
            );
            CREATE TABLE IF NOT EXISTS requirements (
                revision_id TEXT NOT NULL REFERENCES spec_revisions(id) ON DELETE CASCADE,
                stable_key TEXT NOT NULL,
                text TEXT NOT NULL,
                priority TEXT,
                applicable INTEGER NOT NULL DEFAULT 1,
                position INTEGER NOT NULL,
                PRIMARY KEY (revision_id, stable_key)
            );
            CREATE TABLE IF NOT EXISTS acceptance_criteria (
                revision_id TEXT NOT NULL REFERENCES spec_revisions(id) ON DELETE CASCADE,
                stable_key TEXT NOT NULL,
                requirement_key TEXT,
                text TEXT NOT NULL,
                mandatory INTEGER NOT NULL DEFAULT 1,
                position INTEGER NOT NULL,
                PRIMARY KEY (revision_id, stable_key)
            );
            CREATE TABLE IF NOT EXISTS spec_clarifications (
                spec_id TEXT NOT NULL REFERENCES specifications(id) ON DELETE CASCADE,
                key TEXT NOT NULL,
                question TEXT NOT NULL,
                options TEXT NOT NULL DEFAULT '[]',
                answer TEXT,
                status TEXT NOT NULL CHECK (status IN ('open', 'answered', 'assumed', 'blocking')),
                answer_source TEXT CHECK (answer_source IN ('file', 'local')),
                updated_ms INTEGER NOT NULL,
                PRIMARY KEY (spec_id, key)
            );
            CREATE TABLE IF NOT EXISTS artifact_bindings (
                id TEXT PRIMARY KEY,
                workspace_id TEXT NOT NULL REFERENCES workspace_groups(id) ON DELETE CASCADE,
                repo_id TEXT NOT NULL,
                source_kind TEXT NOT NULL CHECK (source_kind IN ('native', 'speckit')),
                rel_path TEXT NOT NULL,
                content_hash TEXT NOT NULL,
                size_bytes INTEGER NOT NULL DEFAULT 0,
                modified_ms INTEGER NOT NULL DEFAULT 0,
                parser_version INTEGER NOT NULL,
                spec_id TEXT REFERENCES specifications(id) ON DELETE CASCADE,
                updated_ms INTEGER NOT NULL,
                UNIQUE (workspace_id, repo_id, rel_path)
            );
            CREATE INDEX IF NOT EXISTS idx_artifact_bindings_spec ON artifact_bindings(spec_id);
            CREATE INDEX IF NOT EXISTS idx_tasks_spec ON tasks(spec_id);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (15, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v16: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 16",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 16 && has_v16.is_none() {
        // Spec Kit imports (SC-05, ADR 0003 decision 5): a specification row
        // records where it came from. `speckit` rows index external files in
        // place (`rel_dir` = the original feature folder) and are read-only.
        tx.execute_batch(
            "ALTER TABLE specifications ADD COLUMN source_kind TEXT NOT NULL DEFAULT 'native'
                CHECK (source_kind IN ('native', 'speckit'));",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (16, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v17: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 17",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 17 && has_v17.is_none() {
        // Plans, revision-bound approvals and persisted stages (SC-06, ADR
        // 0003 decision 7). A plan row is one revision of a spec's plan.md
        // (hash only), written against a spec.md hash. An approval binds to
        // the exact content hash (plans: also the spec hash) and is
        // superseded, never deleted, when the file changes. Stage runs are
        // recorded from real events only.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS plans (
                id TEXT PRIMARY KEY,
                spec_id TEXT NOT NULL REFERENCES specifications(id) ON DELETE CASCADE,
                revision INTEGER NOT NULL,
                content_hash TEXT NOT NULL,
                spec_revision_hash TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL CHECK (state IN ('draft', 'analyzing', 'awaiting_approval',
                    'approved', 'stale', 'superseded')),
                state_reason TEXT,
                created_ms INTEGER NOT NULL,
                UNIQUE (spec_id, revision)
            );
            CREATE TABLE IF NOT EXISTS approvals (
                id TEXT PRIMARY KEY,
                target_kind TEXT NOT NULL CHECK (target_kind IN ('spec', 'plan')),
                target_id TEXT NOT NULL,
                fingerprint TEXT NOT NULL,
                spec_fingerprint TEXT,
                decision TEXT NOT NULL CHECK (decision IN ('approved', 'rejected')),
                note TEXT,
                decided_ms INTEGER NOT NULL,
                superseded_ms INTEGER,
                superseded_reason TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_approvals_target
                ON approvals(target_kind, target_id, decided_ms DESC);
            CREATE TRIGGER IF NOT EXISTS trg_specifications_delete_approvals
                AFTER DELETE ON specifications BEGIN
                    DELETE FROM approvals WHERE target_kind = 'spec' AND target_id = OLD.id;
                END;
            CREATE TRIGGER IF NOT EXISTS trg_plans_delete_approvals
                AFTER DELETE ON plans BEGIN
                    DELETE FROM approvals WHERE target_kind = 'plan' AND target_id = OLD.id;
                END;
            CREATE TABLE IF NOT EXISTS stage_runs (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                run_id TEXT REFERENCES task_runs(id) ON DELETE SET NULL,
                stage TEXT NOT NULL CHECK (stage IN ('specify', 'clarify', 'plan', 'tasks',
                    'analyze', 'implement', 'validate', 'review', 'converge')),
                state TEXT NOT NULL CHECK (state IN ('pending', 'running', 'completed',
                    'skipped', 'failed')),
                skipped_reason TEXT,
                sequence INTEGER NOT NULL,
                started_ms INTEGER NOT NULL,
                ended_ms INTEGER,
                UNIQUE (task_id, sequence)
            );
            CREATE INDEX IF NOT EXISTS idx_stage_runs_run ON stage_runs(run_id);
            CREATE INDEX IF NOT EXISTS idx_tasks_plan ON tasks(plan_id);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (17, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v18: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 18",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 18 && has_v18.is_none() {
        // Task -> requirement links (SC-09): which REQ keys of the task's
        // linked spec it addresses. Keys are validated against the spec's
        // current spec.md in Rust; the rows are cleared when the spec link
        // changes.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS task_requirements (
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                requirement_key TEXT NOT NULL,
                created_ms INTEGER NOT NULL,
                PRIMARY KEY (task_id, requirement_key)
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (18, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v19: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 19",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 19 && has_v19.is_none() {
        // Evidence and waivers (SC-10). An evidence row is one observed
        // result (validation command, manual note, review, CI) bound to a
        // fingerprint: the repository's tree id at the time plus the
        // spec.md hash. Coverage is derived from these rows, never stored.
        // A waiver (or not-applicable mark) binds to one spec.md hash.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS evidence (
                id TEXT PRIMARY KEY,
                spec_id TEXT NOT NULL REFERENCES specifications(id) ON DELETE CASCADE,
                task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
                criterion_key TEXT,
                requirement_key TEXT,
                repo_id TEXT NOT NULL,
                run_id TEXT REFERENCES task_runs(id) ON DELETE SET NULL,
                kind TEXT NOT NULL CHECK (kind IN ('validation_command', 'manual', 'review', 'ci')),
                command_id TEXT,
                result TEXT NOT NULL CHECK (result IN ('pass', 'fail', 'error')),
                tree_id TEXT,
                spec_revision_hash TEXT NOT NULL,
                observed_ms INTEGER NOT NULL,
                output_ref TEXT,
                note TEXT,
                recorded_by TEXT NOT NULL,
                location TEXT,
                unverified_reason TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_evidence_spec ON evidence(spec_id, observed_ms DESC);
            CREATE TABLE IF NOT EXISTS evidence_waivers (
                id TEXT PRIMARY KEY,
                spec_id TEXT NOT NULL REFERENCES specifications(id) ON DELETE CASCADE,
                requirement_key TEXT,
                criterion_key TEXT,
                kind TEXT NOT NULL DEFAULT 'waived' CHECK (kind IN ('waived', 'not_applicable')),
                reason TEXT NOT NULL,
                spec_revision_hash TEXT NOT NULL,
                created_ms INTEGER NOT NULL,
                CHECK ((requirement_key IS NULL) != (criterion_key IS NULL))
            );
            CREATE INDEX IF NOT EXISTS idx_evidence_waivers_spec ON evidence_waivers(spec_id);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (19, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v20: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 20",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 20 && has_v20.is_none() {
        // Extended review approval fingerprint (SC-11): a task-linked
        // approval also binds the spec.md and plan.md hashes and the branch
        // the commit goes to; the commit re-checks every part. Rows of
        // non-task reviews keep `task_bound = 0` and behave as before.
        tx.execute_batch(
            "ALTER TABLE review_approvals ADD COLUMN spec_revision_hash TEXT;
            ALTER TABLE review_approvals ADD COLUMN plan_revision_hash TEXT;
            ALTER TABLE review_approvals ADD COLUMN target_branch TEXT;
            ALTER TABLE review_approvals ADD COLUMN task_bound INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (20, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v21: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 21",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 21 && has_v21.is_none() {
        // Spec-driven multi-repository execution (SC-12): a W8 repository
        // row links the task run its session records; a task repository can
        // be marked out of scope with a reason; an integration review of a
        // workspace task records its findings against the task.
        tx.execute_batch(
            "ALTER TABLE workspace_orchestration_repos
                ADD COLUMN task_run_id TEXT REFERENCES task_runs(id) ON DELETE SET NULL;
            ALTER TABLE task_repos ADD COLUMN out_of_scope_reason TEXT;
            ALTER TABLE review_runs
                ADD COLUMN task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL;
            CREATE INDEX IF NOT EXISTS idx_review_runs_task ON review_runs(task_id);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (21, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v22: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 22",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 22 && has_v22.is_none() {
        // Ops links (SC-16): a pull request opened, a commit made or a CI
        // run recorded from an approved review of a task run. `url` holds
        // the commit sha for `commit` rows.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS task_links (
                id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
                kind TEXT NOT NULL CHECK (kind IN ('pull_request', 'ci_run', 'commit')),
                url TEXT NOT NULL,
                repo_id TEXT NOT NULL,
                review_run_id TEXT,
                created_ms INTEGER NOT NULL,
                UNIQUE (task_id, kind, url)
            );
            CREATE INDEX IF NOT EXISTS idx_task_links_url ON task_links(url);",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (22, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v23: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 23",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 23 && has_v23.is_none() {
        // Remote session control (ADR 0004): paired phones. Only the SHA-256
        // of each device token is stored.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS remote_devices (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                token_hash TEXT NOT NULL UNIQUE,
                scope TEXT NOT NULL CHECK (scope IN ('view', 'control')),
                created_ms INTEGER NOT NULL,
                last_seen_ms INTEGER
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (23, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    let has_v24: Option<i64> = tx
        .query_row(
            "SELECT version FROM schema_migrations WHERE version = 24",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(map_sqlite_err)?;

    if max_version >= 24 && has_v24.is_none() {
        // Actions a paired phone took (ADR 0004, RC-2). Non-secret metadata
        // only: a short redacted preview, never the full prompt.
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS remote_audit (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                created_ms INTEGER NOT NULL,
                device_id TEXT NOT NULL,
                device_name TEXT NOT NULL,
                session_id TEXT NOT NULL,
                action TEXT NOT NULL CHECK (action IN ('prompt', 'stop', 'allow', 'deny')),
                detail TEXT NOT NULL DEFAULT ''
            );",
        )
        .map_err(map_sqlite_err)?;

        tx.execute(
            "INSERT INTO schema_migrations (version, applied_at) VALUES (24, ?1)",
            params![now_ms() as i64],
        )
        .map_err(map_sqlite_err)?;
    }

    tx.commit().map_err(map_sqlite_err)?;
    Ok(())
}

const MAX_ROLE_LEN: usize = 40;
const MAX_BRANCH_LEN: usize = 200;

pub(crate) fn validate_repo_role(role: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(role) = role.map(str::trim).filter(|r| !r.is_empty()) else {
        return Ok(None);
    };
    if role.chars().count() > MAX_ROLE_LEN || role.chars().any(char::is_control) {
        return Err(AppError::InvalidInput(format!(
            "Role must be at most {MAX_ROLE_LEN} printable characters"
        )));
    }
    Ok(Some(role.to_string()))
}

/// Accepts a conservative subset of git branch names.
pub(crate) fn validate_default_branch(branch: Option<&str>) -> Result<Option<String>, AppError> {
    let Some(b) = branch.map(str::trim).filter(|b| !b.is_empty()) else {
        return Ok(None);
    };
    let ok = b.len() <= MAX_BRANCH_LEN
        && b.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
        && !b.starts_with(['-', '/', '.'])
        && !b.ends_with(['/', '.'])
        && !b.ends_with(".lock")
        && !b.contains("..")
        && !b.contains("//")
        && !b.contains("/.");
    if !ok {
        return Err(AppError::InvalidInput(format!("Invalid branch name: {b}")));
    }
    Ok(Some(b.to_string()))
}

fn row_to_server_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<ServerProfile> {
    Ok(ServerProfile {
        id: row.get(0)?,
        workspace_id: row.get(1)?,
        name: row.get(2)?,
        environment: row.get(3)?,
        host: row.get(4)?,
        port: row.get::<_, i64>(5)?.clamp(1, 65535) as u16,
        username: row.get(6)?,
        auth_mode: row.get(7)?,
        identity_file_path: row.get(8)?,
        default_remote_path: row.get(9)?,
        created_at_ms: row.get::<_, i64>(10)?.max(0) as u64,
        updated_at_ms: row.get::<_, i64>(11)?.max(0) as u64,
    })
}

fn normalize_workspace_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut prev_slash = false;
    for ch in path.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push(ch);
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    if out.len() > 1 {
        while out.ends_with('/') {
            out.pop();
        }
    }
    out
}

fn validate_group_name(name: &str) -> Result<String, AppError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 80 || trimmed.contains('\0') {
        return Err(AppError::InvalidInput(
            "Workspace name must be 1-80 characters".into(),
        ));
    }
    Ok(trimmed.to_string())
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
    fn repository_binding_crud_validation_and_cascade() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        let ws = svc
            .upsert_workspace("/tmp/gh-project", "gh-project")
            .expect("upsert ws");

        assert!(svc.get_repository_binding(&ws.id).expect("get").is_none());

        let b = svc
            .set_repository_binding(&ws.id, "rockyru", "nostd-dev", "detected")
            .expect("bind");
        assert_eq!(b.owner, "rockyru");
        let b2 = svc
            .set_repository_binding(&ws.id, "rockyru", "other.repo", "manual")
            .expect("rebind");
        let loaded = svc.get_repository_binding(&ws.id).expect("get").unwrap();
        assert_eq!(loaded.repo, "other.repo");
        assert_eq!(loaded.source, "manual");
        assert_eq!(loaded.updated_at_ms, b2.updated_at_ms);

        for (owner, repo) in [
            ("", "x"),
            ("a/b", "x"),
            ("ok", ".."),
            ("ok", "x y"),
            ("ok", "x;rm"),
        ] {
            assert!(svc
                .set_repository_binding(&ws.id, owner, repo, "manual")
                .is_err());
        }
        assert!(svc
            .set_repository_binding(&ws.id, "ok", "ok", "bogus")
            .is_err());

        svc.delete_repository_binding(&ws.id).expect("delete");
        assert!(svc.get_repository_binding(&ws.id).expect("get").is_none());

        svc.set_repository_binding(&ws.id, "rockyru", "nostd-dev", "manual")
            .expect("bind again");
        svc.remove_workspace(&ws.id).expect("remove ws");
        assert!(svc.get_repository_binding(&ws.id).expect("get").is_none());
    }

    #[test]
    fn deployment_audit_and_production_approval_gate() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        let ws = svc
            .upsert_workspace("/tmp/cicd-project", "cicd-project")
            .expect("upsert ws");

        let blocked = svc.record_deployment_action(
            &ws.id,
            &DeploymentActionInput {
                repo_slug: "rockyru/nostd".into(),
                environment: "production".into(),
                git_ref: "main".into(),
                workflow_id: Some("ci.yml".into()),
                action: "deploy".into(),
                status: "dispatched".into(),
                approved_by_user: false,
                server_id: None,
                notes: None,
            },
        );
        assert!(blocked.is_err());

        let staging = svc
            .record_deployment_action(
                &ws.id,
                &DeploymentActionInput {
                    repo_slug: "rockyru/nostd".into(),
                    environment: "staging".into(),
                    git_ref: "feat/test".into(),
                    workflow_id: Some("deploy.yml".into()),
                    action: "deploy".into(),
                    status: "dispatched".into(),
                    approved_by_user: false,
                    server_id: None,
                    notes: Some("sandbox staging deploy".into()),
                },
            )
            .expect("staging deploy");
        svc.update_deployment_status(&staging.id, "healthy", Some("smoke passed"))
            .expect("update status");

        let rollback = svc
            .record_deployment_action(
                &ws.id,
                &DeploymentActionInput {
                    repo_slug: "rockyru/nostd".into(),
                    environment: "production".into(),
                    git_ref: "v1.0.0".into(),
                    workflow_id: None,
                    action: "rollback".into(),
                    status: "rolled_back".into(),
                    approved_by_user: true,
                    server_id: None,
                    notes: Some("approved rollback".into()),
                },
            )
            .expect("approved prod rollback");
        assert!(rollback.approved_by_user);

        let list = svc.list_deployment_records(&ws.id, 10).expect("list");
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].action, "rollback");
        assert_eq!(list[1].status, "healthy");
    }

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
    fn workspace_groups_hold_repos_track_active_and_survive_group_delete() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        assert!(svc.create_workspace_group("   ").is_err());
        let g = svc
            .create_workspace_group(" PULSE Engineering ")
            .expect("create");
        assert_eq!(g.name, "PULSE Engineering");
        assert!(g.repos.is_empty() && g.active_repo_id.is_none());

        let g = svc
            .add_repo_to_workspace_group(&g.id, "/tmp/pulse-api", "pulse-api")
            .expect("add api");
        let g = svc
            .add_repo_to_workspace_group(&g.id, "/tmp/pulse-web/", "pulse-web")
            .expect("add web");
        // Re-adding is a no-op for membership.
        let g = svc
            .add_repo_to_workspace_group(&g.id, "/tmp/pulse-web", "pulse-web")
            .expect("re-add web");
        let names: Vec<_> = g.repos.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["pulse-api", "pulse-web"]);
        let api = g.repos[0].workspace_id.clone();
        let web = g.repos[1].workspace_id.clone();
        assert_eq!(g.active_repo_id.as_deref(), Some(web.as_str()));

        let g = svc
            .activate_workspace_group(&g.id, Some(&api))
            .expect("activate");
        assert_eq!(g.active_repo_id.as_deref(), Some(api.as_str()));
        assert!(svc.activate_workspace_group(&g.id, Some("nope")).is_err());

        let g = svc
            .remove_repo_from_workspace_group(&g.id, &api)
            .expect("remove");
        assert_eq!(g.active_repo_id.as_deref(), Some(web.as_str()));

        let g = svc.rename_workspace_group(&g.id, "PULSE").expect("rename");
        assert_eq!(g.name, "PULSE");

        // Removing a folder from recents drops it from groups too.
        svc.remove_workspace(&web).expect("forget web");
        let g = svc.list_workspace_groups().expect("list").remove(0);
        assert!(g.repos.is_empty() && g.active_repo_id.is_none());

        svc.delete_workspace_group(&g.id).expect("delete");
        assert!(svc.list_workspace_groups().expect("list").is_empty());
        // The repository record outlives the group.
        assert!(svc
            .list_workspaces()
            .expect("list ws")
            .iter()
            .any(|w| w.id == api));
    }

    #[test]
    fn repo_dependencies_validate_order_and_cascade() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        let g = svc.create_workspace_group("W").expect("create");
        for name in ["web", "api", "shared"] {
            svc.add_repo_to_workspace_group(&g.id, &format!("/tmp/{name}"), name)
                .expect("add");
        }
        let other = svc.create_workspace_group("Other").expect("other");
        let other = svc
            .add_repo_to_workspace_group(&other.id, "/tmp/elsewhere", "elsewhere")
            .expect("add other");
        let g = svc.list_workspace_groups().expect("list");
        let g = g.iter().find(|x| x.name == "W").unwrap().clone();
        let id = |n: &str| {
            g.repos
                .iter()
                .find(|r| r.name == n)
                .unwrap()
                .workspace_id
                .clone()
        };
        let (web, api, shared) = (id("web"), id("api"), id("shared"));
        let set = |repo: &str, deps: &[&String]| {
            svc.update_workspace_group_repo(
                &g.id,
                repo,
                &WorkspaceGroupRepoUpdate {
                    role: Some(" frontend ".into()),
                    default_branch: Some("main".into()),
                    depends_on: deps.iter().map(|s| s.to_string()).collect(),
                },
            )
        };

        let updated = set(&web, &[&api, &api]).expect("web -> api");
        let w = updated
            .repos
            .iter()
            .find(|r| r.workspace_id == web)
            .unwrap();
        assert_eq!(w.depends_on, vec![api.clone()]);
        assert_eq!(w.role.as_deref(), Some("frontend"));
        assert_eq!(w.default_branch.as_deref(), Some("main"));
        set(&api, &[&shared]).expect("api -> shared");

        let order = svc.workspace_group_dependency_order(&g.id).expect("order");
        assert_eq!(order.order, vec![shared.clone(), api.clone(), web.clone()]);
        assert_eq!(order.layers.len(), 3);

        // Cycle, self and cross-workspace dependencies are rejected unchanged.
        let err = set(&shared, &[&web]).unwrap_err().to_string();
        assert!(
            err.contains("Dependency cycle: web -> api -> shared -> web"),
            "{err}"
        );
        assert!(set(&api, &[&api])
            .unwrap_err()
            .to_string()
            .contains("itself"));
        let elsewhere = other.repos[0].workspace_id.clone();
        assert!(set(&api, &[&elsewhere]).is_err());
        assert!(svc
            .update_workspace_group_repo(
                &g.id,
                &api,
                &WorkspaceGroupRepoUpdate {
                    default_branch: Some("bad..branch".into()),
                    ..Default::default()
                },
            )
            .is_err());
        let order2 = svc.workspace_group_dependency_order(&g.id).expect("order");
        assert_eq!(order2, order);

        // Removing a repository drops edges pointing at it.
        svc.remove_repo_from_workspace_group(&g.id, &api)
            .expect("remove");
        let g2 = svc.list_workspace_groups().expect("list");
        let g2 = g2.iter().find(|x| x.id == g.id).unwrap();
        assert!(g2.repos.iter().all(|r| r.depends_on.is_empty()));
        svc.delete_workspace_group(&g.id).expect("delete");
    }

    #[test]
    fn grouped_repo_path_only_resolves_repositories_in_a_workspace() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        let loose = svc
            .upsert_workspace("/tmp/loose", "loose")
            .expect("upsert loose");
        let g = svc.create_workspace_group("W").expect("create");
        let g = svc
            .add_repo_to_workspace_group(&g.id, "/tmp/member", "member")
            .expect("add");
        let member = g.repos[0].workspace_id.clone();

        assert_eq!(
            svc.grouped_repo_path(&member).expect("lookup").as_deref(),
            Some("/tmp/member")
        );
        assert_eq!(svc.grouped_repo_path(&loose.id).expect("lookup"), None);
        assert_eq!(svc.grouped_repo_path("missing").expect("lookup"), None);

        svc.remove_repo_from_workspace_group(&g.id, &member)
            .expect("remove");
        assert_eq!(svc.grouped_repo_path(&member).expect("lookup"), None);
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
    fn workspace_list_deduplicates_double_slashes() {
        let svc = StorageService::open_in_memory().expect("in-memory db");
        {
            let conn = svc.lock_conn().expect("lock");
            conn.execute(
                "INSERT INTO workspaces (id, canonical_path, name, pinned, last_opened_ms)
                 VALUES ('id-1', '/Users/demo/dev/app', 'app', 0, 100)",
                [],
            )
            .expect("insert 1");
            conn.execute(
                "INSERT INTO workspaces (id, canonical_path, name, pinned, last_opened_ms)
                 VALUES ('id-2', '//Users/demo/dev/app', 'app', 0, 200)",
                [],
            )
            .expect("insert 2");
        }

        let list = svc.list_workspaces().expect("list");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].canonical_path, "/Users/demo/dev/app");

        let upserted = svc
            .upsert_workspace("//Users/demo/dev/other/", "other")
            .expect("upsert normalized");
        assert_eq!(upserted.canonical_path, "/Users/demo/dev/other");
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
    fn settings_saved_before_terminal_theme_still_load() {
        let old = r#"{"theme":"light","editorFontSize":13,"terminalFontSize":12,"showTerminal":true,"sidebarPanel":"explorer","lastWorkspacePath":null}"#;
        let parsed: AppSettings = serde_json::from_str(old).expect("old settings parse");
        assert_eq!(parsed.terminal_theme, "match");
        assert_eq!(parsed.theme, "light");
        assert!(parsed.agent_workflow.enabled);
        assert_eq!(parsed.agent_workflow.profile, "balanced");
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
                terminal_theme: "sepia".into(),
                agent_workflow: crate::agents::workflow::AgentWorkflowConfig {
                    profile: "unknown".into(),
                    compact_suggest_pct: 99,
                    http_max_history_messages: 400,
                    claude_fallback_model: Some("--bad-flag".into()),
                    ..Default::default()
                },
            })
            .expect("update settings");
        assert_eq!(saved.terminal_theme, "match");
        assert_eq!(saved.agent_workflow.profile, "balanced");
        assert_eq!(saved.agent_workflow.compact_suggest_pct, 95);
        assert_eq!(saved.agent_workflow.http_max_history_messages, 200);
        assert!(saved.agent_workflow.claude_fallback_model.is_none());

        assert_eq!(saved.theme, "light");
        assert_eq!(saved.editor_font_size, 24);
        assert_eq!(saved.terminal_font_size, 10);
        assert!(!saved.show_terminal);
        assert_eq!(saved.sidebar_panel, "explorer");
        assert_eq!(saved.last_workspace_path.as_deref(), Some("/tmp/my-repo"));
        assert_eq!(svc.get_settings().expect("get persisted"), saved);
    }

    #[test]
    fn server_profile_crud_validation_and_bounded_health_samples() {
        let svc = StorageService::open_in_memory().expect("in-memory db");

        let bad_host = svc.upsert_server_profile(&ServerProfileInput {
            id: None,
            workspace_id: None,
            name: "Bad".into(),
            environment: "staging".into(),
            host: "-oProxyCommand=id".into(),
            port: 22,
            username: "deploy".into(),
            auth_mode: "agent".into(),
            identity_file_path: None,
            default_remote_path: "/".into(),
        });
        assert_eq!(bad_host.unwrap_err().code(), "INVALID_PATH");

        let created = svc
            .upsert_server_profile(&ServerProfileInput {
                id: None,
                workspace_id: None,
                name: "Prod API".into(),
                environment: "production".into(),
                host: "prod-1.internal".into(),
                port: 2222,
                username: "deploy".into(),
                auth_mode: "key_path".into(),
                identity_file_path: Some("/Users/test/.ssh/id_ed25519".into()),
                default_remote_path: "/var/www/app".into(),
            })
            .expect("create server profile");

        assert_eq!(created.environment, "production");
        assert_eq!(svc.list_server_profiles(None).unwrap().len(), 1);

        // Insert 65 health samples and verify retention is capped at 60
        for i in 1..=65u64 {
            svc.record_health_sample(
                &created.id,
                &LinuxMetricsSnapshot {
                    cpu_pct: (i % 100) as f64,
                    mem_total_bytes: 1024,
                    mem_available_bytes: 512,
                    mem_free_bytes: 256,
                    uptime_secs: 100.0 + i as f64,
                    disks: Vec::new(),
                    observed_at_ms: i * 1000,
                    stale: false,
                },
            )
            .expect("record sample");
        }

        let samples = svc
            .list_health_samples(&created.id, 60)
            .expect("list samples");
        assert_eq!(samples.len(), 60);
        assert_eq!(samples[0].observed_at_ms, 65_000);
        assert_eq!(samples[59].observed_at_ms, 6_000);

        svc.delete_server_profile(&created.id)
            .expect("delete server");
        assert!(svc.list_server_profiles(None).unwrap().is_empty());
    }

    #[test]
    fn agent_conversations_upsert_list_get_delete_and_prune() {
        let svc = StorageService::open_in_memory().expect("db");
        let input = |id: &'static str, title: &'static str| AgentConversationInput {
            id,
            workspace_path: "/w",
            provider: "claude-terminal",
            remote_session_id: "00000000-0000-4000-8000-000000000001",
            profile_id: None,
            title,
            events_json: "[]",
            prompts_json: "[]",
            workdir: None,
        };
        svc.save_agent_conversation(&input("a", "First")).unwrap();
        svc.save_agent_conversation(&input("a", "First renamed"))
            .unwrap();
        let list = svc.list_agent_conversations("/w").unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "First renamed");
        assert!(svc.list_agent_conversations("/other").unwrap().is_empty());
        assert_eq!(
            svc.list_agent_conversations_in(&["/other".into(), "/w".into()])
                .unwrap()
                .len(),
            list.len()
        );
        assert!(svc.list_agent_conversations_in(&[]).unwrap().is_empty());

        let rec = svc.get_agent_conversation("a").unwrap().expect("record");
        assert_eq!(rec.workspace_path, "/w");
        assert_eq!(rec.events_json, "[]");
        assert_eq!(rec.workdir, None);

        svc.save_agent_conversation(&AgentConversationInput {
            workdir: Some("/w-wt-agent"),
            ..input("a", "First renamed")
        })
        .unwrap();
        let rec = svc.get_agent_conversation("a").unwrap().expect("record");
        assert_eq!(rec.workdir.as_deref(), Some("/w-wt-agent"));

        svc.delete_agent_conversation("a").unwrap();
        assert!(svc.get_agent_conversation("a").unwrap().is_none());

        let ids: Vec<String> = (0..MAX_SAVED_CONVERSATIONS_PER_WORKSPACE + 3)
            .map(|i| format!("c{i}"))
            .collect();
        for id in &ids {
            svc.save_agent_conversation(&AgentConversationInput {
                id,
                ..input("x", "t")
            })
            .unwrap();
        }
        assert_eq!(
            svc.list_agent_conversations("/w").unwrap().len(),
            MAX_SAVED_CONVERSATIONS_PER_WORKSPACE
        );
    }
}
