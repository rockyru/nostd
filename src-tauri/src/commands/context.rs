//! Context index IPC (SC-07). Every command takes ids only; repositories are
//! resolved through `workspace::scope::resolve_scope` (or a membership check
//! for operations that never touch the folder).

use tauri::State;

use crate::commands::AppState;
use crate::context::search::{ContextSearchHit, DEFAULT_SEARCH_LIMIT, MAX_QUERY_CHARS};
use crate::context::{ContextIndexStatus, ContextService, RootRef};
use crate::error::AppError;
use crate::storage::StorageService;
use crate::workspace::scope::{self, RepoScope};

/// Frontend event carrying [`crate::context::ContextProgress`].
pub const CONTEXT_PROGRESS_EVENT: &str = "context:index-progress";
const MAX_ID_LEN: usize = 128;
const MAX_OP_ID_LEN: usize = 64;

fn check_id(kind: &str, id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > MAX_ID_LEN
        || id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput(format!("Invalid {kind} id")));
    }
    Ok(())
}

fn resolve_roots(
    storage: &StorageService,
    workspace_id: &str,
    repo_ids: Vec<String>,
) -> Result<Vec<RootRef>, AppError> {
    let resolved = scope::resolve_scope(
        storage,
        &RepoScope {
            workspace_id: workspace_id.to_string(),
            repo_ids,
            ..Default::default()
        },
    )?;
    Ok(resolved
        .repos
        .into_iter()
        .map(|r| RootRef {
            workspace_id: resolved.workspace_id.clone(),
            repo_id: r.id,
            canonical_root: r.canonical_root,
        })
        .collect())
}

/// Membership only (the folder may be gone): for disable and clear.
fn check_member(
    storage: &StorageService,
    workspace_id: &str,
    repo_id: &str,
) -> Result<(), AppError> {
    check_id("workspace", workspace_id)?;
    check_id("repository", repo_id)?;
    storage
        .group_member_repo(workspace_id, repo_id)?
        .map(|_| ())
        .ok_or_else(|| AppError::NotFound(format!("Repository {repo_id} in this workspace")))
}

/// Index state of every repository of the workspace. Rows of repositories
/// no longer in it are deleted on the way (lazy cleanup).
#[tauri::command]
pub async fn context_index_status(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
) -> Result<ContextIndexStatus, AppError> {
    check_id("workspace", &workspace_id)?;
    let Some(group) = state
        .storage
        .list_workspace_groups()?
        .into_iter()
        .find(|g| g.id == workspace_id)
    else {
        context.remove_workspace(&workspace_id)?;
        return Err(AppError::NotFound(format!("Workspace {workspace_id}")));
    };
    let members: Vec<(String, String)> = group
        .repos
        .into_iter()
        .map(|r| (r.workspace_id, r.name))
        .collect();
    context.status(&workspace_id, &members)
}

/// Opt a repository in or out. Default is off; opting in does not index.
#[tauri::command]
pub async fn context_index_enable(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
    repo_id: String,
    enabled: bool,
) -> Result<(), AppError> {
    if enabled {
        let roots = resolve_roots(&state.storage, &workspace_id, vec![repo_id])?;
        context.set_enabled(&roots[0], true)
    } else {
        check_member(&state.storage, &workspace_id, &repo_id)?;
        context.disable(&workspace_id, &repo_id)
    }
}

/// Queues a reconcile scan (or a full rebuild) of enabled repositories.
#[tauri::command]
pub async fn context_index_start(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
    repo_ids: Vec<String>,
    rebuild: Option<bool>,
) -> Result<String, AppError> {
    let roots = resolve_roots(&state.storage, &workspace_id, repo_ids)?;
    context.start(&roots, rebuild.unwrap_or(false))
}

/// `true` if the operation was running or queued.
#[tauri::command]
pub async fn context_index_cancel(
    context: State<'_, ContextService>,
    op_id: String,
) -> Result<bool, AppError> {
    if op_id.is_empty()
        || op_id.len() > MAX_OP_ID_LEN
        || !op_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err(AppError::InvalidInput("Invalid operation id".into()));
    }
    Ok(context.cancel(&op_id))
}

/// Deletes the repository's index rows and checkpoints the WAL.
#[tauri::command]
pub async fn context_index_clear(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
    repo_id: String,
) -> Result<(), AppError> {
    check_member(&state.storage, &workspace_id, &repo_id)?;
    context.clear(&workspace_id, &repo_id)
}

/// Basic BM25 search (development aid; SC-08 builds retrieval on top).
#[tauri::command]
pub async fn context_search(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
    repo_ids: Vec<String>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<ContextSearchHit>, AppError> {
    if query.chars().count() > MAX_QUERY_CHARS || query.contains('\0') {
        return Err(AppError::InvalidInput(format!(
            "Query must be at most {MAX_QUERY_CHARS} characters"
        )));
    }
    let roots = resolve_roots(&state.storage, &workspace_id, repo_ids)?;
    let ids: Vec<String> = roots.into_iter().map(|r| r.repo_id).collect();
    context.search(
        &workspace_id,
        &ids,
        &query,
        limit.unwrap_or(DEFAULT_SEARCH_LIMIT),
    )
}
