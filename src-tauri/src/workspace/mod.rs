pub mod dependency_graph;
pub mod portable;
pub mod project_config;
pub mod scope;
pub mod search;
pub mod task_orchestration;
pub mod validation_config;
pub mod watcher;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::Serialize;
use uuid::Uuid;

use crate::error::AppError;

pub const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// Largest image/PDF the editor will display.
pub const MAX_MEDIA_BYTES: u64 = 25 * 1024 * 1024;

/// MIME type for file types the editor can display as media, by extension.
pub fn media_mime_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "pdf" => "application/pdf",
        _ => return None,
    })
}

/// True for files that open in the system browser instead of the editor.
pub fn is_html_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| matches!(e.to_ascii_lowercase().as_str(), "html" | "htm"))
        .unwrap_or(false)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaFile {
    pub relative_path: String,
    pub mime_type: String,
    pub data_base64: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceInfo {
    pub canonical_path: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DirEntry {
    pub name: String,
    pub relative_path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    pub relative_path: String,
    pub content: String,
    pub size_bytes: u64,
    pub modified_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    pub relative_path: String,
    pub size_bytes: u64,
    pub modified_ms: Option<u64>,
}

#[derive(Debug, Default)]
pub struct WorkspaceService {
    root: Mutex<Option<PathBuf>>,
}

impl WorkspaceService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_workspace(&self, path: &Path) -> Result<WorkspaceInfo, AppError> {
        let canonical = fs::canonicalize(path).map_err(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                AppError::NotFound(path.display().to_string())
            } else {
                AppError::InvalidPath(format!("{}: {err}", path.display()))
            }
        })?;

        if !canonical.is_dir() {
            return Err(AppError::InvalidPath(format!(
                "{} is not a directory",
                canonical.display()
            )));
        }

        let name = canonical
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace")
            .to_string();

        let raw_path = canonical.to_string_lossy();
        let mut normalized_path = String::with_capacity(raw_path.len());
        let mut prev_slash = false;
        for ch in raw_path.chars() {
            if ch == '/' {
                if !prev_slash {
                    normalized_path.push(ch);
                }
                prev_slash = true;
            } else {
                normalized_path.push(ch);
                prev_slash = false;
            }
        }
        if normalized_path.len() > 1 {
            while normalized_path.ends_with('/') {
                normalized_path.pop();
            }
        }

        let info = WorkspaceInfo {
            canonical_path: normalized_path,
            name,
        };

        let mut guard = self
            .root
            .lock()
            .map_err(|_| AppError::Io("Workspace state lock poisoned".into()))?;
        *guard = Some(canonical);
        Ok(info)
    }

    pub fn get_workspace(&self) -> Result<Option<WorkspaceInfo>, AppError> {
        let guard = self
            .root
            .lock()
            .map_err(|_| AppError::Io("Workspace state lock poisoned".into()))?;
        Ok(guard.as_ref().map(|canonical| {
            let name = canonical
                .file_name()
                .and_then(|n| n.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("workspace")
                .to_string();
            WorkspaceInfo {
                canonical_path: canonical.to_string_lossy().to_string(),
                name,
            }
        }))
    }

    pub fn current_root(&self) -> Result<PathBuf, AppError> {
        let guard = self
            .root
            .lock()
            .map_err(|_| AppError::Io("Workspace state lock poisoned".into()))?;
        guard.clone().ok_or(AppError::WorkspaceNotOpen)
    }

    pub fn resolve_existing_target(
        &self,
        relative_path: Option<&str>,
    ) -> Result<PathBuf, AppError> {
        let root = self.current_root()?;
        match relative_path {
            None | Some("") | Some(".") => Ok(root),
            Some(rel) => resolve_existing_path(&root, rel),
        }
    }

    pub fn resolve_scoped_write_path(&self, relative_path: &str) -> Result<PathBuf, AppError> {
        let root = self.current_root()?;
        let clean = normalize_relative(relative_path)?;
        resolve_write_path(&root, &clean)
    }

    pub fn list_directory(&self, relative_path: Option<&str>) -> Result<Vec<DirEntry>, AppError> {
        let root = self.current_root()?;
        list_directory_in(&root, relative_path)
    }

    pub fn read_file(&self, relative_path: &str) -> Result<FileContent, AppError> {
        read_text_file_in(&self.current_root()?, relative_path)
    }

    /// Reads an image or PDF for display (see [`read_media_file_in`]).
    pub fn read_media_file(&self, relative_path: &str) -> Result<MediaFile, AppError> {
        read_media_file_in(&self.current_root()?, relative_path)
    }

    /// Resolves an HTML file inside the workspace for opening in the browser.
    pub fn resolve_html_file(&self, relative_path: &str) -> Result<PathBuf, AppError> {
        resolve_html_file_in(&self.current_root()?, relative_path)
    }

    pub fn write_file(&self, relative_path: &str, content: &str) -> Result<SaveResult, AppError> {
        self.write_file_checked(relative_path, content, None, true)
    }

    pub fn create_directory(&self, relative_path: &str) -> Result<String, AppError> {
        let root = self.current_root()?;
        let norm = normalize_relative(relative_path)?;
        let candidate = root.join(&norm);

        // Verify the deepest existing ancestor stays within the canonical workspace root.
        let mut ancestor = candidate.as_path();
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .ok_or_else(|| AppError::InvalidPath("Path has no existing ancestor".into()))?;
        }
        let canonical_ancestor =
            fs::canonicalize(ancestor).map_err(|err| AppError::Io(err.to_string()))?;
        if !canonical_ancestor.starts_with(&root) {
            return Err(AppError::PathEscape(norm.display().to_string()));
        }

        if let Ok(meta) = fs::symlink_metadata(&candidate) {
            if !meta.is_dir() {
                return Err(AppError::InvalidPath(format!(
                    "{} already exists and is not a directory",
                    norm.display()
                )));
            }
            return Ok(path_to_slash(&norm));
        }

        fs::create_dir_all(&candidate).map_err(|err| AppError::Io(err.to_string()))?;
        Ok(path_to_slash(&norm))
    }

    /// Deletes a file or directory inside the canonical workspace root.
    pub fn delete_entry(&self, relative_path: &str) -> Result<(), AppError> {
        let root = self.current_root()?;
        let norm = normalize_relative(relative_path)?;
        if norm.as_os_str().is_empty() {
            return Err(AppError::InvalidPath(
                "Cannot delete workspace root".to_string(),
            ));
        }
        // A symlink is removed itself; its target is never followed or deleted.
        let candidate = root.join(&norm);
        if fs::symlink_metadata(&candidate).is_ok_and(|m| m.file_type().is_symlink()) {
            let parent = candidate
                .parent()
                .ok_or_else(|| AppError::InvalidPath("Missing parent directory".into()))?;
            let parent = fs::canonicalize(parent).map_err(|e| AppError::Io(e.to_string()))?;
            if !parent.starts_with(&root) {
                return Err(AppError::PathEscape(norm.display().to_string()));
            }
            let name = candidate
                .file_name()
                .ok_or_else(|| AppError::InvalidPath("Missing file name".into()))?;
            return fs::remove_file(parent.join(name)).map_err(|e| AppError::Io(e.to_string()));
        }
        let target = resolve_existing_path(&root, &path_to_slash(&norm))?;
        if target == root {
            return Err(AppError::InvalidPath(
                "Cannot delete workspace root".to_string(),
            ));
        }
        if target.is_dir() {
            fs::remove_dir_all(&target).map_err(|e| AppError::Io(e.to_string()))?;
        } else {
            fs::remove_file(&target).map_err(|e| AppError::Io(e.to_string()))?;
        }
        Ok(())
    }

    pub fn write_file_checked(
        &self,
        relative_path: &str,
        content: &str,
        expected_modified_ms: Option<u64>,
        force: bool,
    ) -> Result<SaveResult, AppError> {
        let content_len = content.len() as u64;
        if content_len > MAX_FILE_BYTES {
            return Err(AppError::FileTooLarge {
                max_bytes: MAX_FILE_BYTES,
                actual_bytes: content_len,
            });
        }

        let root = self.current_root()?;
        let norm = normalize_relative(relative_path)?;
        let final_target = resolve_write_path(&root, &norm)?;

        if !force {
            if let Some(expected) = expected_modified_ms {
                if let Ok(existing_meta) = fs::metadata(&final_target) {
                    let current = modified_ms(&existing_meta);
                    if current != Some(expected) {
                        return Err(AppError::FileConflict {
                            relative_path: path_to_slash(&norm),
                            disk_modified_ms: current,
                            expected_modified_ms: Some(expected),
                        });
                    }
                }
            }
        }

        atomic_replace(&final_target, content.as_bytes())?;

        let meta = fs::metadata(&final_target)?;
        Ok(SaveResult {
            relative_path: path_to_slash(&norm),
            size_bytes: meta.len(),
            modified_ms: modified_ms(&meta),
        })
    }
}

/// Replaces `final_target` atomically: writes a temporary file in the same
/// directory, `sync_all`s it and renames it over the target. An existing
/// target keeps its permissions (e.g. the executable bit). The caller has
/// already validated `final_target` (scope, symlinks).
pub(crate) fn atomic_replace(final_target: &Path, bytes: &[u8]) -> Result<(), AppError> {
    let parent = final_target
        .parent()
        .ok_or_else(|| AppError::InvalidPath("Missing parent directory".into()))?;
    let tmp_path = parent.join(format!(".nostd-tmp-{}", Uuid::new_v4()));

    let write_result = (|| -> Result<(), AppError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        file.write_all(bytes)?;
        if let Ok(existing) = fs::metadata(final_target) {
            file.set_permissions(existing.permissions())?;
        }
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, final_target)?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    Ok(())
}

pub(crate) fn normalize_relative(relative_path: &str) -> Result<PathBuf, AppError> {
    if relative_path.is_empty() || relative_path.contains('\0') {
        return Err(AppError::InvalidPath(
            "Relative path cannot be empty or contain NUL bytes".into(),
        ));
    }

    let path = Path::new(relative_path);
    if path.is_absolute() || relative_path.starts_with('/') || relative_path.starts_with('\\') {
        return Err(AppError::PathEscape(relative_path.to_string()));
    }

    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(AppError::PathEscape(relative_path.to_string()));
            }
        }
    }

    if clean.as_os_str().is_empty() {
        return Err(AppError::InvalidPath(
            "Relative path resolves to root".into(),
        ));
    }

    Ok(clean)
}

/// Lists one directory of `root` (a canonical repository root), refusing
/// paths and symlinks that escape it.
pub fn list_directory_in(
    root: &Path,
    relative_path: Option<&str>,
) -> Result<Vec<DirEntry>, AppError> {
    let root = root.to_path_buf();
    let (target_dir, prefix) = match relative_path {
        None | Some("") | Some(".") => (root.clone(), String::new()),
        Some(rel) => {
            let norm = normalize_relative(rel)?;
            let resolved = resolve_existing_path(&root, rel)?;
            (resolved, path_to_slash(&norm))
        }
    };

    if !target_dir.is_dir() {
        return Err(AppError::InvalidPath(format!(
            "{} is not a directory",
            target_dir.display()
        )));
    }

    let mut entries = Vec::new();
    for item in fs::read_dir(&target_dir)? {
        let entry = item?;
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy().to_string();
        if name == ".DS_Store" {
            continue;
        }

        let entry_path = entry.path();
        let sym_meta = fs::symlink_metadata(&entry_path)?;
        let is_symlink = sym_meta.file_type().is_symlink();

        let (is_dir, size_bytes) = if is_symlink {
            match fs::canonicalize(&entry_path) {
                Ok(canon) if canon.starts_with(&root) => match fs::metadata(&canon) {
                    Ok(meta) => (
                        meta.is_dir(),
                        if meta.is_file() {
                            Some(meta.len())
                        } else {
                            None
                        },
                    ),
                    Err(_) => (false, None),
                },
                _ => (false, None),
            }
        } else {
            let is_dir = sym_meta.is_dir();
            let size_bytes = if sym_meta.is_file() {
                Some(sym_meta.len())
            } else {
                None
            };
            (is_dir, size_bytes)
        };

        let relative_path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };

        entries.push(DirEntry {
            name,
            relative_path,
            is_dir,
            is_symlink,
            size_bytes,
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    Ok(entries)
}

/// Reads a UTF-8 text file under `root` (traversal/symlink checks, size cap,
/// binary refused). Shared by the open folder and agent worktrees.
pub fn read_text_file_in(root: &Path, relative_path: &str) -> Result<FileContent, AppError> {
    let norm = normalize_relative(relative_path)?;
    let canonical = resolve_existing_path(root, relative_path)?;

    let meta = fs::metadata(&canonical)?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(format!(
            "{relative_path} is not a regular file"
        )));
    }

    if meta.len() > MAX_FILE_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_FILE_BYTES,
            actual_bytes: meta.len(),
        });
    }

    let bytes = fs::read(&canonical)?;
    if bytes.contains(&0) {
        return Err(AppError::BinaryOrInvalidUtf8(relative_path.to_string()));
    }

    let content = String::from_utf8(bytes)
        .map_err(|_| AppError::BinaryOrInvalidUtf8(relative_path.to_string()))?;

    Ok(FileContent {
        relative_path: path_to_slash(&norm),
        content,
        size_bytes: meta.len(),
        modified_ms: modified_ms(&meta),
    })
}

/// Reads an image or PDF under `root` for display. Only allowlisted media
/// types (same traversal/symlink checks as text reads), up to `MAX_MEDIA_BYTES`.
pub fn read_media_file_in(root: &Path, relative_path: &str) -> Result<MediaFile, AppError> {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let norm = normalize_relative(relative_path)?;
    let canonical = resolve_existing_path(root, relative_path)?;
    let mime = media_mime_type(&canonical).ok_or_else(|| {
        AppError::InvalidPath(format!("{relative_path} is not a supported image or PDF"))
    })?;
    let meta = fs::metadata(&canonical)?;
    if !meta.is_file() {
        return Err(AppError::InvalidPath(format!(
            "{relative_path} is not a regular file"
        )));
    }
    if meta.len() > MAX_MEDIA_BYTES {
        return Err(AppError::FileTooLarge {
            max_bytes: MAX_MEDIA_BYTES,
            actual_bytes: meta.len(),
        });
    }
    let bytes = fs::read(&canonical)?;
    Ok(MediaFile {
        relative_path: path_to_slash(&norm),
        mime_type: mime.to_string(),
        data_base64: STANDARD.encode(&bytes),
        size_bytes: meta.len(),
    })
}

/// Resolves an existing `.html`/`.htm` file under `root`.
pub fn resolve_html_file_in(root: &Path, relative_path: &str) -> Result<PathBuf, AppError> {
    let canonical = resolve_existing_path(root, relative_path)?;
    if !is_html_path(&canonical) || !canonical.is_file() {
        return Err(AppError::InvalidPath(format!(
            "{relative_path} is not an HTML file"
        )));
    }
    Ok(canonical)
}

fn resolve_existing_path(root: &Path, relative_path: &str) -> Result<PathBuf, AppError> {
    let rel = normalize_relative(relative_path)?;
    let candidate = root.join(&rel);

    if let Err(err) = fs::symlink_metadata(&candidate) {
        if err.kind() == std::io::ErrorKind::NotFound {
            return Err(AppError::NotFound(relative_path.to_string()));
        }
        return Err(AppError::Io(err.to_string()));
    }

    let canonical = fs::canonicalize(&candidate).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::PathEscape(format!("Dangling or unreadable path: {relative_path}"))
        } else {
            AppError::Io(err.to_string())
        }
    })?;

    if !canonical.starts_with(root) {
        return Err(AppError::PathEscape(relative_path.to_string()));
    }

    Ok(canonical)
}

fn resolve_write_path(root: &Path, clean_rel: &Path) -> Result<PathBuf, AppError> {
    let candidate = root.join(clean_rel);

    match fs::symlink_metadata(&candidate) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                let canonical = fs::canonicalize(&candidate).map_err(|_| {
                    AppError::PathEscape(format!(
                        "Refusing to write through dangling symlink: {}",
                        clean_rel.display()
                    ))
                })?;
                if !canonical.starts_with(root) {
                    return Err(AppError::PathEscape(clean_rel.display().to_string()));
                }
            }
            if meta.is_dir() {
                return Err(AppError::InvalidPath(format!(
                    "{} is a directory",
                    clean_rel.display()
                )));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(AppError::Io(err.to_string())),
    }

    let parent = candidate
        .parent()
        .ok_or_else(|| AppError::InvalidPath("Path has no parent".into()))?;
    let canonical_parent = fs::canonicalize(parent).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            AppError::NotFound(parent.display().to_string())
        } else {
            AppError::Io(err.to_string())
        }
    })?;

    if !canonical_parent.starts_with(root) {
        return Err(AppError::PathEscape(clean_rel.display().to_string()));
    }

    let file_name = candidate
        .file_name()
        .ok_or_else(|| AppError::InvalidPath("Missing file name".into()))?;
    Ok(canonical_parent.join(file_name))
}

pub(crate) fn path_to_slash(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().to_string())
        .collect::<Vec<_>>()
        .join("/")
}

fn modified_ms(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    #[test]
    fn opens_canonical_workspace_and_rejects_missing() {
        let dir = tempdir().expect("tempdir");
        let svc = WorkspaceService::new();

        let opened = svc.open_workspace(dir.path()).expect("open valid dir");
        let expected = fs::canonicalize(dir.path()).expect("canon");
        assert_eq!(opened.canonical_path, expected.to_string_lossy());

        let missing = dir.path().join("does-not-exist");
        let err = svc.open_workspace(&missing).expect_err("missing must fail");
        assert_eq!(err.code(), "NOT_FOUND");
    }

    #[test]
    fn deleting_a_symlink_keeps_its_target() {
        let root = tempdir().expect("root");
        let outside = tempdir().expect("outside");
        fs::write(root.path().join("real.txt"), "keep").expect("write");
        fs::create_dir(root.path().join("real_dir")).expect("mkdir");
        fs::write(root.path().join("real_dir/in.txt"), "keep").expect("write");
        fs::write(outside.path().join("out.txt"), "keep").expect("write");
        symlink(root.path().join("real.txt"), root.path().join("link.txt")).expect("link");
        symlink(root.path().join("real_dir"), root.path().join("link_dir")).expect("link");
        symlink(outside.path().join("out.txt"), root.path().join("out_link")).expect("link");
        symlink(root.path().join("gone"), root.path().join("dangling")).expect("link");
        symlink(outside.path(), root.path().join("out_dir")).expect("link");

        let svc = WorkspaceService::new();
        svc.open_workspace(root.path()).expect("open");
        for link in ["link.txt", "link_dir", "out_link", "dangling"] {
            svc.delete_entry(link).expect("delete link");
            assert!(fs::symlink_metadata(root.path().join(link)).is_err());
        }
        assert!(root.path().join("real.txt").exists());
        assert!(root.path().join("real_dir/in.txt").exists());
        assert!(outside.path().join("out.txt").exists());

        // A link reached through a directory link that leaves the workspace is refused.
        symlink(outside.path().join("out.txt"), outside.path().join("inner")).expect("link");
        let err = svc.delete_entry("out_dir/inner").expect_err("escape");
        assert_eq!(err.code(), "PATH_ESCAPE");
        assert!(fs::symlink_metadata(outside.path().join("inner")).is_ok());
    }

    #[test]
    fn saving_keeps_the_file_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempdir().expect("root");
        let script = root.path().join("run.sh");
        fs::write(&script, "#!/bin/sh\n").expect("write");
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).expect("chmod");

        let svc = WorkspaceService::new();
        svc.open_workspace(root.path()).expect("open");
        svc.write_file("run.sh", "#!/bin/sh\necho hi\n")
            .expect("save");
        let mode = fs::metadata(&script).expect("meta").permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn rejects_traversal_and_absolute_escapes() {
        let root = tempdir().expect("root");
        let outside = tempdir().expect("outside");
        fs::write(outside.path().join("secret.txt"), "top-secret").expect("write secret");

        let svc = WorkspaceService::new();
        svc.open_workspace(root.path()).expect("open");

        let err_parent = svc
            .read_file("../secret.txt")
            .expect_err("parent traversal must fail");
        assert_eq!(err_parent.code(), "PATH_ESCAPE");

        let abs = outside.path().join("secret.txt");
        let err_abs = svc
            .read_file(abs.to_str().expect("utf8"))
            .expect_err("absolute outside path must fail");
        assert_eq!(err_abs.code(), "PATH_ESCAPE");

        let err_write = svc
            .write_file("../pwned.txt", "bad")
            .expect_err("parent write must fail");
        assert_eq!(err_write.code(), "PATH_ESCAPE");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escapes_for_read_and_write() {
        let root = tempdir().expect("root");
        let outside = tempdir().expect("outside");
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "secret").expect("write secret");

        symlink(&secret, root.path().join("leak.txt")).expect("create file symlink");
        symlink(outside.path(), root.path().join("out_dir")).expect("create dir symlink");

        let svc = WorkspaceService::new();
        svc.open_workspace(root.path()).expect("open");

        let err_read = svc
            .read_file("leak.txt")
            .expect_err("symlink read escape must fail");
        assert_eq!(err_read.code(), "PATH_ESCAPE");

        let err_write_link = svc
            .write_file("leak.txt", "overwrite")
            .expect_err("symlink file write escape must fail");
        assert_eq!(err_write_link.code(), "PATH_ESCAPE");

        let err_write_dir = svc
            .write_file("out_dir/new.txt", "overwrite")
            .expect_err("symlink dir write escape must fail");
        assert_eq!(err_write_dir.code(), "PATH_ESCAPE");
    }

    #[test]
    fn media_reads_only_allowlisted_types_inside_the_workspace() {
        let root = tempdir().expect("root");
        let outside = tempdir().expect("outside");
        let svc = WorkspaceService::new();
        svc.open_workspace(root.path()).expect("open");

        fs::write(root.path().join("logo.PNG"), b"\x89PNG\r\n\x1a\n\x00\x01").expect("png");
        let media = svc.read_media_file("logo.PNG").expect("png reads");
        assert_eq!(media.mime_type, "image/png");
        assert_eq!(media.size_bytes, 10);
        assert_eq!(media.data_base64, "iVBORw0KGgoAAQ==");

        fs::write(root.path().join("doc.pdf"), b"%PDF-1.7").expect("pdf");
        assert_eq!(
            svc.read_media_file("doc.pdf").expect("pdf").mime_type,
            "application/pdf"
        );

        // Not a media type: refused even though the file exists.
        fs::write(root.path().join("secret.txt"), b"x").expect("txt");
        assert!(svc.read_media_file("secret.txt").is_err());
        // Traversal and symlink escapes are refused like read_file.
        assert!(svc.read_media_file("../logo.png").is_err());
        fs::write(outside.path().join("out.png"), b"x").expect("outside png");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                outside.path().join("out.png"),
                root.path().join("link.png"),
            )
            .expect("symlink");
            assert!(svc.read_media_file("link.png").is_err());
        }

        // HTML resolves only for .html/.htm files that exist in the workspace.
        fs::write(root.path().join("index.html"), "<p>hi</p>").expect("html");
        assert!(svc.resolve_html_file("index.html").is_ok());
        assert!(svc.resolve_html_file("secret.txt").is_err());
        assert!(svc.resolve_html_file("missing.html").is_err());
    }

    #[test]
    fn atomic_write_and_size_and_binary_guards() {
        let root = tempdir().expect("root");
        let svc = WorkspaceService::new();
        svc.open_workspace(root.path()).expect("open");

        svc.write_file("hello.txt", "world").expect("atomic write");
        let read_back = svc.read_file("hello.txt").expect("read back");
        assert_eq!(read_back.content, "world");

        // Ensure no temp files remain in workspace root
        let entries = fs::read_dir(root.path()).expect("read dir");
        for e in entries {
            let name = e.expect("entry").file_name().to_string_lossy().to_string();
            assert!(
                !name.starts_with(".nostd-tmp-"),
                "leftover tmp file: {name}"
            );
        }

        // Binary guard
        fs::write(root.path().join("bin.dat"), b"\x00\x01\x02").expect("write binary");
        let bin_err = svc.read_file("bin.dat").expect_err("binary rejected");
        assert_eq!(bin_err.code(), "BINARY_OR_INVALID_UTF8");

        // Size guard (> 2 MiB)
        let big = "a".repeat((MAX_FILE_BYTES as usize) + 1);
        let big_write_err = svc
            .write_file("big.txt", &big)
            .expect_err("oversized write rejected");
        assert_eq!(big_write_err.code(), "FILE_TOO_LARGE");

        // Conflict guard when disk mtime differs from expected
        let initial = svc.read_file("hello.txt").expect("read hello");
        let conflict_err = svc
            .write_file_checked(
                "hello.txt",
                "stale overwrite",
                initial.modified_ms.map(|m| m.saturating_sub(5000)),
                false,
            )
            .expect_err("stale write must detect conflict");
        assert_eq!(conflict_err.code(), "FILE_CONFLICT");

        let forced = svc
            .write_file_checked(
                "hello.txt",
                "forced overwrite",
                initial.modified_ms.map(|m| m.saturating_sub(5000)),
                true,
            )
            .expect("forced write succeeds");
        assert_eq!(forced.relative_path, "hello.txt");
    }
}
