//! Portable workspace configuration (W12): `.nostd/workspace.json`.
//!
//! The file only describes structure: repository names, paths relative to
//! the folder that holds `.nostd/`, roles, default branches, dependencies and
//! the orchestration defaults. Absolute paths, credentials and anything that
//! looks like a secret are refused both when writing and when reading.
//! Importing never trusts a path: each one is resolved against the file's
//! base folder, canonicalized and must stay inside that folder.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::agents::redaction::redact_secrets;
use crate::error::AppError;
use crate::storage::{validate_default_branch, validate_repo_role, WorkspaceGroup};
use crate::workspace::dependency_graph::{dependency_order, RepoNode};

pub const WORKSPACE_FILE_VERSION: u32 = 1;
pub const MAX_WORKSPACE_FILE_BYTES: u64 = 256 * 1024;
pub const MAX_PORTABLE_REPOS: usize = 100;
const MAX_ID_LEN: usize = 64;
const MAX_NAME_CHARS: usize = 80;
const MAX_REL_PATH_LEN: usize = 1024;
pub const NOSTD_DIR: &str = ".nostd";
pub const WORKSPACE_FILE_NAME: &str = "workspace.json";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkspaceFile {
    pub version: u32,
    pub name: String,
    pub repositories: Vec<PortableRepo>,
    pub orchestration: PortableOrchestration,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableRepo {
    pub id: String,
    pub name: String,
    /// Relative to the folder containing `.nostd/`, `/`-separated.
    pub path: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PortableOrchestration {
    pub strategy: String,
    pub scope: String,
}

impl Default for PortableOrchestration {
    fn default() -> Self {
        Self {
            strategy: "dependency-order".into(),
            scope: "workspace".into(),
        }
    }
}

const STRATEGIES: &[&str] = &["dependency-order"];
const SCOPES: &[&str] = &["workspace", "repository"];

/// Repository structure of a template: like [`PortableRepo`] without a path.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateRepo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub default_branch: Option<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum ResolvedStatus {
    Found,
    Missing,
    NotAFolder,
}

/// A repository of an imported file after its path was resolved locally.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedRepo {
    pub id: String,
    pub name: String,
    pub path: String,
    pub role: Option<String>,
    pub default_branch: Option<String>,
    pub depends_on: Vec<String>,
    pub status: ResolvedStatus,
    /// Canonical local folder, only when `status` is `found`.
    pub resolved_path: Option<String>,
}

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::InvalidInput(msg.into())
}

/// True when the redactor would change the value, i.e. it contains something
/// shaped like a token, key, `user:pass@` URL or `secret=` pair.
pub fn looks_secret(value: &str) -> bool {
    redact_secrets(value) != value
}

fn check_text(what: &str, value: &str, max: usize) -> Result<(), AppError> {
    if value.trim().is_empty() || value.chars().count() > max || value.chars().any(char::is_control)
    {
        return Err(invalid(format!(
            "{what} must be 1-{max} printable characters"
        )));
    }
    if looks_secret(value) {
        return Err(invalid(format!("{what} looks like it contains a secret")));
    }
    Ok(())
}

fn check_id(id: &str) -> Result<(), AppError> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if ok {
        Ok(())
    } else {
        Err(invalid(format!("Invalid repository id: {id}")))
    }
}

/// A relative, `/`-separated path that cannot leave its base folder.
pub fn validate_relative_path(path: &str) -> Result<PathBuf, AppError> {
    let bad = || {
        invalid(format!(
            "Repository path must be relative to the workspace folder: {path}"
        ))
    };
    if path.is_empty()
        || path.len() > MAX_REL_PATH_LEN
        || path.contains('\\')
        || path.contains(':')
        || path.starts_with('~')
        || path.starts_with('/')
        || path.chars().any(char::is_control)
    {
        return Err(bad());
    }
    let p = PathBuf::from(path);
    for c in p.components() {
        match c {
            Component::Normal(_) | Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return Err(bad()),
        }
    }
    Ok(p)
}

fn check_graph<'a>(repos: impl Iterator<Item = (&'a str, &'a [String])>) -> Result<(), AppError> {
    let nodes: Vec<RepoNode> = repos
        .map(|(id, deps)| RepoNode {
            id: id.to_string(),
            depends_on: deps.to_vec(),
        })
        .collect();
    let mut seen = HashSet::new();
    for n in &nodes {
        if !seen.insert(n.id.as_str()) {
            return Err(invalid(format!("Duplicate repository id: {}", n.id)));
        }
    }
    dependency_order(&nodes)
        .map(|_| ())
        .map_err(|e| invalid(e.to_string()))
}

fn check_meta(
    id: &str,
    name: &str,
    role: Option<&str>,
    branch: Option<&str>,
) -> Result<(), AppError> {
    check_id(id)?;
    check_text("Repository name", name, MAX_NAME_CHARS)?;
    if let Some(r) = role {
        if looks_secret(r) {
            return Err(invalid("Role looks like it contains a secret"));
        }
    }
    validate_repo_role(role)?;
    validate_default_branch(branch)?;
    Ok(())
}

/// Validates a parsed file: version, names, relative paths, roles, branches,
/// orchestration values and the dependency graph (no unknown ids, no cycles).
pub fn validate_workspace_file(file: &WorkspaceFile) -> Result<(), AppError> {
    if file.version != WORKSPACE_FILE_VERSION {
        return Err(invalid(format!(
            "Unsupported workspace file version {} (expected {WORKSPACE_FILE_VERSION})",
            file.version
        )));
    }
    check_text("Workspace name", &file.name, MAX_NAME_CHARS)?;
    if file.repositories.is_empty() || file.repositories.len() > MAX_PORTABLE_REPOS {
        return Err(invalid(format!(
            "A workspace file needs 1-{MAX_PORTABLE_REPOS} repositories"
        )));
    }
    let mut paths = HashSet::new();
    for r in &file.repositories {
        check_meta(
            &r.id,
            &r.name,
            r.role.as_deref(),
            r.default_branch.as_deref(),
        )?;
        if looks_secret(&r.path) {
            return Err(invalid("Repository path looks like it contains a secret"));
        }
        validate_relative_path(&r.path)?;
        if !paths.insert(r.path.trim_end_matches('/')) {
            return Err(invalid(format!("Duplicate repository path: {}", r.path)));
        }
    }
    check_graph(
        file.repositories
            .iter()
            .map(|r| (r.id.as_str(), r.depends_on.as_slice())),
    )?;
    if !STRATEGIES.contains(&file.orchestration.strategy.as_str()) {
        return Err(invalid(format!(
            "Unknown orchestration strategy: {}",
            file.orchestration.strategy
        )));
    }
    if !SCOPES.contains(&file.orchestration.scope.as_str()) {
        return Err(invalid(format!(
            "Unknown orchestration scope: {}",
            file.orchestration.scope
        )));
    }
    Ok(())
}

/// Validates a template's repository structure (no paths).
pub fn validate_template_repos(repos: &[TemplateRepo]) -> Result<(), AppError> {
    if repos.is_empty() || repos.len() > MAX_PORTABLE_REPOS {
        return Err(invalid(format!(
            "A template needs 1-{MAX_PORTABLE_REPOS} repositories"
        )));
    }
    for r in repos {
        check_meta(
            &r.id,
            &r.name,
            r.role.as_deref(),
            r.default_branch.as_deref(),
        )?;
    }
    check_graph(
        repos
            .iter()
            .map(|r| (r.id.as_str(), r.depends_on.as_slice())),
    )
}

/// Strict parse: size limit, unknown fields rejected, then full validation.
pub fn parse_workspace_file(bytes: &[u8]) -> Result<WorkspaceFile, AppError> {
    if bytes.len() as u64 > MAX_WORKSPACE_FILE_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_WORKSPACE_FILE_BYTES,
            actual_bytes: bytes.len() as u64,
        });
    }
    let file: WorkspaceFile = serde_json::from_slice(bytes)
        .map_err(|e| invalid(format!("Not a valid workspace file: {e}")))?;
    validate_workspace_file(&file)?;
    Ok(file)
}

/// Lowercase slug of a name, unique among `used`.
fn portable_id(name: &str, used: &mut HashSet<String>) -> String {
    let mut base: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(MAX_ID_LEN - 4)
        .collect();
    if base.is_empty() {
        base = "repo".into();
    }
    let mut id = base.clone();
    let mut n = 2;
    while used.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    used.insert(id.clone());
    id
}

/// Unique, portable ids for a workspace's repositories, keyed by local id.
fn portable_ids(group: &WorkspaceGroup) -> Vec<(String, String)> {
    let mut used = HashSet::new();
    group
        .repos
        .iter()
        .map(|r| (r.workspace_id.clone(), portable_id(&r.name, &mut used)))
        .collect()
}

fn map_deps(ids: &[(String, String)], deps: &[String]) -> Vec<String> {
    deps.iter()
        .filter_map(|d| ids.iter().find(|(l, _)| l == d).map(|(_, p)| p.clone()))
        .collect()
}

/// `repo` relative to `parent` (both canonical), `/`-separated; `.` when equal.
pub fn relative_to(parent: &Path, repo: &Path) -> Option<String> {
    let rel = repo.strip_prefix(parent).ok()?;
    let parts: Vec<&str> = rel
        .components()
        .map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(if parts.is_empty() {
        ".".into()
    } else {
        parts.join("/")
    })
}

/// Builds the portable description of a workspace relative to `parent`
/// (canonical). Fails, naming them, when repositories are outside `parent`.
pub fn build_workspace_file(
    group: &WorkspaceGroup,
    parent: &Path,
) -> Result<WorkspaceFile, AppError> {
    let ids = portable_ids(group);
    let mut outside = Vec::new();
    let mut repositories = Vec::new();
    for (r, (_, id)) in group.repos.iter().zip(&ids) {
        match relative_to(parent, Path::new(&r.canonical_path)) {
            Some(path) => repositories.push(PortableRepo {
                id: id.clone(),
                name: r.name.clone(),
                path,
                role: r.role.clone(),
                default_branch: r.default_branch.clone(),
                depends_on: map_deps(&ids, &r.depends_on),
            }),
            None => outside.push(r.name.clone()),
        }
    }
    if !outside.is_empty() {
        return Err(invalid(format!(
            "Not inside the chosen folder: {}. Choose a folder that contains every repository.",
            outside.join(", ")
        )));
    }
    let file = WorkspaceFile {
        version: WORKSPACE_FILE_VERSION,
        name: group.name.clone(),
        repositories,
        orchestration: PortableOrchestration::default(),
    };
    validate_workspace_file(&file)?;
    Ok(file)
}

/// Template structure of a workspace: names, roles, branches, dependencies.
pub fn build_template_repos(group: &WorkspaceGroup) -> Result<Vec<TemplateRepo>, AppError> {
    let ids = portable_ids(group);
    let repos: Vec<TemplateRepo> = group
        .repos
        .iter()
        .zip(&ids)
        .map(|(r, (_, id))| TemplateRepo {
            id: id.clone(),
            name: r.name.clone(),
            role: r.role.clone(),
            default_branch: r.default_branch.clone(),
            depends_on: map_deps(&ids, &r.depends_on),
        })
        .collect();
    validate_template_repos(&repos)?;
    Ok(repos)
}

pub fn serialize_workspace_file(file: &WorkspaceFile) -> Result<String, AppError> {
    validate_workspace_file(file)?;
    let mut s = serde_json::to_string_pretty(file)
        .map_err(|e| AppError::Io(format!("serialize workspace file: {e}")))?;
    s.push('\n');
    Ok(s)
}

/// Writes `<parent>/.nostd/workspace.json` (via a temp file + rename).
/// Refuses a `.nostd` that resolves outside `parent` (e.g. a symlink).
pub fn write_workspace_file(parent: &Path, file: &WorkspaceFile) -> Result<PathBuf, AppError> {
    let text = serialize_workspace_file(file)?;
    let dir = parent.join(NOSTD_DIR);
    fs::create_dir_all(&dir).map_err(|e| AppError::Io(format!("create .nostd: {e}")))?;
    let canonical_dir =
        fs::canonicalize(&dir).map_err(|e| AppError::Io(format!("resolve .nostd: {e}")))?;
    if canonical_dir != parent.join(NOSTD_DIR) {
        return Err(AppError::PathEscape(format!(
            "{} does not resolve inside the chosen folder",
            dir.display()
        )));
    }
    let target = canonical_dir.join(WORKSPACE_FILE_NAME);
    let tmp = canonical_dir.join(format!(".{WORKSPACE_FILE_NAME}.tmp"));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| AppError::Io(format!("write file: {e}")))?;
        f.write_all(text.as_bytes())
            .map_err(|e| AppError::Io(format!("write file: {e}")))?;
    }
    fs::rename(&tmp, &target).map_err(|e| AppError::Io(format!("write file: {e}")))?;
    Ok(target)
}

/// Base folder for an imported file: the folder holding `.nostd/` when the
/// file sits in one, else the file's own folder. `file` must be canonical.
pub fn import_base(file: &Path) -> Option<PathBuf> {
    let dir = file.parent()?;
    if dir.file_name().and_then(|n| n.to_str()) == Some(NOSTD_DIR) {
        dir.parent().map(Path::to_path_buf)
    } else {
        Some(dir.to_path_buf())
    }
}

/// Reads and strictly parses a workspace file; returns it with its base folder.
pub fn read_workspace_file(path: &str) -> Result<(WorkspaceFile, PathBuf), AppError> {
    let canonical =
        fs::canonicalize(path).map_err(|_| AppError::NotFound(format!("Workspace file {path}")))?;
    let meta = fs::metadata(&canonical)
        .map_err(|_| AppError::NotFound(format!("Workspace file {path}")))?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(format!("{path} is not a file")));
    }
    if meta.len() > MAX_WORKSPACE_FILE_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_WORKSPACE_FILE_BYTES,
            actual_bytes: meta.len(),
        });
    }
    let bytes = fs::read(&canonical).map_err(|e| AppError::Io(format!("read: {e}")))?;
    let file = parse_workspace_file(&bytes)?;
    let base = import_base(&canonical)
        .ok_or_else(|| AppError::InvalidPath(format!("{path} has no parent folder")))?;
    Ok((file, base))
}

/// Resolves every repository path against `base` (canonical). A path that
/// canonicalizes outside `base` (traversal through a symlink) fails the whole
/// import; missing folders and files are reported, not added.
pub fn resolve_repos(file: &WorkspaceFile, base: &Path) -> Result<Vec<ResolvedRepo>, AppError> {
    file.repositories
        .iter()
        .map(|r| {
            let rel = validate_relative_path(&r.path)?;
            let (status, resolved_path) = match fs::canonicalize(base.join(rel)) {
                Err(_) => (ResolvedStatus::Missing, None),
                Ok(c) => {
                    if !c.starts_with(base) {
                        return Err(AppError::PathEscape(format!(
                            "{} resolves outside the workspace folder",
                            r.path
                        )));
                    }
                    if !c.is_dir() {
                        (ResolvedStatus::NotAFolder, None)
                    } else {
                        let s = c
                            .to_str()
                            .ok_or_else(|| AppError::InvalidPath("Path is not valid UTF-8".into()))?
                            .to_string();
                        (ResolvedStatus::Found, Some(s))
                    }
                }
            };
            Ok(ResolvedRepo {
                id: r.id.clone(),
                name: r.name.clone(),
                path: r.path.clone(),
                role: r.role.clone(),
                default_branch: r.default_branch.clone(),
                depends_on: r.depends_on.clone(),
                status,
                resolved_path,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::WorkspaceGroupRepo;
    use tempfile::tempdir;

    fn repo(id: &str, name: &str, path: &str, deps: &[&str]) -> WorkspaceGroupRepo {
        WorkspaceGroupRepo {
            workspace_id: id.into(),
            name: name.into(),
            canonical_path: path.into(),
            role: Some("api".into()),
            default_branch: Some("main".into()),
            depends_on: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    fn group(repos: Vec<WorkspaceGroupRepo>) -> WorkspaceGroup {
        WorkspaceGroup {
            id: "g".into(),
            name: "Pulse".into(),
            active_repo_id: None,
            last_opened_ms: 0,
            repos,
        }
    }

    fn assert_portable(text: &str, parent: &Path) {
        let parent = parent.to_str().unwrap();
        assert!(
            !text.contains(parent),
            "absolute parent path leaked: {text}"
        );
        assert!(!text.contains("\"/"), "absolute path value: {text}");
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        for r in v["repositories"].as_array().unwrap() {
            assert!(!Path::new(r["path"].as_str().unwrap()).is_absolute());
        }
        assert!(!looks_secret(text), "secret-looking value: {text}");
        for key in [
            "token",
            "password",
            "secret",
            "canonicalPath",
            "workspaceId",
        ] {
            assert!(
                !text.to_lowercase().contains(&key.to_lowercase()),
                "{key} in {text}"
            );
        }
    }

    #[test]
    fn export_is_relative_and_round_trips() {
        let dir = tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(base.join("api")).unwrap();
        fs::create_dir_all(base.join("apps/web")).unwrap();
        let g = group(vec![
            repo("u-1", "api", base.join("api").to_str().unwrap(), &[]),
            repo(
                "u-2",
                "web",
                base.join("apps/web").to_str().unwrap(),
                &["u-1"],
            ),
        ]);
        let file = build_workspace_file(&g, &base).unwrap();
        assert_eq!(file.repositories[1].path, "apps/web");
        assert_eq!(file.repositories[1].depends_on, vec!["api".to_string()]);
        let written = write_workspace_file(&base, &file).unwrap();
        assert_eq!(written, base.join(".nostd/workspace.json"));
        let text = fs::read_to_string(&written).unwrap();
        assert_portable(&text, &base);

        let (parsed, import_dir) = read_workspace_file(written.to_str().unwrap()).unwrap();
        assert_eq!(parsed, file);
        assert_eq!(import_dir, base);
        let resolved = resolve_repos(&parsed, &import_dir).unwrap();
        assert!(resolved.iter().all(|r| r.status == ResolvedStatus::Found));
        assert_eq!(
            resolved[1].resolved_path.as_deref(),
            base.join("apps/web").to_str()
        );
    }

    #[test]
    fn export_refuses_repositories_outside_the_folder() {
        let dir = tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let g = group(vec![
            repo("u-1", "api", base.join("api").to_str().unwrap(), &[]),
            repo("u-2", "elsewhere", "/somewhere/else", &[]),
        ]);
        let err = build_workspace_file(&g, &base).unwrap_err().to_string();
        assert!(err.contains("elsewhere"), "{err}");
    }

    #[test]
    fn export_refuses_secret_looking_values() {
        let dir = tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        let mut r = repo("u-1", "api", base.join("api").to_str().unwrap(), &[]);
        r.role = Some("token=ghp_abcdefghijklmnopqrstuvwxyz0123456789".into());
        assert!(build_workspace_file(&group(vec![r]), &base).is_err());
        let mut r = repo("u-1", "x", base.join("x").to_str().unwrap(), &[]);
        r.name = "https://user:hunter2@example.com".into();
        assert!(build_workspace_file(&group(vec![r]), &base).is_err());
    }

    fn json(path: &str, extra: &str) -> String {
        format!(
            r#"{{"version":1,"name":"W","repositories":[{{"id":"a","name":"a","path":"{path}"{extra}}}],"orchestration":{{"strategy":"dependency-order","scope":"workspace"}}}}"#
        )
    }

    #[test]
    fn parse_is_strict() {
        assert!(parse_workspace_file(json("a", "").as_bytes()).is_ok());
        // Unknown fields, at the top level or per repository.
        assert!(parse_workspace_file(json("a", r#","token":"x""#).as_bytes()).is_err());
        let top = json("a", "").replacen('{', r#"{"extra":1,"#, 1);
        assert!(parse_workspace_file(top.as_bytes()).is_err());
        // Version.
        let v2 = json("a", "").replace("\"version\":1", "\"version\":2");
        assert!(parse_workspace_file(v2.as_bytes()).is_err());
        // Size limit.
        let big = vec![b' '; MAX_WORKSPACE_FILE_BYTES as usize + 1];
        assert!(matches!(
            parse_workspace_file(&big),
            Err(AppError::FileTooLarge { .. })
        ));
        // Unknown orchestration values.
        let s = json("a", "").replace("dependency-order", "yolo");
        assert!(parse_workspace_file(s.as_bytes()).is_err());
        // Secrets anywhere are refused.
        let role = format!(r#","role":"{}={}""#, "password", ["hun", "ter2"].concat());
        assert!(parse_workspace_file(json("a", &role).as_bytes()).is_err());
    }

    #[test]
    fn parse_rejects_absolute_and_traversing_paths() {
        for p in ["/etc", "../x", "a/../../b", "~/code", "C:/x", "a\\\\b", ""] {
            assert!(
                parse_workspace_file(json(p, "").as_bytes()).is_err(),
                "{p} accepted"
            );
        }
        assert!(parse_workspace_file(json("./a/b", "").as_bytes()).is_ok());
        assert!(parse_workspace_file(json(".", "").as_bytes()).is_ok());
    }

    #[test]
    fn parse_rejects_cycles_and_unknown_dependencies() {
        let cyc = r#"{"version":1,"name":"W","repositories":[
            {"id":"a","name":"a","path":"a","dependsOn":["b"]},
            {"id":"b","name":"b","path":"b","dependsOn":["a"]}],
            "orchestration":{"strategy":"dependency-order","scope":"workspace"}}"#;
        let err = parse_workspace_file(cyc.as_bytes())
            .unwrap_err()
            .to_string();
        assert!(err.contains("cycle"), "{err}");
        assert!(parse_workspace_file(json("a", r#","dependsOn":["zzz"]"#).as_bytes()).is_err());
        let dup = r#"{"version":1,"name":"W","repositories":[
            {"id":"a","name":"a","path":"a"},{"id":"a","name":"b","path":"b"}],
            "orchestration":{"strategy":"dependency-order","scope":"workspace"}}"#;
        assert!(parse_workspace_file(dup.as_bytes()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn resolve_rejects_symlink_escape_and_reports_missing() {
        let outside = tempdir().unwrap();
        let dir = tempdir().unwrap();
        let base = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir_all(base.join("real")).unwrap();
        fs::write(base.join("file.txt"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path(), base.join("link")).unwrap();

        let mk = |path: &str| WorkspaceFile {
            version: 1,
            name: "W".into(),
            repositories: vec![PortableRepo {
                id: "a".into(),
                name: "a".into(),
                path: path.into(),
                role: None,
                default_branch: None,
                depends_on: vec![],
            }],
            orchestration: PortableOrchestration::default(),
        };
        assert!(matches!(
            resolve_repos(&mk("link"), &base),
            Err(AppError::PathEscape(_))
        ));
        assert_eq!(
            resolve_repos(&mk("gone"), &base).unwrap()[0].status,
            ResolvedStatus::Missing
        );
        assert_eq!(
            resolve_repos(&mk("file.txt"), &base).unwrap()[0].status,
            ResolvedStatus::NotAFolder
        );
        assert_eq!(
            resolve_repos(&mk("real"), &base).unwrap()[0].status,
            ResolvedStatus::Found
        );
    }

    #[test]
    fn import_base_uses_folder_holding_nostd() {
        assert_eq!(
            import_base(Path::new("/w/.nostd/workspace.json")),
            Some(PathBuf::from("/w"))
        );
        assert_eq!(
            import_base(Path::new("/w/shared.json")),
            Some(PathBuf::from("/w"))
        );
    }

    #[test]
    fn template_has_structure_without_paths() {
        let g = group(vec![
            repo("u-1", "api", "/abs/api", &[]),
            repo("u-2", "api", "/abs/api2", &["u-1"]),
        ]);
        let t = build_template_repos(&g).unwrap();
        assert_eq!(t[1].id, "api-2");
        assert_eq!(t[1].depends_on, vec!["api".to_string()]);
        let text = serde_json::to_string(&t).unwrap();
        assert!(!text.contains("/abs"));
    }
}
