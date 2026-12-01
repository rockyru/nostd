use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Serialize;

use crate::error::AppError;
use crate::workspace::{normalize_relative, path_to_slash, MAX_FILE_BYTES};

/// Shown when a Git action targets a folder that is not a Git repository.
pub(crate) const NOT_A_GIT_REPO: &str =
    "This folder isn't a Git repository, so worktrees, review and \
commit aren't available here. Add the Git repositories inside it to the workspace instead.";

mod review;
pub use review::{
    diff_file_stats, git_commit_approved, git_review_diff, publish_approved_commit, review_tree_id,
    ReviewCommitResult, ReviewDiff, ReviewDiffScope, ReviewFileStat, ReviewPublishResult,
};

fn git_bin() -> std::path::PathBuf {
    crate::platform::resolve_git_binary()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitFileChange {
    pub relative_path: String,
    pub index_status: String,
    pub worktree_status: String,
    pub staged: bool,
    pub unstaged: bool,
    pub untracked: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusSummary {
    pub is_repo: bool,
    pub branch: Option<String>,
    pub head_sha: Option<String>,
    pub dirty: bool,
    pub ahead: u32,
    pub behind: u32,
    pub entries: Vec<GitFileChange>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitBranchInfo {
    pub name: String,
    pub head_sha: String,
    pub upstream: Option<String>,
    pub is_current: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitFileDiff {
    pub relative_path: String,
    pub staged: bool,
    pub original_content: String,
    pub modified_content: String,
    pub is_new_file: bool,
    pub is_deleted: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitWorktreeInfo {
    pub path: String,
    pub head_sha: Option<String>,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_detached: bool,
    pub is_dirty: bool,
}

pub fn validate_branch_name(name: &str) -> Result<(), AppError> {
    if name.is_empty()
        || name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.ends_with(".lock")
        || name.contains("..")
        || name.contains("@{")
        || name.contains("//")
        || name.contains('\0')
    {
        return Err(AppError::GitError(format!(
            "Invalid git branch name: {name}"
        )));
    }

    for ch in name.chars() {
        if ch.is_control()
            || ch.is_whitespace()
            || matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        {
            return Err(AppError::GitError(format!(
                "Invalid character in git branch name: {name}"
            )));
        }
    }

    Ok(())
}

pub fn sanitize_worktree_slug(branch: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in branch.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }

    let trimmed = slug.trim_matches('-');
    let capped: String = trimmed.chars().take(48).collect();
    let final_slug = capped.trim_matches('-');
    if final_slug.is_empty() {
        "worktree".to_string()
    } else {
        final_slug.to_string()
    }
}

pub fn git_status(root: &Path) -> Result<GitStatusSummary, AppError> {
    if !is_inside_work_tree(root)? {
        return Ok(GitStatusSummary {
            is_repo: false,
            branch: None,
            head_sha: None,
            dirty: false,
            ahead: 0,
            behind: 0,
            entries: Vec::new(),
        });
    }

    let out = run_git(root, &["status", "--porcelain=v2", "--branch", "-z"])?;
    parse_porcelain_v2(&out.stdout)
}

pub fn git_branches(root: &Path) -> Result<Vec<GitBranchInfo>, AppError> {
    if !is_inside_work_tree(root)? {
        return Ok(Vec::new());
    }

    let out = run_git(
        root,
        &[
            "for-each-ref",
            "--format=%(HEAD)%09%(refname:short)%09%(objectname:short)%09%(upstream:short)",
            "refs/heads",
        ],
    )?;

    let text = String::from_utf8_lossy(&out.stdout);
    let mut branches = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            continue;
        }
        let upstream = parts
            .get(3)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        branches.push(GitBranchInfo {
            is_current: parts[0].trim() == "*",
            name: parts[1].to_string(),
            head_sha: parts[2].to_string(),
            upstream,
        });
    }

    Ok(branches)
}

pub fn git_file_diff(
    root: &Path,
    relative_path: &str,
    staged: bool,
) -> Result<GitFileDiff, AppError> {
    if !is_inside_work_tree(root)? {
        return Err(AppError::GitError(NOT_A_GIT_REPO.into()));
    }

    let canonical_root = fs::canonicalize(root)?;
    let norm = normalize_relative(relative_path)?;
    let slash_path = path_to_slash(&norm);

    let (original_opt, modified_opt) = if staged {
        let head_spec = format!("HEAD:{slash_path}");
        let index_spec = format!(":0:{slash_path}");
        let orig = read_git_object_text(&canonical_root, &head_spec, &slash_path)?;
        let modi = read_git_object_text(&canonical_root, &index_spec, &slash_path)?;
        (orig, modi)
    } else {
        let index_spec = format!(":0:{slash_path}");
        let index_content = read_git_object_text(&canonical_root, &index_spec, &slash_path)?;
        let orig = match index_content {
            Some(c) => Some(c),
            None => {
                read_git_object_text(&canonical_root, &format!("HEAD:{slash_path}"), &slash_path)?
            }
        };
        let worktree_content = read_worktree_text(&canonical_root, &norm, &slash_path)?;
        (orig, worktree_content)
    };

    let is_new_file = original_opt.is_none() && modified_opt.is_some();
    let is_deleted = original_opt.is_some() && modified_opt.is_none();

    Ok(GitFileDiff {
        relative_path: slash_path,
        staged,
        original_content: original_opt.unwrap_or_default(),
        modified_content: modified_opt.unwrap_or_default(),
        is_new_file,
        is_deleted,
    })
}

pub fn git_worktrees(root: &Path) -> Result<Vec<GitWorktreeInfo>, AppError> {
    if !is_inside_work_tree(root)? {
        return Ok(Vec::new());
    }

    let out = run_git(root, &["worktree", "list", "--porcelain"])?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut worktrees = Vec::new();
    let mut current: Option<GitWorktreeInfo> = None;
    let mut prunable = std::collections::HashSet::new();

    for raw_line in text.lines() {
        let line = raw_line.trim_end();
        if line.is_empty() {
            if let Some(wt) = current.take() {
                worktrees.push(wt);
            }
            continue;
        }
        if let Some(path_str) = line.strip_prefix("worktree ") {
            if let Some(wt) = current.take() {
                worktrees.push(wt);
            }
            let canon = fs::canonicalize(path_str)
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|_| path_str.to_string());
            current = Some(GitWorktreeInfo {
                path: canon,
                head_sha: None,
                branch: None,
                is_main: worktrees.is_empty(),
                is_detached: false,
                is_dirty: false,
            });
        } else if let Some(wt) = current.as_mut() {
            if let Some(sha) = line.strip_prefix("HEAD ") {
                wt.head_sha = Some(sha.chars().take(8).collect());
            } else if let Some(branch_ref) = line.strip_prefix("branch ") {
                let short = branch_ref
                    .strip_prefix("refs/heads/")
                    .unwrap_or(branch_ref)
                    .to_string();
                wt.branch = Some(short);
            } else if line == "detached" {
                wt.is_detached = true;
            } else if line == "prunable" || line.starts_with("prunable ") {
                prunable.insert(wt.path.clone());
            }
        }
    }

    if let Some(wt) = current.take() {
        worktrees.push(wt);
    }

    // Stale entries (folder deleted or its `.git` link gone) are not usable
    // worktrees; `git status` fails in them, so leave them out.
    worktrees.retain(|w| w.is_main || !prunable.contains(&w.path));

    for wt in &mut worktrees {
        // One broken worktree must not fail the whole listing (and with it
        // every agent session start in this repository).
        wt.is_dirty = check_worktree_dirty(Path::new(&wt.path)).unwrap_or(false);
    }

    Ok(worktrees)
}

pub fn git_worktree_create(
    root: &Path,
    branch_name: &str,
    create_branch: bool,
    base_ref: Option<&str>,
) -> Result<GitWorktreeInfo, AppError> {
    if !is_inside_work_tree(root)? {
        return Err(AppError::GitError(NOT_A_GIT_REPO.into()));
    }

    validate_branch_name(branch_name)?;
    let check_ref = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["check-ref-format", "--branch", branch_name])
        .output()
        .map_err(|e| AppError::GitError(format!("Failed running git check-ref-format: {e}")))?;
    if !check_ref.status.success() {
        return Err(AppError::GitError(format!(
            "Invalid git branch name '{branch_name}'"
        )));
    }

    if let Some(base) = base_ref.map(str::trim).filter(|s| !s.is_empty()) {
        validate_branch_name(base)?;
    }

    let canonical_root = fs::canonicalize(root)?;
    let parent = canonical_root.parent().ok_or_else(|| {
        AppError::GitError("Repository has no parent directory for worktree".into())
    })?;
    let repo_name = canonical_root
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("repo");

    let slug = sanitize_worktree_slug(branch_name);
    let target = parent.join(format!("{repo_name}-wt-{slug}"));
    if target.exists() {
        return Err(AppError::GitError(format!(
            "Target worktree directory already exists: {}",
            target.display()
        )));
    }

    let target_str = target.to_string_lossy().to_string();
    let mut args = vec!["worktree", "add"];
    if create_branch {
        args.push("-b");
        args.push(branch_name);
        args.push("--");
        args.push(&target_str);
        if let Some(base) = base_ref.map(str::trim).filter(|s| !s.is_empty()) {
            args.push(base);
        }
    } else {
        args.push("--");
        args.push(&target_str);
        args.push(branch_name);
    }

    run_git(&canonical_root, &args)?;
    let target_canon = fs::canonicalize(&target).unwrap_or_else(|_| target.clone());
    let target_canon_str = target_canon.to_string_lossy().to_string();
    let found = git_worktrees(&canonical_root).and_then(|all| {
        all.into_iter()
            .find(|w| w.path == target_canon_str)
            .ok_or_else(|| {
                AppError::GitError("Created worktree not found in git worktree list".into())
            })
    });
    if found.is_err() {
        // Undo the just-created checkout (and branch) so a failed create
        // leaves nothing behind. Nothing has been written into it yet.
        let _ = run_git(
            &canonical_root,
            &["worktree", "remove", "--force", "--", &target_str],
        );
        if create_branch {
            let _ = run_git(&canonical_root, &["branch", "-D", "--", branch_name]);
        }
    }
    found
}

/// Creates an isolated worktree for an agent session on a fresh
/// `nostd/agent-<id>` branch based on the current HEAD.
pub fn create_agent_session_worktree(
    root: &Path,
    short_id: &str,
) -> Result<GitWorktreeInfo, AppError> {
    let clean: String = short_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect::<String>()
        .to_ascii_lowercase();
    if clean.is_empty() {
        return Err(AppError::GitError("Invalid agent session id".into()));
    }
    git_worktree_create(root, &format!("nostd/agent-{clean}"), true, None)
}

/// Checks out a GitHub pull request into its own worktree on a local
/// `nostd/pr-<number>` branch, fetched read-only from `origin`'s
/// `pull/<number>/head` ref. Reuses the worktree if it already exists.
pub fn worktree_for_pull(root: &Path, number: u64) -> Result<GitWorktreeInfo, AppError> {
    if number == 0 {
        return Err(AppError::GitError("Invalid pull request number".into()));
    }
    if !is_inside_work_tree(root)? {
        return Err(AppError::GitError(NOT_A_GIT_REPO.into()));
    }
    let branch = format!("nostd/pr-{number}");
    if let Some(existing) = git_worktrees(root)?
        .into_iter()
        .find(|w| !w.is_main && w.branch.as_deref() == Some(branch.as_str()))
    {
        return Ok(existing);
    }
    let refspec = format!("+refs/pull/{number}/head:refs/heads/{branch}");
    run_git(root, &["fetch", "--no-tags", "origin", &refspec])?;
    git_worktree_create(root, &branch, false, None)
}

/// Returns the registered, non-main worktree of `root` at `workdir`, if any.
/// Used to verify a saved session's worktree before resuming in it.
pub fn registered_linked_worktree(
    root: &Path,
    workdir: &Path,
) -> Result<Option<GitWorktreeInfo>, AppError> {
    let Ok(canon) = fs::canonicalize(workdir) else {
        return Ok(None);
    };
    let canon_str = canon.to_string_lossy().to_string();
    Ok(git_worktrees(root)?
        .into_iter()
        .find(|w| !w.is_main && w.path == canon_str))
}

/// Resolves a directory an agent may work in: the workspace root itself or a
/// registered linked worktree of it. Anything else (an arbitrary directory, a
/// missing path) is `None`.
pub fn allowed_agent_dir(root: &Path, dir: &Path) -> Result<Option<PathBuf>, AppError> {
    if let (Ok(r), Ok(d)) = (fs::canonicalize(root), fs::canonicalize(dir)) {
        if r == d {
            return Ok(Some(root.to_path_buf()));
        }
    }
    Ok(registered_linked_worktree(root, dir)?.map(|wt| PathBuf::from(wt.path)))
}

pub fn git_worktree_remove(root: &Path, worktree_path: &str) -> Result<(), AppError> {
    if !is_inside_work_tree(root)? {
        return Err(AppError::GitError(NOT_A_GIT_REPO.into()));
    }

    let candidate_canon = fs::canonicalize(worktree_path)
        .map_err(|_| AppError::NotFound(format!("Worktree path not found: {worktree_path}")))?;
    let candidate_str = candidate_canon.to_string_lossy().to_string();

    let worktrees = git_worktrees(root)?;
    let target = worktrees
        .iter()
        .find(|w| w.path == candidate_str)
        .ok_or_else(|| {
            AppError::GitError(format!(
                "Path is not a registered worktree of this repository: {candidate_str}"
            ))
        })?;

    if target.is_main {
        return Err(AppError::GitError(
            "Refusing to remove the main repository worktree".into(),
        ));
    }

    if check_worktree_dirty(&candidate_canon)? {
        return Err(AppError::GitDirtyWorktree(candidate_str));
    }

    run_git(root, &["worktree", "remove", "--", &candidate_str])?;
    Ok(())
}

/// A worktree of one repository, as shown per repository in Source Control (W6).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepoWorktreeInfo {
    pub path: String,
    pub branch: Option<String>,
    pub is_main: bool,
    /// Created by nostd for an agent session (`<repo>-wt-*`, linked, not main).
    pub is_agent: bool,
    /// A live agent session currently runs in this worktree.
    pub in_use: bool,
    pub is_dirty: bool,
}

fn is_agent_worktree(root: &Path, wt: &GitWorktreeInfo) -> bool {
    if wt.is_main {
        return false;
    }
    let Ok(canon_root) = fs::canonicalize(root) else {
        return false;
    };
    let (Some(repo_name), Some(parent)) = (
        canon_root.file_name().and_then(|n| n.to_str()),
        canon_root.parent(),
    ) else {
        return false;
    };
    let wt_path = Path::new(&wt.path);
    wt_path.parent() == Some(parent)
        && wt_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(&format!("{repo_name}-wt-")))
}

fn workdir_in_use(wt_path: &str, active_workdirs: &[String]) -> bool {
    active_workdirs.iter().any(|w| {
        w == wt_path
            || fs::canonicalize(w)
                .map(|c| c.to_string_lossy() == wt_path)
                .unwrap_or(false)
    })
}

/// Worktrees of `root`, flagged with agent ownership and live-session use.
pub fn repo_worktrees(
    root: &Path,
    active_workdirs: &[String],
) -> Result<Vec<RepoWorktreeInfo>, AppError> {
    Ok(git_worktrees(root)?
        .into_iter()
        .map(|wt| RepoWorktreeInfo {
            is_agent: is_agent_worktree(root, &wt),
            in_use: workdir_in_use(&wt.path, active_workdirs),
            path: wt.path,
            branch: wt.branch,
            is_main: wt.is_main,
            is_dirty: wt.is_dirty,
        })
        .collect())
}

/// Removes an agent worktree of `root` only when it is clean and no live
/// session uses it. Never forces: dirty work is always kept.
pub fn remove_agent_worktree(
    root: &Path,
    worktree_path: &str,
    active_workdirs: &[String],
) -> Result<(), AppError> {
    let canon = fs::canonicalize(worktree_path)
        .map_err(|_| AppError::NotFound(format!("Worktree path not found: {worktree_path}")))?;
    let canon_str = canon.to_string_lossy().to_string();
    let wt = repo_worktrees(root, active_workdirs)?
        .into_iter()
        .find(|w| w.path == canon_str)
        .ok_or_else(|| {
            AppError::GitError(format!(
                "Path is not a registered worktree of this repository: {canon_str}"
            ))
        })?;
    if !wt.is_agent {
        return Err(AppError::GitError(
            "Only agent worktrees can be removed here".into(),
        ));
    }
    if wt.in_use {
        return Err(AppError::GitError(
            "Worktree is in use by a running agent session".into(),
        ));
    }
    if wt.is_dirty {
        return Err(AppError::GitDirtyWorktree(canon_str));
    }
    git_worktree_remove(root, &canon_str)
}

/// Trimmed stdout of a successful git command, or `None`.
fn git_stdout(root: &Path, args: &[&str]) -> Option<String> {
    let out = run_git(root, args).ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// True when a clean merge of `commit` into HEAD yields HEAD's own tree, i.e.
/// every change on `commit` is already in HEAD (squash- or rebase-merged).
/// Conflicts or any difference mean false.
fn content_already_in_head(root: &Path, commit: &str) -> bool {
    let Some(head_tree) = git_stdout(root, &["rev-parse", "HEAD^{tree}"]) else {
        return false;
    };
    let Some(merged) = git_stdout(root, &["merge-tree", "--write-tree", "HEAD", commit]) else {
        return false;
    };
    merged.lines().next() == Some(head_tree.as_str())
}

/// Directory and file names that only hold rebuildable output (dependencies,
/// build products, caches). Ignored files anywhere else may be the only copy
/// of something (`.env.local`, a local database).
const REBUILDABLE_IGNORED: &[&str] = &[
    "node_modules",
    "target",
    "dist",
    "build",
    "out",
    "coverage",
    ".next",
    ".nuxt",
    ".output",
    ".svelte-kit",
    ".astro",
    ".vite",
    ".turbo",
    ".cache",
    ".parcel-cache",
    ".gradle",
    ".venv",
    "venv",
    "__pycache__",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".DS_Store",
];

fn is_rebuildable_ignored(path: &str) -> bool {
    path.split('/').any(|part| {
        REBUILDABLE_IGNORED.contains(&part)
            || part.ends_with(".pyc")
            || part.ends_with(".tsbuildinfo")
    })
}

/// True when the worktree holds git-ignored files outside rebuildable output.
/// `git status` does not report them and `git worktree remove` deletes them.
/// A failed listing counts as true, so the worktree is kept.
fn has_ignored_local_files(wt_path: &Path) -> bool {
    let Ok(out) = run_git(
        wt_path,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ],
    ) else {
        return true;
    };
    String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|p| !p.is_empty())
        .any(|p| !is_rebuildable_ignored(p))
}

/// Removes an agent worktree of `root` when nothing in it can be lost: it
/// belongs to nostd (`<repo>-wt-*`), no live session uses it, it has no
/// uncommitted changes and no git-ignored files other than rebuildable output
/// (dependencies, build products, caches), and its branch's content is
/// already in `root`'s current HEAD (ancestor, or squash/rebase-merged). The
/// branch ref is then
/// deleted only if it still points at the checked tip.
/// Returns `Ok(true)` when removed, `Ok(false)` when kept or not an agent
/// worktree of `root`.
pub fn prune_merged_agent_worktree(
    root: &Path,
    worktree_path: &str,
    active_workdirs: &[String],
) -> Result<bool, AppError> {
    let Ok(canon) = fs::canonicalize(worktree_path) else {
        return Ok(false);
    };
    let canon_str = canon.to_string_lossy().to_string();
    let Some(wt) = repo_worktrees(root, active_workdirs)?
        .into_iter()
        .find(|w| w.path == canon_str)
    else {
        return Ok(false);
    };
    if !wt.is_agent || wt.in_use || wt.is_dirty {
        return Ok(false);
    }
    let Some(branch) = wt.branch.clone() else {
        return Ok(false);
    };
    // The branch tip, pinned so the branch is only deleted if it did not move.
    let Some(tip) = git_stdout(
        root,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    ) else {
        return Ok(false);
    };
    // Exit 0: the branch tip is an ancestor of HEAD (merged or no new commits).
    let ancestor = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["merge-base", "--is-ancestor", &tip, "HEAD"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    // Squash or rebase merges: the branch's content is already in HEAD when
    // merging it would leave HEAD's tree unchanged.
    if !ancestor && !content_already_in_head(root, &tip) {
        return Ok(false);
    }
    // `git worktree remove` deletes ignored files without asking.
    if has_ignored_local_files(&canon) {
        return Ok(false);
    }
    git_worktree_remove(root, &canon_str)?;
    // `update-ref` with the expected old value: no-op if the branch moved.
    // Safe without `branch -d` because the checks above prove its content is in HEAD.
    let _ = run_git(
        root,
        &["update-ref", "-d", &format!("refs/heads/{branch}"), &tip],
    );
    Ok(true)
}

/// Prunes every agent worktree of `root` that `prune_merged_agent_worktree`
/// considers safe to remove. Returns the removed paths.
pub fn prune_merged_agent_worktrees(root: &Path, active_workdirs: &[String]) -> Vec<String> {
    let Ok(all) = repo_worktrees(root, active_workdirs) else {
        return Vec::new();
    };
    all.into_iter()
        .filter(|w| w.is_agent)
        .filter(|w| prune_merged_agent_worktree(root, &w.path, active_workdirs).unwrap_or(false))
        .map(|w| w.path)
        .collect()
}

/// GitHub `owner/repo` parsed from a workspace's `origin` remote.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GitHubRepoSlug {
    pub owner: String,
    pub repo: String,
}

/// Detects the GitHub repository for `origin`. Returns `None` when the
/// workspace is not a git repo, has no `origin`, or `origin` is not github.com.
/// Never returns or logs the raw remote URL (it may embed credentials).
pub fn detect_github_repo_slug(root: &Path) -> Result<Option<GitHubRepoSlug>, AppError> {
    if !is_inside_work_tree(root)? {
        return Ok(None);
    }
    let out = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["remote", "get-url", "origin"])
        .output()
        .map_err(|e| AppError::GitError(format!("Failed running git: {e}")))?;
    if !out.status.success() {
        return Ok(None);
    }
    let url = String::from_utf8_lossy(&out.stdout);
    Ok(parse_github_remote_url(url.trim()))
}

/// Parses `https://[user@]github.com/o/r(.git)`, `ssh://git@github.com[:22]/o/r(.git)`
/// and `git@github.com:o/r(.git)`. Any other host yields `None`.
pub fn parse_github_remote_url(url: &str) -> Option<GitHubRepoSlug> {
    let path = if let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("ssh://"))
    {
        let (authority, path) = rest.split_once('/')?;
        let host = authority.rsplit('@').next()?;
        let host = host.split(':').next()?;
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    } else {
        let rest = url.strip_prefix("git@")?;
        let (host, path) = rest.split_once(':')?;
        if !host.eq_ignore_ascii_case("github.com") {
            return None;
        }
        path
    };

    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let owner = parts.next()?;
    let repo = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    crate::storage::validate_repo_slug_part("owner", owner).ok()?;
    crate::storage::validate_repo_slug_part("repository", repo).ok()?;
    Some(GitHubRepoSlug {
        owner: owner.to_string(),
        repo: repo.to_string(),
    })
}

fn is_inside_work_tree(root: &Path) -> Result<bool, AppError> {
    let out = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map_err(|e| AppError::GitError(format!("Failed running git: {e}")))?;

    Ok(out.status.success() && String::from_utf8_lossy(&out.stdout).trim() == "true")
}

/// The commit `rev` resolves to in `root` (`None`: unknown, not a commit, or
/// an option-looking value). Read-only.
pub fn resolve_commit(root: &Path, rev: &str) -> Option<String> {
    let rev = rev.trim();
    if rev.is_empty()
        || rev.starts_with('-')
        || rev.len() > 256
        || rev.chars().any(char::is_control)
    {
        return None;
    }
    let spec = format!("{rev}^{{commit}}");
    let out = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["rev-parse", "--verify", "--quiet", &spec])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!sha.is_empty() && sha.chars().all(|c| c.is_ascii_hexdigit())).then_some(sha)
}

/// The branch a commit in `dir` goes to: `refs/heads/<name>`, or
/// `detached` when HEAD is detached. Read-only.
pub fn commit_target_ref(dir: &Path) -> Result<String, AppError> {
    let out = run_git(dir, &["branch", "--show-current"])?;
    let b = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok(if b.is_empty() {
        "detached".into()
    } else {
        format!("refs/heads/{b}")
    })
}

/// Canonical top-level directory of the work tree containing `dir`
/// (`git rev-parse --show-toplevel`), or `None` outside any work tree.
pub fn work_tree_toplevel(dir: &Path) -> Result<Option<PathBuf>, AppError> {
    let out = Command::new(git_bin())
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .map_err(|e| AppError::GitError(format!("Failed running git: {e}")))?;
    if !out.status.success() {
        return Ok(None);
    }
    let top = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if top.is_empty() {
        return Ok(None);
    }
    Ok(fs::canonicalize(top).ok())
}

fn check_worktree_dirty(wt_path: &Path) -> Result<bool, AppError> {
    let out = Command::new(git_bin())
        .current_dir(wt_path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["status", "--porcelain=v1"])
        .output()
        .map_err(|e| AppError::GitError(format!("Failed checking worktree status: {e}")))?;

    if !out.status.success() {
        return Err(AppError::GitError(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    Ok(!String::from_utf8_lossy(&out.stdout).trim().is_empty())
}

fn run_git(root: &Path, args: &[&str]) -> Result<std::process::Output, AppError> {
    let out = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(args)
        .output()
        .map_err(|e| AppError::GitError(format!("Failed executing git: {e}")))?;

    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(AppError::GitError(if stderr.is_empty() {
            format!("git {:?} exited with {:?}", args, out.status.code())
        } else {
            stderr
        }));
    }

    Ok(out)
}

fn read_git_object_text(
    root: &Path,
    rev_spec: &str,
    display_path: &str,
) -> Result<Option<String>, AppError> {
    let out = Command::new(git_bin())
        .current_dir(root)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args(["show", rev_spec])
        .output()
        .map_err(|e| AppError::GitError(format!("Failed running git show: {e}")))?;

    if !out.status.success() {
        return Ok(None);
    }

    if out.stdout.len() as u64 > MAX_FILE_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_FILE_BYTES,
            actual_bytes: out.stdout.len() as u64,
        });
    }

    if out.stdout.contains(&0) {
        return Err(AppError::BinaryOrInvalidUtf8(display_path.to_string()));
    }

    let text = String::from_utf8(out.stdout)
        .map_err(|_| AppError::BinaryOrInvalidUtf8(display_path.to_string()))?;
    Ok(Some(text))
}

fn read_worktree_text(
    canonical_root: &Path,
    clean_rel: &Path,
    display_path: &str,
) -> Result<Option<String>, AppError> {
    let candidate = canonical_root.join(clean_rel);
    match fs::symlink_metadata(&candidate) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(AppError::Io(err.to_string())),
    }

    let canon = fs::canonicalize(&candidate)?;
    if !canon.starts_with(canonical_root) {
        return Err(AppError::PathEscape(display_path.to_string()));
    }

    let meta = fs::metadata(&canon)?;
    if !meta.is_file() {
        return Ok(None);
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_FILE_BYTES,
            actual_bytes: meta.len(),
        });
    }

    let bytes = fs::read(&canon)?;
    if bytes.contains(&0) {
        return Err(AppError::BinaryOrInvalidUtf8(display_path.to_string()));
    }

    let text = String::from_utf8(bytes)
        .map_err(|_| AppError::BinaryOrInvalidUtf8(display_path.to_string()))?;
    Ok(Some(text))
}

fn parse_porcelain_v2(raw: &[u8]) -> Result<GitStatusSummary, AppError> {
    let mut branch: Option<String> = None;
    let mut head_sha: Option<String> = None;
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut entries = Vec::new();
    let mut seen_paths = HashSet::new();

    let records: Vec<&[u8]> = raw.split(|b| *b == 0).filter(|r| !r.is_empty()).collect();
    let mut idx = 0usize;

    while idx < records.len() {
        let rec = String::from_utf8_lossy(records[idx]);
        if let Some(rest) = rec.strip_prefix("# ") {
            if let Some(head) = rest.strip_prefix("branch.head ") {
                if head != "(detached)" {
                    branch = Some(head.to_string());
                }
            } else if let Some(oid) = rest.strip_prefix("branch.oid ") {
                if oid != "(initial)" {
                    head_sha = Some(oid.chars().take(8).collect());
                }
            } else if let Some(ab) = rest.strip_prefix("branch.ab ") {
                for part in ab.split_whitespace() {
                    if let Some(a) = part.strip_prefix('+') {
                        ahead = a.parse::<u32>().unwrap_or(0);
                    } else if let Some(b) = part.strip_prefix('-') {
                        behind = b.parse::<u32>().unwrap_or(0);
                    }
                }
            }
            idx += 1;
            continue;
        }

        if rec.starts_with("1 ") || rec.starts_with("u ") {
            let fields: Vec<&str> = rec.splitn(9, ' ').collect();
            if fields.len() >= 9 {
                let xy = fields[1];
                let path = fields[8].to_string();
                push_entry(&mut entries, &mut seen_paths, path, xy);
            }
            idx += 1;
        } else if rec.starts_with("2 ") {
            let fields: Vec<&str> = rec.splitn(10, ' ').collect();
            if fields.len() >= 10 {
                let xy = fields[1];
                let path = fields[9].to_string();
                push_entry(&mut entries, &mut seen_paths, path, xy);
            }
            // Rename/copy records carry an extra NUL-separated origPath record.
            idx += 2;
        } else if let Some(path) = rec.strip_prefix("? ") {
            push_entry(&mut entries, &mut seen_paths, path.to_string(), "??");
            idx += 1;
        } else {
            idx += 1;
        }
    }

    let dirty = !entries.is_empty();
    Ok(GitStatusSummary {
        is_repo: true,
        branch,
        head_sha,
        dirty,
        ahead,
        behind,
        entries,
    })
}

fn push_entry(
    entries: &mut Vec<GitFileChange>,
    seen: &mut HashSet<String>,
    path: String,
    xy: &str,
) {
    if !seen.insert(path.clone()) {
        return;
    }
    let mut chars = xy.chars();
    let x = chars.next().unwrap_or('.');
    let y = chars.next().unwrap_or('.');
    let untracked = x == '?' && y == '?';
    let staged = !untracked && x != '.';
    let unstaged = !untracked && y != '.';

    entries.push(GitFileChange {
        relative_path: path,
        index_status: x.to_string(),
        worktree_status: y.to_string(),
        staged,
        unstaged,
        untracked,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn parses_github_remote_urls() {
        let want = Some(GitHubRepoSlug {
            owner: "rockyru".into(),
            repo: "nostd-dev".into(),
        });
        for url in [
            "https://github.com/rockyru/nostd-dev.git",
            "https://github.com/rockyru/nostd-dev",
            "https://github.com/rockyru/nostd-dev/",
            "https://x-access-token@github.com/rockyru/nostd-dev.git",
            "https://user:secret@github.com/rockyru/nostd-dev.git",
            "https://github.com:443/rockyru/nostd-dev.git",
            "ssh://git@github.com/rockyru/nostd-dev.git",
            "ssh://git@github.com:22/rockyru/nostd-dev",
            "git@github.com:rockyru/nostd-dev.git",
            "git@GitHub.com:rockyru/nostd-dev",
        ] {
            assert_eq!(parse_github_remote_url(url), want, "{url}");
        }
        for url in [
            "https://gitlab.com/rockyru/nostd-dev.git",
            "https://github.com.evil.io/rockyru/nostd-dev",
            "git@bitbucket.org:rockyru/nostd-dev.git",
            "https://github.com/rockyru",
            "https://github.com/rockyru/nostd-dev/extra",
            "https://github.com/rock yru/repo",
            "/local/path/repo",
            "file:///tmp/repo",
            "",
        ] {
            assert_eq!(parse_github_remote_url(url), None, "{url}");
        }
    }

    #[test]
    fn detects_slug_from_origin_remote() {
        let dir = tempdir().expect("tempdir");
        git_cmd(dir.path(), &["init", "-q"]);
        assert!(detect_github_repo_slug(dir.path())
            .expect("detect no origin")
            .is_none());
        git_cmd(
            dir.path(),
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:rockyru/nostd-dev.git",
            ],
        );
        let slug = detect_github_repo_slug(dir.path())
            .expect("detect")
            .expect("slug");
        assert_eq!(slug.owner, "rockyru");
        assert_eq!(slug.repo, "nostd-dev");
    }

    #[test]
    fn agent_dir_accepts_workspace_root_and_linked_worktrees_only() {
        let repo = tempdir().expect("tempdir");
        let root = repo.path();
        git_cmd(root, &["init", "-q"]);
        git_cmd(root, &["commit", "-q", "--allow-empty", "-m", "init"]);

        // A session running in the main checkout (the review bug).
        let got = allowed_agent_dir(root, root)
            .expect("root")
            .expect("allowed");
        assert_eq!(got, root);

        let wt_parent = tempdir().expect("tempdir");
        let wt = wt_parent.path().join("wt");
        git_cmd(
            root,
            &["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()],
        );
        assert!(allowed_agent_dir(root, &wt).expect("wt").is_some());

        let other = tempdir().expect("tempdir");
        assert!(allowed_agent_dir(root, other.path())
            .expect("other")
            .is_none());
        assert!(allowed_agent_dir(root, &root.join("missing"))
            .expect("missing")
            .is_none());
    }

    fn git_cmd(dir: &Path, args: &[&str]) {
        let out = Command::new(git_bin())
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .args([
                "-c",
                "user.name=nostd-test",
                "-c",
                "user.email=test@nostd.local",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn non_git_dir_returns_is_repo_false() {
        let dir = tempdir().expect("tempdir");
        assert!(detect_github_repo_slug(dir.path())
            .expect("detect")
            .is_none());
        let summary = git_status(dir.path()).expect("status");
        assert!(!summary.is_repo);
        assert!(git_branches(dir.path()).expect("branches").is_empty());
        assert!(git_worktrees(dir.path()).expect("worktrees").is_empty());
    }

    #[test]
    fn stale_worktree_with_missing_git_link_does_not_block_new_sessions() {
        let container = tempdir().expect("container");
        let repo = container.path().join("stale-repo");
        fs::create_dir_all(&repo).expect("create repo dir");
        git_cmd(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "hello\n").expect("write README");
        git_cmd(&repo, &["add", "README.md"]);
        git_cmd(&repo, &["commit", "-m", "initial commit"]);

        // A worktree whose folder survives but whose `.git` link was deleted
        // (e.g. a cleaned-up scratch checkout): `git status` fails inside it.
        let stale = container.path().join("stale-wt");
        git_cmd(
            &repo,
            &["worktree", "add", "-b", "stale", stale.to_str().unwrap()],
        );
        fs::remove_file(stale.join(".git")).expect("remove .git link");

        let listed = git_worktrees(&repo).expect("listing tolerates stale worktree");
        assert!(listed.iter().all(|w| !w.path.ends_with("stale-wt")));

        let wt = create_agent_session_worktree(&repo, "stale001").expect("agent worktree");
        assert_eq!(wt.branch.as_deref(), Some("nostd/agent-stale001"));
    }

    #[test]
    fn fresh_agent_worktree_is_undone_when_its_session_fails_to_start() {
        let container = tempdir().expect("container");
        let repo = container.path().join("undo-repo");
        fs::create_dir_all(&repo).expect("create repo dir");
        git_cmd(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "hello\n").expect("write README");
        git_cmd(&repo, &["add", "README.md"]);
        git_cmd(&repo, &["commit", "-m", "initial commit"]);

        let wt = create_agent_session_worktree(&repo, "undo0001").expect("agent worktree");
        // What agent_start_acp_session does when the agent process fails.
        assert!(prune_merged_agent_worktree(&repo, &wt.path, &[]).expect("prune"));
        assert!(!Path::new(&wt.path).exists());
        assert!(git_branches(&repo)
            .expect("branches")
            .iter()
            .all(|b| b.name != "nostd/agent-undo0001"));
    }

    #[test]
    fn agent_session_worktree_is_isolated_and_resolvable() {
        let container = tempdir().expect("container");
        let repo = container.path().join("agent-repo");
        fs::create_dir_all(&repo).expect("create repo dir");
        git_cmd(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "hello\n").expect("write README");
        git_cmd(&repo, &["add", "README.md"]);
        git_cmd(&repo, &["commit", "-m", "initial commit"]);

        assert!(create_agent_session_worktree(&repo, "--/..").is_err());

        let wt = create_agent_session_worktree(&repo, "AbC12345").expect("agent worktree");
        assert_eq!(wt.branch.as_deref(), Some("nostd/agent-abc12345"));
        assert!(!wt.is_main);

        // Edits in the session worktree never show up in the main working tree.
        fs::write(Path::new(&wt.path).join("agent.txt"), "agent edit\n").expect("agent edit");
        assert_eq!(
            git_status(Path::new(&wt.path))
                .expect("wt status")
                .entries
                .len(),
            1
        );
        assert!(!git_status(&repo).expect("main status").dirty);

        let found = registered_linked_worktree(&repo, Path::new(&wt.path))
            .expect("lookup")
            .expect("registered");
        assert_eq!(found.path, wt.path);
        // The main tree and unrelated paths are never treated as session worktrees.
        assert!(registered_linked_worktree(&repo, &repo)
            .expect("main")
            .is_none());
        assert!(registered_linked_worktree(&repo, container.path())
            .expect("unrelated")
            .is_none());
        assert!(
            registered_linked_worktree(&repo, &container.path().join("missing"))
                .expect("missing")
                .is_none()
        );
    }

    fn init_repo(container: &Path, name: &str) -> PathBuf {
        let repo = container.join(name);
        fs::create_dir_all(&repo).expect("create repo dir");
        git_cmd(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "hello\n").expect("write README");
        git_cmd(&repo, &["add", "README.md"]);
        git_cmd(&repo, &["commit", "-m", "initial commit"]);
        fs::canonicalize(&repo).expect("canon")
    }

    #[test]
    fn two_repositories_hold_isolated_agent_worktrees_independently() {
        let container = tempdir().expect("container");
        let a = init_repo(container.path(), "alpha");
        let b = init_repo(container.path(), "beta");

        let wa = create_agent_session_worktree(&a, "aaaa1111").expect("wt a");
        let wb = create_agent_session_worktree(&b, "bbbb2222").expect("wt b");
        assert!(wa.path.contains("alpha-wt-"));
        assert!(wb.path.contains("beta-wt-"));

        // Each repository only lists its own worktrees.
        let la = repo_worktrees(&a, std::slice::from_ref(&wa.path)).expect("list a");
        let lb = repo_worktrees(&b, &[]).expect("list b");
        assert_eq!(la.len(), 2);
        assert_eq!(lb.len(), 2);
        assert!(la.iter().all(|w| w.path != wb.path));
        assert!(lb.iter().all(|w| w.path != wa.path));
        let agent_a = la.iter().find(|w| w.path == wa.path).expect("agent a");
        assert!(agent_a.is_agent && agent_a.in_use && !agent_a.is_dirty);
        assert!(la.iter().any(|w| w.is_main && !w.is_agent));

        // A worktree of the other repository is never removable through this one.
        assert!(remove_agent_worktree(&a, &wb.path, &[]).is_err());
        // The main worktree is never an agent worktree.
        assert!(remove_agent_worktree(&a, a.to_str().unwrap(), &[]).is_err());
        // In use: refused.
        assert!(remove_agent_worktree(&a, &wa.path, std::slice::from_ref(&wa.path)).is_err());

        // Dirty: refused and the work is kept.
        let dirty_file = Path::new(&wb.path).join("work.txt");
        fs::write(&dirty_file, "unsaved\n").expect("dirty");
        let err = remove_agent_worktree(&b, &wb.path, &[]).unwrap_err();
        assert!(matches!(err, AppError::GitDirtyWorktree(_)));
        assert!(dirty_file.exists());

        // Clean and unused: removed, other repository untouched.
        remove_agent_worktree(&a, &wa.path, &[]).expect("remove a");
        assert!(!Path::new(&wa.path).exists());
        assert_eq!(repo_worktrees(&a, &[]).expect("a").len(), 1);
        assert_eq!(repo_worktrees(&b, &[]).expect("b").len(), 2);

        // A non-agent linked worktree is listed but not removable here.
        let manual = container.path().join("manual-checkout");
        git_cmd(
            &b,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "manual",
                manual.to_str().unwrap(),
            ],
        );
        let lb = repo_worktrees(&b, &[]).expect("list b");
        let m = lb
            .iter()
            .find(|w| w.branch.as_deref() == Some("manual"))
            .expect("manual");
        assert!(!m.is_agent);
        assert!(remove_agent_worktree(&b, &m.path, &[]).is_err());
    }

    #[test]
    fn worktree_for_pull_fetches_pr_head_and_reuses_it() {
        let container = tempdir().expect("container");
        let origin = container.path().join("origin");
        fs::create_dir_all(&origin).expect("origin dir");
        git_cmd(&origin, &["init", "-b", "main"]);
        fs::write(origin.join("README.md"), "base\n").expect("write");
        git_cmd(&origin, &["add", "README.md"]);
        git_cmd(&origin, &["commit", "-m", "base"]);
        // Simulate GitHub's read-only PR ref.
        git_cmd(&origin, &["checkout", "-b", "feature"]);
        fs::write(origin.join("pr.txt"), "pr change\n").expect("write pr");
        git_cmd(&origin, &["add", "pr.txt"]);
        git_cmd(&origin, &["commit", "-m", "pr"]);
        git_cmd(&origin, &["update-ref", "refs/pull/7/head", "feature"]);
        git_cmd(&origin, &["checkout", "main"]);

        let clone = container.path().join("clone");
        git_cmd(
            container.path(),
            &["clone", origin.to_str().unwrap(), clone.to_str().unwrap()],
        );

        assert!(worktree_for_pull(&clone, 0).is_err());
        let wt = worktree_for_pull(&clone, 7).expect("pr worktree");
        assert_eq!(wt.branch.as_deref(), Some("nostd/pr-7"));
        assert!(Path::new(&wt.path).join("pr.txt").exists());
        assert!(!clone.join("pr.txt").exists());

        let again = worktree_for_pull(&clone, 7).expect("reuse");
        assert_eq!(again.path, wt.path);
    }

    #[test]
    fn status_branches_diff_and_worktree_lifecycle() {
        let container = tempdir().expect("container");
        let repo = container.path().join("demo-repo");
        fs::create_dir_all(&repo).expect("create repo dir");

        git_cmd(&repo, &["init", "-b", "main"]);
        fs::write(repo.join("README.md"), "line 1\n").expect("write README");
        git_cmd(&repo, &["add", "README.md"]);
        git_cmd(&repo, &["commit", "-m", "initial commit"]);

        let clean = git_status(&repo).expect("clean status");
        assert!(clean.is_repo);
        assert_eq!(clean.branch.as_deref(), Some("main"));
        assert!(!clean.dirty);

        // Staged + unstaged + untracked states
        fs::write(repo.join("README.md"), "line 1\nline 2 staged\n").expect("stage edit");
        git_cmd(&repo, &["add", "README.md"]);
        fs::write(
            repo.join("README.md"),
            "line 1\nline 2 staged\nline 3 unstaged\n",
        )
        .expect("unstaged edit");
        fs::write(repo.join("notes.txt"), "untracked\n").expect("untracked file");

        let dirty = git_status(&repo).expect("dirty status");
        assert!(dirty.dirty);
        assert_eq!(dirty.entries.len(), 2);

        let staged_diff = git_file_diff(&repo, "README.md", true).expect("staged diff");
        assert_eq!(staged_diff.original_content, "line 1\n");
        assert_eq!(staged_diff.modified_content, "line 1\nline 2 staged\n");

        let unstaged_diff = git_file_diff(&repo, "README.md", false).expect("unstaged diff");
        assert_eq!(unstaged_diff.original_content, "line 1\nline 2 staged\n");
        assert_eq!(
            unstaged_diff.modified_content,
            "line 1\nline 2 staged\nline 3 unstaged\n"
        );

        let branches = git_branches(&repo).expect("branches");
        assert_eq!(branches.len(), 1);
        assert!(branches[0].is_current);
        assert_eq!(branches[0].name, "main");

        // Reject option injection in branch names
        let bad_branch = git_worktree_create(&repo, "--orphan=evil", true, None)
            .expect_err("option injection rejected");
        assert_eq!(bad_branch.code(), "GIT_ERROR");

        // Create worktree on new branch
        let wt =
            git_worktree_create(&repo, "feat/sidebar-git", true, None).expect("create worktree");
        assert_eq!(wt.branch.as_deref(), Some("feat/sidebar-git"));
        assert!(!wt.is_main);
        assert!(!wt.is_dirty);

        let all_wt = git_worktrees(&repo).expect("list worktrees");
        assert_eq!(all_wt.len(), 2);

        // Make created worktree dirty and verify removal is refused
        let wt_path = std::path::PathBuf::from(&wt.path);
        fs::write(wt_path.join("uncommitted.txt"), "unsaved\n").expect("dirty wt");
        let rm_err = git_worktree_remove(&repo, &wt.path)
            .expect_err("dirty worktree removal must be refused");
        assert_eq!(rm_err.code(), "GIT_DIRTY_WORKTREE");

        // Clean up uncommitted file and verify removal succeeds
        fs::remove_file(wt_path.join("uncommitted.txt")).expect("clean wt");
        git_worktree_remove(&repo, &wt.path).expect("remove clean worktree");
        assert_eq!(git_worktrees(&repo).expect("after remove").len(), 1);
    }

    #[test]
    fn prunes_only_clean_merged_unused_agent_worktrees() {
        let container = tempdir().expect("container");
        let repo = init_repo(container.path(), "prune");

        // Fresh agent worktree with no commits: merged, clean, unused -> removed.
        let fresh = create_agent_session_worktree(&repo, "fresh001").expect("fresh");
        assert!(prune_merged_agent_worktree(&repo, &fresh.path, &[]).expect("prune fresh"));
        assert!(!Path::new(&fresh.path).exists());
        assert!(git_branches(&repo)
            .expect("branches")
            .iter()
            .all(|b| b.name != "nostd/agent-fresh001"));

        // In use by a live session -> kept.
        let used = create_agent_session_worktree(&repo, "used0001").expect("used");
        assert!(
            !prune_merged_agent_worktree(&repo, &used.path, std::slice::from_ref(&used.path))
                .expect("used")
        );
        assert!(Path::new(&used.path).exists());

        // Uncommitted changes -> kept.
        let dirty = create_agent_session_worktree(&repo, "dirty001").expect("dirty");
        fs::write(Path::new(&dirty.path).join("wip.txt"), "wip\n").expect("wip");
        assert!(!prune_merged_agent_worktree(&repo, &dirty.path, &[]).expect("dirty"));
        assert!(Path::new(&dirty.path).exists());

        // Unmerged commit -> kept, branch kept.
        let ahead = create_agent_session_worktree(&repo, "ahead001").expect("ahead");
        let ahead_path = Path::new(&ahead.path);
        fs::write(ahead_path.join("feature.txt"), "feature\n").expect("feature");
        git_cmd(ahead_path, &["add", "feature.txt"]);
        git_cmd(ahead_path, &["commit", "-m", "feature"]);
        assert!(!prune_merged_agent_worktree(&repo, &ahead.path, &[]).expect("ahead"));
        assert!(ahead_path.exists());

        // Once merged into the main checkout's HEAD -> removed.
        git_cmd(&repo, &["merge", "--ff-only", "nostd/agent-ahead001"]);
        assert!(prune_merged_agent_worktree(&repo, &ahead.path, &[]).expect("merged"));
        assert!(!ahead_path.exists());

        // The main checkout and unknown paths are never removed.
        assert!(!prune_merged_agent_worktree(&repo, repo.to_str().unwrap(), &[]).expect("main"));
        assert!(!prune_merged_agent_worktree(&repo, "/nonexistent/x", &[]).expect("missing"));

        // Sweep removes nothing else: used and dirty remain.
        assert!(prune_merged_agent_worktrees(&repo, std::slice::from_ref(&used.path)).is_empty());
        let removed = prune_merged_agent_worktrees(&repo, &[]);
        assert_eq!(removed, vec![used.path.clone()]);
        assert!(Path::new(&dirty.path).exists());
    }

    #[test]
    fn prunes_squash_merged_agent_worktrees_but_keeps_diverged_ones() {
        let container = tempdir().expect("container");
        let repo = init_repo(container.path(), "squash");

        let wt = create_agent_session_worktree(&repo, "squash01").expect("wt");
        let wt_path = Path::new(&wt.path);
        fs::write(wt_path.join("feature.txt"), "one\n").expect("write");
        git_cmd(wt_path, &["add", "feature.txt"]);
        git_cmd(wt_path, &["commit", "-m", "one"]);
        fs::write(wt_path.join("feature.txt"), "one\ntwo\n").expect("write");
        git_cmd(wt_path, &["commit", "-am", "two"]);

        // Not merged yet -> kept.
        assert!(!prune_merged_agent_worktree(&repo, &wt.path, &[]).expect("unmerged"));

        // Squash-merge into main, then main moves on with unrelated work.
        git_cmd(&repo, &["merge", "--squash", "nostd/agent-squash01"]);
        git_cmd(&repo, &["commit", "-m", "squashed feature"]);
        fs::write(repo.join("other.txt"), "later\n").expect("write");
        git_cmd(&repo, &["add", "other.txt"]);
        git_cmd(&repo, &["commit", "-m", "later work"]);

        // Ignored local files would be deleted with the worktree -> kept;
        // rebuildable output alone does not hold it back.
        fs::write(repo.join(".gitignore"), ".env.local\nnode_modules/\n").expect("write");
        git_cmd(&repo, &["add", ".gitignore"]);
        git_cmd(&repo, &["commit", "-m", "ignore"]);
        fs::write(wt_path.join(".gitignore"), ".env.local\nnode_modules/\n").expect("write");
        git_cmd(wt_path, &["add", ".gitignore"]);
        git_cmd(wt_path, &["commit", "-m", "ignore"]);
        fs::create_dir(wt_path.join("node_modules")).expect("mkdir");
        fs::write(wt_path.join("node_modules/x.js"), "x\n").expect("write");
        fs::write(wt_path.join(".env.local"), "SECRET=1\n").expect("write");
        assert!(!prune_merged_agent_worktree(&repo, &wt.path, &[]).expect("ignored kept"));
        assert!(wt_path.join(".env.local").exists());
        fs::remove_file(wt_path.join(".env.local")).expect("rm");

        assert!(prune_merged_agent_worktree(&repo, &wt.path, &[]).expect("squashed"));
        assert!(!wt_path.exists());
        assert!(git_branches(&repo)
            .expect("branches")
            .iter()
            .all(|b| b.name != "nostd/agent-squash01"));

        // Squash-merged, but main later changed the same lines: merging the
        // branch would change HEAD, so it is kept.
        let wt2 = create_agent_session_worktree(&repo, "squash02").expect("wt2");
        let wt2_path = Path::new(&wt2.path);
        fs::write(wt2_path.join("README.md"), "hello agent\n").expect("write");
        git_cmd(wt2_path, &["commit", "-am", "agent edit"]);
        git_cmd(&repo, &["merge", "--squash", "nostd/agent-squash02"]);
        git_cmd(&repo, &["commit", "-m", "squashed agent edit"]);
        fs::write(repo.join("README.md"), "hello main\n").expect("write");
        git_cmd(&repo, &["commit", "-am", "main edit"]);
        assert!(!prune_merged_agent_worktree(&repo, &wt2.path, &[]).expect("diverged"));
        assert!(wt2_path.exists());

        // Work that never reached main -> kept.
        let wt3 = create_agent_session_worktree(&repo, "squash03").expect("wt3");
        let wt3_path = Path::new(&wt3.path);
        fs::write(wt3_path.join("new.txt"), "new\n").expect("write");
        git_cmd(wt3_path, &["add", "new.txt"]);
        git_cmd(wt3_path, &["commit", "-m", "new"]);
        assert!(!prune_merged_agent_worktree(&repo, &wt3.path, &[]).expect("new"));
        assert!(wt3_path.exists());
    }
}
