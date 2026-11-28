//! Shared repository scope resolver (SC-01, ADR 0003 decision 1).
//!
//! A [`RepoScope`] names a workspace (group) and the repositories of it an
//! operation may touch. It is only ever resolved here, in Rust: every
//! repository id must be a member of *that* workspace, every folder must still
//! canonicalize to its registered location, and base refs are validated before
//! anything later (tasks, specs, context, review) acts on them.

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppError;
use crate::git;
use crate::storage::StorageService;

/// Most repositories one scope may name.
pub const MAX_SCOPE_REPOS: usize = 32;
const MAX_ID_LEN: usize = 128;
const MAX_REF_LEN: usize = 255;

/// Scope as supplied by the caller (ids only, never paths).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RepoScope {
    /// Workspace (group) id.
    pub workspace_id: String,
    /// Repository (`workspaces.id`) ids, all members of `workspace_id`.
    pub repo_ids: Vec<String>,
    #[serde(default)]
    pub primary_repo_id: Option<String>,
    /// Optional base ref per repository id.
    #[serde(default)]
    pub base_refs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedRepo {
    pub id: String,
    pub canonical_root: PathBuf,
    pub name: String,
}

/// A point-in-time snapshot: folders can move, be removed from the workspace
/// or have worktrees added after resolution. Callers must resolve right
/// before acting (never cache across user actions or persist it) and must
/// operate on `canonical_root`, never on a caller-supplied path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedScope {
    pub workspace_id: String,
    /// In caller order, duplicates removed.
    pub repos: Vec<ResolvedRepo>,
    pub primary: Option<String>,
    pub base_refs: BTreeMap<String, String>,
}

/// What the frontend sees; the canonical path is already exposed by
/// `WorkspaceGroupRepo.canonicalPath`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRepoDto {
    pub id: String,
    pub name: String,
    pub canonical_path: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedScopeDto {
    pub workspace_id: String,
    pub repos: Vec<ResolvedRepoDto>,
    pub primary_repo_id: Option<String>,
    pub base_refs: BTreeMap<String, String>,
}

impl From<&ResolvedScope> for ResolvedScopeDto {
    fn from(s: &ResolvedScope) -> Self {
        Self {
            workspace_id: s.workspace_id.clone(),
            repos: s
                .repos
                .iter()
                .map(|r| ResolvedRepoDto {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    canonical_path: r.canonical_root.to_string_lossy().into_owned(),
                })
                .collect(),
            primary_repo_id: s.primary.clone(),
            base_refs: s.base_refs.clone(),
        }
    }
}

/// Re-canonicalizes a stored repository root and refuses it if the folder
/// is gone, is no longer a directory, or now resolves elsewhere (moved, or
/// replaced by a symlink) since it was registered.
pub fn verify_registered_root(stored: &str) -> Result<PathBuf, AppError> {
    let canonical = std::fs::canonicalize(stored)
        .map_err(|_| AppError::NotFound(format!("Repository folder {stored}")))?;
    if canonical.as_path() != Path::new(stored) || !canonical.is_dir() {
        return Err(AppError::InvalidPath(format!(
            "{stored} no longer matches its registered location"
        )));
    }
    Ok(canonical)
}

fn validate_id(kind: &str, id: &str) -> Result<(), AppError> {
    if id.is_empty()
        || id.len() > MAX_ID_LEN
        || id.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::InvalidInput(format!("Invalid {kind} id")));
    }
    Ok(())
}

/// Conservative base ref check: git branch-name rules (no `..`, leading `-`,
/// whitespace, control characters, `@{`, ...), a length bound, no bare `@`,
/// and no empty component or component starting with `.` / ending in `.lock`.
pub fn validate_base_ref(r: &str) -> Result<(), AppError> {
    let bad_component = r
        .split('/')
        .any(|c| c.is_empty() || c.starts_with('.') || c.ends_with(".lock"));
    if r.len() > MAX_REF_LEN || r == "@" || bad_component || git::validate_branch_name(r).is_err() {
        return Err(AppError::InvalidInput("Invalid base ref".into()));
    }
    Ok(())
}

/// Resolves a caller-supplied scope against the registered workspaces.
pub fn resolve_scope(
    storage: &StorageService,
    scope: &RepoScope,
) -> Result<ResolvedScope, AppError> {
    validate_id("workspace", &scope.workspace_id)?;
    // Bound the raw input before any per-item work.
    if scope.repo_ids.len() > MAX_SCOPE_REPOS * 4 || scope.base_refs.len() > MAX_SCOPE_REPOS {
        return Err(AppError::InvalidInput(format!(
            "Scope may name at most {MAX_SCOPE_REPOS} repositories"
        )));
    }
    if scope.repo_ids.is_empty() {
        return Err(AppError::InvalidInput(
            "Scope must name at least one repository".into(),
        ));
    }
    let mut seen = HashSet::new();
    let mut ids = Vec::new();
    for id in &scope.repo_ids {
        validate_id("repository", id)?;
        if seen.insert(id.as_str()) {
            ids.push(id.clone());
        }
    }
    if ids.len() > MAX_SCOPE_REPOS {
        return Err(AppError::InvalidInput(format!(
            "Scope may name at most {MAX_SCOPE_REPOS} repositories"
        )));
    }
    if let Some(p) = &scope.primary_repo_id {
        if !seen.contains(p.as_str()) {
            return Err(AppError::InvalidInput(
                "Primary repository is not in the scope".into(),
            ));
        }
    }
    for (repo, r) in &scope.base_refs {
        if !seen.contains(repo.as_str()) {
            return Err(AppError::InvalidInput(
                "Base ref names a repository outside the scope".into(),
            ));
        }
        validate_base_ref(r)?;
    }

    if !storage.workspace_group_exists(&scope.workspace_id)? {
        return Err(AppError::NotFound(format!(
            "Workspace {}",
            scope.workspace_id
        )));
    }
    let mut repos = Vec::with_capacity(ids.len());
    for id in ids {
        let (stored, name) = storage
            .group_member_repo(&scope.workspace_id, &id)?
            .ok_or_else(|| AppError::NotFound(format!("Repository {id} in this workspace")))?;
        let canonical_root = verify_registered_root(&stored)?;
        repos.push(ResolvedRepo {
            id,
            canonical_root,
            name,
        });
    }
    Ok(ResolvedScope {
        workspace_id: scope.workspace_id.clone(),
        repos,
        primary: scope.primary_repo_id.clone(),
        base_refs: scope.base_refs.clone(),
    })
}

impl ResolvedScope {
    /// The repository of this scope that `dir` belongs to — its root or one
    /// of its registered linked worktrees (`git::allowed_agent_dir`) — and
    /// the canonical directory. `None` for anything else, including a
    /// worktree of a repository outside the scope, `..` and symlink escapes.
    ///
    /// Linked worktrees count only when the root is itself a work-tree
    /// top level (`git rev-parse --show-toplevel` == `canonical_root`), so a
    /// plain folder nested inside another checkout matches its root exactly
    /// and never that checkout's worktrees.
    ///
    /// Spawns `git` per repository: cache the result per operation and call
    /// it off the UI thread.
    pub fn repo_for_dir(&self, dir: &Path) -> Result<Option<(&ResolvedRepo, PathBuf)>, AppError> {
        let canon_dir = std::fs::canonicalize(dir).ok();
        for repo in &self.repos {
            if canon_dir.as_deref() == Some(repo.canonical_root.as_path()) {
                return Ok(Some((repo, repo.canonical_root.clone())));
            }
        }
        for repo in &self.repos {
            if git::work_tree_toplevel(&repo.canonical_root)?.as_deref()
                != Some(repo.canonical_root.as_path())
            {
                continue;
            }
            if let Some(found) = git::allowed_agent_dir(&repo.canonical_root, dir)? {
                return Ok(Some((repo, found)));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::{tempdir, TempDir};

    fn run_git(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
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
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    struct Fixture {
        svc: StorageService,
        _tmp: TempDir,
        base: PathBuf,
        group: String,
        other_group: String,
        api: String,
        web: String,
        elsewhere: String,
    }

    fn repo_dir(base: &Path, name: &str, git: bool) -> String {
        let p = base.join(name);
        std::fs::create_dir_all(&p).unwrap();
        if git {
            run_git(&p, &["init", "-q"]);
            run_git(&p, &["commit", "-q", "--allow-empty", "-m", "init"]);
        }
        p.to_string_lossy().into_owned()
    }

    fn fixture() -> Fixture {
        let tmp = tempdir().unwrap();
        let base = std::fs::canonicalize(tmp.path()).unwrap();
        let svc = StorageService::open_in_memory().unwrap();
        let g = svc.create_workspace_group("W").unwrap();
        svc.add_repo_to_workspace_group(&g.id, &repo_dir(&base, "api", true), "api")
            .unwrap();
        let g = svc
            .add_repo_to_workspace_group(&g.id, &repo_dir(&base, "web", true), "web")
            .unwrap();
        let o = svc.create_workspace_group("Other").unwrap();
        let o = svc
            .add_repo_to_workspace_group(&o.id, &repo_dir(&base, "elsewhere", true), "elsewhere")
            .unwrap();
        Fixture {
            api: g.repos[0].workspace_id.clone(),
            web: g.repos[1].workspace_id.clone(),
            elsewhere: o.repos[0].workspace_id.clone(),
            group: g.id,
            other_group: o.id,
            svc,
            _tmp: tmp,
            base,
        }
    }

    fn scope(f: &Fixture, ids: &[&str]) -> RepoScope {
        RepoScope {
            workspace_id: f.group.clone(),
            repo_ids: ids.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    fn err(f: &Fixture, s: &RepoScope) -> AppError {
        resolve_scope(&f.svc, s).expect_err("scope must be rejected")
    }

    #[test]
    fn resolves_members_in_order_and_dedupes() {
        let f = fixture();
        let mut s = scope(&f, &[&f.web, &f.api, &f.web]);
        s.primary_repo_id = Some(f.api.clone());
        s.base_refs.insert(f.web.clone(), "origin/main".into());
        let r = resolve_scope(&f.svc, &s).unwrap();
        assert_eq!(r.repos.len(), 2);
        assert_eq!(r.repos[0].id, f.web);
        assert_eq!(r.repos[0].name, "web");
        assert_eq!(r.repos[0].canonical_root, f.base.join("web"));
        assert_eq!(r.repos[1].id, f.api);
        assert_eq!(r.primary.as_deref(), Some(f.api.as_str()));
        let dto = ResolvedScopeDto::from(&r);
        let json = serde_json::to_value(&dto).unwrap();
        assert_eq!(json["primaryRepoId"], f.api.as_str());
        assert!(json["repos"][0]["canonicalPath"].is_string());
        assert_eq!(json["baseRefs"][&f.web], "origin/main");
    }

    #[test]
    fn deserializes_camel_case_with_optional_fields() {
        let s: RepoScope = serde_json::from_str(r#"{"workspaceId":"g","repoIds":["a"]}"#).unwrap();
        assert_eq!(s.workspace_id, "g");
        assert_eq!(s.primary_repo_id, None);
        assert!(s.base_refs.is_empty());
    }

    #[test]
    fn rejects_unknown_workspace_and_unknown_repo() {
        let f = fixture();
        let mut s = scope(&f, &[&f.api]);
        s.workspace_id = "missing".into();
        assert!(matches!(err(&f, &s), AppError::NotFound(_)));
        assert!(matches!(
            err(&f, &scope(&f, &[&f.api, "nope"])),
            AppError::NotFound(_)
        ));
        let mut s = scope(&f, &[&f.api]);
        s.workspace_id = String::new();
        assert!(matches!(err(&f, &s), AppError::InvalidInput(_)));
    }

    #[test]
    fn rejects_repo_of_another_workspace_even_though_it_is_grouped() {
        let f = fixture();
        // It is in "some" workspace, so the weaker lookup accepts it...
        assert!(f.svc.grouped_repo_path(&f.elsewhere).unwrap().is_some());
        // ...but it is not a member of this one.
        assert!(matches!(
            err(&f, &scope(&f, &[&f.api, &f.elsewhere])),
            AppError::NotFound(_)
        ));
        // It resolves in its own workspace.
        let mut s = scope(&f, &[&f.elsewhere]);
        s.workspace_id = f.other_group.clone();
        assert!(resolve_scope(&f.svc, &s).is_ok());
        // A loose (ungrouped) registered folder is rejected too.
        let loose = f
            .svc
            .upsert_workspace(&repo_dir(&f.base, "loose", false), "loose")
            .unwrap();
        assert!(err(&f, &scope(&f, &[&loose.id]))
            .to_string()
            .contains("workspace"));
    }

    #[test]
    fn rejects_repo_removed_from_the_workspace() {
        let f = fixture();
        f.svc
            .remove_repo_from_workspace_group(&f.group, &f.web)
            .unwrap();
        assert!(matches!(
            err(&f, &scope(&f, &[&f.web])),
            AppError::NotFound(_)
        ));
    }

    #[test]
    fn rejects_moved_or_deleted_folders() {
        let f = fixture();
        std::fs::rename(f.base.join("web"), f.base.join("web-moved")).unwrap();
        assert!(matches!(
            err(&f, &scope(&f, &[&f.web])),
            AppError::NotFound(_)
        ));
        std::fs::remove_dir_all(f.base.join("api")).unwrap();
        assert!(matches!(
            err(&f, &scope(&f, &[&f.api])),
            AppError::NotFound(_)
        ));
        // A file where the folder was is not a repository root.
        std::fs::write(f.base.join("api"), b"x").unwrap();
        assert!(matches!(
            err(&f, &scope(&f, &[&f.api])),
            AppError::InvalidPath(_)
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_root_swapped_for_a_symlink() {
        let f = fixture();
        let decoy = repo_dir(&f.base, "decoy", true);
        std::fs::remove_dir_all(f.base.join("web")).unwrap();
        std::os::unix::fs::symlink(&decoy, f.base.join("web")).unwrap();
        assert!(matches!(
            err(&f, &scope(&f, &[&f.web])),
            AppError::InvalidPath(_)
        ));
    }

    #[test]
    fn rejects_bad_shapes() {
        let f = fixture();
        assert!(matches!(
            err(&f, &scope(&f, &[])),
            AppError::InvalidInput(_)
        ));
        assert!(matches!(
            err(&f, &scope(&f, &[""])),
            AppError::InvalidInput(_)
        ));
        // Raw input over 4x the limit is refused before validation.
        let raw = vec![""; MAX_SCOPE_REPOS * 4 + 1];
        assert!(err(&f, &scope(&f, &raw)).to_string().contains("at most"));
        let mut s = scope(&f, &[&f.api]);
        for i in 0..=MAX_SCOPE_REPOS {
            s.base_refs.insert(format!("r{i}"), "main".into());
        }
        assert!(err(&f, &s).to_string().contains("at most"));
        let many: Vec<String> = (0..=MAX_SCOPE_REPOS).map(|i| format!("r{i}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(err(&f, &scope(&f, &many)).to_string().contains("at most"));
        // Duplicates do not count against the limit.
        let dupes = vec![f.api.as_str(); MAX_SCOPE_REPOS + 5];
        assert_eq!(
            resolve_scope(&f.svc, &scope(&f, &dupes))
                .unwrap()
                .repos
                .len(),
            1
        );

        let mut s = scope(&f, &[&f.api]);
        s.primary_repo_id = Some(f.web.clone());
        assert!(err(&f, &s).to_string().contains("Primary"));
    }

    #[test]
    fn rejects_bad_base_refs_and_foreign_keys() {
        let f = fixture();
        for bad in [
            "",
            " ",
            "main branch",
            "a..b",
            "-x",
            "--upload-pack=x",
            "ma\u{7}in",
            "main\n",
            "ref@{1}",
            "a:b",
            "x.lock",
            "a.lock/b",
            "origin/x.lock",
            ".hidden",
            "a/.b",
            "@",
            "a//b",
            "/a",
            "a/",
            &"a".repeat(256),
        ] {
            let mut s = scope(&f, &[&f.api]);
            s.base_refs.insert(f.api.clone(), bad.to_string());
            assert!(
                matches!(err(&f, &s), AppError::InvalidInput(_)),
                "accepted {bad:?}"
            );
        }
        for good in [
            "main",
            "origin/main",
            "release/1.2",
            "0123abcd",
            "a@b",
            "v1.0",
        ] {
            let mut s = scope(&f, &[&f.api]);
            s.base_refs.insert(f.api.clone(), good.to_string());
            assert!(resolve_scope(&f.svc, &s).is_ok(), "rejected {good}");
        }
        let mut s = scope(&f, &[&f.api]);
        s.base_refs.insert(f.web.clone(), "main".into());
        assert!(err(&f, &s).to_string().contains("outside"));
    }

    #[test]
    fn dir_helper_accepts_roots_and_own_worktrees_only() {
        let f = fixture();
        let r = resolve_scope(&f.svc, &scope(&f, &[&f.api, &f.web])).unwrap();
        let web_root = f.base.join("web");
        let (repo, dir) = r.repo_for_dir(&web_root).unwrap().unwrap();
        assert_eq!(repo.id, f.web);
        assert_eq!(dir, web_root);

        // Registered linked worktree of a scoped repository.
        let wt = f.base.join("web-wt");
        run_git(
            &web_root,
            &["worktree", "add", "-q", "-b", "wt", wt.to_str().unwrap()],
        );
        let (repo, dir) = r.repo_for_dir(&wt).unwrap().unwrap();
        assert_eq!(repo.id, f.web);
        assert_eq!(dir, wt);

        // Worktree of a repository outside the scope.
        let elsewhere = f.base.join("elsewhere");
        let other_wt = f.base.join("elsewhere-wt");
        run_git(
            &elsewhere,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "wt",
                other_wt.to_str().unwrap(),
            ],
        );
        assert!(r.repo_for_dir(&other_wt).unwrap().is_none());
        assert!(r.repo_for_dir(&elsewhere).unwrap().is_none());

        // A plain folder, a subfolder, a missing path, and `..` escapes.
        assert!(r.repo_for_dir(&f.base).unwrap().is_none());
        std::fs::create_dir_all(web_root.join("src")).unwrap();
        assert!(r.repo_for_dir(&web_root.join("src")).unwrap().is_none());
        assert!(r.repo_for_dir(&f.base.join("nope")).unwrap().is_none());
        assert!(r
            .repo_for_dir(&web_root.join("..").join("elsewhere"))
            .unwrap()
            .is_none());
    }

    #[cfg(unix)]
    #[test]
    fn dir_helper_rejects_symlink_escape() {
        let f = fixture();
        let r = resolve_scope(&f.svc, &scope(&f, &[&f.web])).unwrap();
        let link = f.base.join("web").join("escape");
        std::os::unix::fs::symlink(f.base.join("elsewhere"), &link).unwrap();
        assert!(r.repo_for_dir(&link).unwrap().is_none());
        // A symlink that points at the scoped root resolves to that root.
        let alias = f.base.join("alias");
        std::os::unix::fs::symlink(f.base.join("web"), &alias).unwrap();
        let (repo, _) = r.repo_for_dir(&alias).unwrap().unwrap();
        assert_eq!(repo.id, f.web);
    }

    #[test]
    fn dir_helper_nested_plain_folder_matches_only_its_root() {
        let f = fixture();
        // A plain (non-Git) folder registered inside the `web` checkout.
        let nested = repo_dir(&f.base.join("web"), "plain", false);
        let g = f
            .svc
            .add_repo_to_workspace_group(&f.group, &nested, "plain")
            .unwrap();
        let plain_id = g
            .repos
            .iter()
            .find(|r| r.name == "plain")
            .unwrap()
            .workspace_id
            .clone();
        let r = resolve_scope(&f.svc, &scope(&f, &[&plain_id])).unwrap();

        let (repo, dir) = r.repo_for_dir(Path::new(&nested)).unwrap().unwrap();
        assert_eq!(repo.id, plain_id);
        assert_eq!(dir, PathBuf::from(&nested));

        // The enclosing checkout's root and its linked worktree are not the
        // nested folder's.
        let wt = f.base.join("web-wt2");
        run_git(
            &f.base.join("web"),
            &["worktree", "add", "-q", "-b", "wt2", wt.to_str().unwrap()],
        );
        assert!(r.repo_for_dir(&wt).unwrap().is_none());
        assert!(r.repo_for_dir(&f.base.join("web")).unwrap().is_none());
    }
}
