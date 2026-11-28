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

/// Runs blocking index work off the async runtime threads.
async fn blocking<T, F>(f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, AppError> + Send + 'static,
{
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| AppError::Io(format!("context index task: {e}")))?
}

/// Context cleanup after a repository or workspace was removed, detached
/// so the removal returns at once (it may wait for a running scan to stop).
pub fn cleanup_in_background(
    context: &ContextService,
    workspace_id: String,
    repo_id: Option<String>,
) {
    let ctx = context.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let res = match repo_id {
            Some(repo) => ctx.remove_repo(&workspace_id, &repo),
            None => ctx.remove_workspace(&workspace_id),
        };
        if let Err(e) = res {
            // Status calls and the next startup prune again.
            eprintln!("context index cleanup failed: {}", e.code());
        }
    });
}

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
        cleanup_in_background(&context, workspace_id.clone(), None);
        return Err(AppError::NotFound(format!("Workspace {workspace_id}")));
    };
    let members: Vec<(String, String)> = group
        .repos
        .into_iter()
        .map(|r| (r.workspace_id, r.name))
        .collect();
    let ctx = context.inner().clone();
    blocking(move || ctx.status(&workspace_id, &members)).await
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
    let ctx = context.inner().clone();
    if enabled {
        let roots = resolve_roots(&state.storage, &workspace_id, vec![repo_id])?;
        blocking(move || ctx.set_enabled(&roots[0], true)).await
    } else {
        check_member(&state.storage, &workspace_id, &repo_id)?;
        blocking(move || ctx.disable(&workspace_id, &repo_id)).await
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
    let ctx = context.inner().clone();
    blocking(move || ctx.start(&roots, rebuild.unwrap_or(false))).await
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
    let ctx = context.inner().clone();
    blocking(move || ctx.clear(&workspace_id, &repo_id)).await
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
    let ctx = context.inner().clone();
    blocking(move || {
        ctx.search(
            &workspace_id,
            &ids,
            &query,
            limit.unwrap_or(DEFAULT_SEARCH_LIMIT),
        )
    })
    .await
}

// ---------------------------------------------------------------------------
// SC-08: retrieval, packages, preview and render.

use std::collections::HashMap;
use std::path::PathBuf;

use crate::context::package::{
    self as ctx_package, ContextManifest, ContextPackagePreview, ContextPackageSummary,
};
use crate::context::retrieve::{
    ContextRequest, DiagnosticHint, RetrievalRoot, MAX_DIAGNOSTICS_PER_REPO,
};
use crate::runtime::lsp::LspManager;

const MAX_PACKAGE_ID_LEN: usize = 64;

fn check_package_id(id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > MAX_PACKAGE_ID_LEN
        || !id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        return Err(AppError::InvalidInput("Invalid context package id".into()));
    }
    Ok(())
}

/// Declared W7 edges of the request's workspace applied to its scope
/// (SC-12): `(dependents, outside)` per repository, see
/// [`crate::context::retrieve::declared_expansion`]. Empty for one repo.
pub fn declared_edges(
    storage: &StorageService,
    workspace_id: &str,
    repo_ids: &[String],
) -> (
    std::collections::BTreeMap<String, Vec<String>>,
    std::collections::BTreeMap<String, Vec<String>>,
) {
    if repo_ids.len() < 2 {
        return Default::default();
    }
    let edges: Vec<(String, String)> = storage
        .get_workspace_group(workspace_id)
        .map(|g| {
            g.repos
                .iter()
                .flat_map(|r| {
                    r.depends_on
                        .iter()
                        .map(|d| (r.workspace_id.clone(), d.clone()))
                        .collect::<Vec<_>>()
                })
                .collect()
        })
        .unwrap_or_default();
    crate::context::retrieve::declared_expansion(repo_ids, &edges)
}

/// Request roots through `resolve_scope` (membership of *this* workspace,
/// registered folder still in place), in request order.
pub fn resolve_request_roots(
    storage: &StorageService,
    req: &ContextRequest,
) -> Result<Vec<RootRef>, AppError> {
    req.validate()?;
    resolve_roots(storage, &req.workspace_id, req.repo_ids.clone())
}

/// Diagnostics already held by running LSP sessions (`None` if none
/// covers the root). Never starts a server.
fn lsp_hints(lsp: &LspManager, root: &std::path::Path) -> Option<Vec<DiagnosticHint>> {
    let covered = lsp.list_active().iter().any(|s| {
        std::fs::canonicalize(&s.workspace_root)
            .map(|p| root.starts_with(&p) || p.starts_with(root))
            .unwrap_or(false)
    });
    if !covered {
        return None;
    }
    Some(
        lsp.diagnostics_under(root, MAX_DIAGNOSTICS_PER_REPO)
            .into_iter()
            .map(|(rel, d)| DiagnosticHint {
                relative_path: rel,
                line: d.line.saturating_add(1),
                severity: d.severity,
            })
            .collect(),
    )
}

/// Repositories of a stored package that still resolve in its workspace.
fn package_roots(
    storage: &StorageService,
    m: &ContextManifest,
) -> (HashMap<String, PathBuf>, HashMap<String, String>) {
    let mut roots = HashMap::new();
    let mut names = HashMap::new();
    for id in &m.body.repo_ids {
        let scope = RepoScope {
            workspace_id: m.body.workspace_id.clone(),
            repo_ids: vec![id.clone()],
            ..Default::default()
        };
        if let Ok(resolved) = scope::resolve_scope(storage, &scope) {
            for r in resolved.repos {
                names.insert(r.id.clone(), r.name);
                roots.insert(r.id, r.canonical_root);
            }
        }
    }
    (roots, names)
}

/// Builds a context package (manifest only, no bodies) off the UI thread,
/// with the strategy's time bound; cancel with `context_index_cancel(opId)`.
#[tauri::command]
pub async fn context_retrieve(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    request: ContextRequest,
) -> Result<ContextManifest, AppError> {
    let resolved = resolve_request_roots(&state.storage, &request)?;
    let (mut dependents, mut outside) =
        declared_edges(&state.storage, &request.workspace_id, &request.repo_ids);
    let lsp = std::sync::Arc::clone(&state.lsp);
    let ctx = context.inner().clone();
    blocking(move || {
        let roots: Vec<RetrievalRoot> = resolved
            .into_iter()
            .map(|r| RetrievalRoot {
                diff_root: None,
                diagnostics: lsp_hints(&lsp, &r.canonical_root),
                declared_dependents: dependents.remove(&r.repo_id).unwrap_or_default(),
                declared_out_of_scope: outside.remove(&r.repo_id).unwrap_or_default(),
                repo_id: r.repo_id,
                canonical_root: r.canonical_root,
            })
            .collect();
        ctx.retrieve(&roots, &request)
    })
    .await
}

/// Loads a package and checks it belongs to `workspace_id` (which must exist).
async fn load_manifest(
    storage: &StorageService,
    ctx: &ContextService,
    workspace_id: &str,
    package_id: &str,
) -> Result<ContextManifest, AppError> {
    check_id("workspace", workspace_id)?;
    check_package_id(package_id)?;
    if !storage.workspace_group_exists(workspace_id)? {
        return Err(AppError::NotFound(format!("Workspace {workspace_id}")));
    }
    let ctx = ctx.clone();
    let ws = workspace_id.to_string();
    let id = package_id.to_string();
    blocking(move || ctx.package(&ws, &id)).await
}

/// Package bodies, re-validated against disk (stale, missing, denied and
/// secret items carry no body).
#[tauri::command]
pub async fn context_package_preview(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
    package_id: String,
) -> Result<ContextPackagePreview, AppError> {
    let ctx = context.inner().clone();
    let manifest = load_manifest(&state.storage, &ctx, &workspace_id, &package_id).await?;
    let (roots, _) = package_roots(&state.storage, &manifest);
    blocking(move || ctx.package_preview(&workspace_id, &package_id, &roots)).await
}

/// One Markdown text block (untrusted-data header and provenance) for a
/// composer attachment. Nothing is sent from here.
#[tauri::command]
pub async fn context_package_render(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
    package_id: String,
) -> Result<String, AppError> {
    let ctx = context.inner().clone();
    let manifest = load_manifest(&state.storage, &ctx, &workspace_id, &package_id).await?;
    let (roots, names) = package_roots(&state.storage, &manifest);
    blocking(move || {
        let preview = ctx.package_preview(&workspace_id, &package_id, &roots)?;
        Ok(ctx_package::render(&preview, &names))
    })
    .await
}

/// Newest packages of a workspace (metadata only).
#[tauri::command]
pub async fn context_package_list(
    state: State<'_, AppState>,
    context: State<'_, ContextService>,
    workspace_id: String,
) -> Result<Vec<ContextPackageSummary>, AppError> {
    check_id("workspace", &workspace_id)?;
    if !state.storage.workspace_group_exists(&workspace_id)? {
        return Err(AppError::NotFound(format!("Workspace {workspace_id}")));
    }
    let ctx = context.inner().clone();
    blocking(move || ctx.package_list(&workspace_id)).await
}

// ---------------------------------------------------------------------------
// SC-09: stage context packages for tasks.

use crate::context::retrieve::ContextStrategy;
use crate::specs::stage_context::{self, TaskStage};
use tauri::{AppHandle, Manager};

/// Builds a stage package for a task: its repositories (through
/// `resolve_scope`), mandatory spec items and task provenance in the
/// digest. Nothing is sent; render with `context_package_render`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn task_context_build(
    app: AppHandle,
    workspace_id: String,
    task_id: String,
    stage: TaskStage,
    budget_tokens: Option<usize>,
    strategy: Option<ContextStrategy>,
    op_id: Option<String>,
) -> Result<ContextManifest, AppError> {
    check_id("workspace", &workspace_id)?;
    check_id("task", &task_id)?;
    blocking(move || {
        let state = app.state::<AppState>();
        let task = state.storage.get_task(&workspace_id, &task_id)?;
        build_task_package(
            &app,
            &task,
            stage,
            budget_tokens,
            strategy.unwrap_or(ContextStrategy::Balanced),
            op_id,
        )
    })
    .await
}

/// The body of [`task_context_build`] for a loaded task (also used by the
/// review builder for its review-stage manifest, SC-11). Blocking.
pub fn build_task_package(
    app: &AppHandle,
    task: &crate::storage::TaskDetail,
    stage: TaskStage,
    budget_tokens: Option<usize>,
    strategy: ContextStrategy,
    op_id: Option<String>,
) -> Result<ContextManifest, AppError> {
    let workspace_id = task.summary.workspace_id.clone();
    {
        let state = app.state::<AppState>();
        let ctx = app.state::<ContextService>();
        let plan = stage_context::plan_task_context(
            &state.storage,
            task,
            stage,
            budget_tokens,
            strategy,
            op_id,
        )?;
        let resolved = resolve_request_roots(&state.storage, &plan.request)?;
        // Implement / review: the diff comes from the active run's session
        // worktree when it is a registered worktree of that repository.
        let mut worktrees: HashMap<String, PathBuf> = HashMap::new();
        if plan.request.include_diff {
            for run in task.runs.iter().filter(|r| r.state.is_active()) {
                let Some(sid) = run.session_id.as_deref() else {
                    continue;
                };
                let Ok(dir) = state.agents.session_workdir(sid) else {
                    continue;
                };
                if let Some(found) = stage_context::run_worktree(
                    &state.storage,
                    &workspace_id,
                    &run.repo_id,
                    std::path::Path::new(&dir),
                ) {
                    worktrees.insert(run.repo_id.clone(), found);
                }
            }
        }
        let (mut dependents, mut outside) =
            declared_edges(&state.storage, &workspace_id, &plan.request.repo_ids);
        let roots: Vec<RetrievalRoot> = resolved
            .into_iter()
            .map(|r| RetrievalRoot {
                diff_root: worktrees.remove(&r.repo_id),
                diagnostics: lsp_hints(&state.lsp, &r.canonical_root),
                declared_dependents: dependents.remove(&r.repo_id).unwrap_or_default(),
                declared_out_of_scope: outside.remove(&r.repo_id).unwrap_or_default(),
                repo_id: r.repo_id,
                canonical_root: r.canonical_root,
            })
            .collect();
        ctx.retrieve_task(
            &roots,
            &plan.request,
            &plan.spec_items,
            &plan.spec_heads,
            plan.meta,
            plan.warnings,
        )
    }
}
