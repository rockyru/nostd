use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::error::AppError;
#[cfg(target_os = "linux")]
use crate::platform;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExternalEditorId {
    VsCode,
    Zed,
}

impl ExternalEditorId {
    pub fn display_name(self) -> &'static str {
        match self {
            Self::VsCode => "Visual Studio Code",
            Self::Zed => "Zed",
        }
    }

    pub fn app_bundle_path(self) -> &'static str {
        match self {
            Self::VsCode => "/Applications/Visual Studio Code.app",
            Self::Zed => "/Applications/Zed.app",
        }
    }

    fn resolved_path(self) -> Option<PathBuf> {
        #[cfg(target_os = "macos")]
        {
            let p = PathBuf::from(self.app_bundle_path());
            p.exists().then_some(p)
        }
        #[cfg(target_os = "linux")]
        {
            match self {
                Self::VsCode => platform::resolve_allowlisted_binary(
                    "code",
                    &["/usr/bin/code", "/usr/local/bin/code", "/snap/bin/code"],
                    &[],
                    true,
                ),
                Self::Zed => platform::resolve_allowlisted_binary(
                    "zed",
                    &["/usr/bin/zed", "/usr/local/bin/zed"],
                    &[],
                    true,
                ),
            }
        }
        #[cfg(target_os = "windows")]
        {
            let mut candidates: Vec<PathBuf> = Vec::new();
            let local_app = std::env::var_os("LOCALAPPDATA")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            match self {
                Self::VsCode => {
                    if let Some(base) = local_app {
                        candidates.push(
                            base.join("Programs")
                                .join("Microsoft VS Code")
                                .join("Code.exe"),
                        );
                    }
                    candidates.push(PathBuf::from(
                        r"C:\Program Files\Microsoft VS Code\Code.exe",
                    ));
                }
                Self::Zed => {
                    if let Some(base) = local_app {
                        candidates.push(base.join("Zed").join("Zed.exe"));
                        candidates.push(base.join("Programs").join("Zed").join("Zed.exe"));
                    }
                }
            }
            candidates.into_iter().find(|p| p.is_file())
        }
    }

    fn display_candidate_path(self) -> String {
        if let Some(found) = self.resolved_path() {
            return found.to_string_lossy().to_string();
        }
        #[cfg(target_os = "macos")]
        {
            self.app_bundle_path().to_string()
        }
        #[cfg(target_os = "linux")]
        {
            match self {
                Self::VsCode => "/usr/bin/code".to_string(),
                Self::Zed => "/usr/bin/zed".to_string(),
            }
        }
        #[cfg(target_os = "windows")]
        {
            match self {
                Self::VsCode => r"%LOCALAPPDATA%\Programs\Microsoft VS Code\Code.exe".to_string(),
                Self::Zed => r"%LOCALAPPDATA%\Zed\Zed.exe".to_string(),
            }
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalEditorInfo {
    pub id: ExternalEditorId,
    pub name: String,
    pub app_path: String,
    pub available: bool,
}

pub fn detect_external_editors() -> Vec<ExternalEditorInfo> {
    [ExternalEditorId::VsCode, ExternalEditorId::Zed]
        .into_iter()
        .map(|id| {
            let resolved = id.resolved_path();
            ExternalEditorInfo {
                id,
                name: id.display_name().to_string(),
                app_path: resolved
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| id.display_candidate_path()),
                available: resolved.is_some(),
            }
        })
        .collect()
}

pub fn build_open_args(
    editor: ExternalEditorId,
    target_path: &Path,
) -> Result<Vec<String>, AppError> {
    let app_path = editor
        .resolved_path()
        .ok_or_else(|| AppError::EditorNotFound(editor.display_name().to_string()))?;
    if !target_path.exists() {
        return Err(AppError::NotFound(target_path.display().to_string()));
    }
    #[cfg(target_os = "macos")]
    {
        Ok(vec![
            "-a".to_string(),
            app_path.to_string_lossy().to_string(),
            target_path.to_string_lossy().to_string(),
        ])
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app_path;
        Ok(vec![target_path.to_string_lossy().to_string()])
    }
}

pub fn open_in_external_editor(
    editor: ExternalEditorId,
    target_path: &Path,
) -> Result<(), AppError> {
    let args = build_open_args(editor, target_path)?;
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/bin/open")
        .args(&args)
        .status()
        .map_err(|e| AppError::Io(format!("Failed to invoke /usr/bin/open: {e}")))?;

    #[cfg(not(target_os = "macos"))]
    let status = {
        let app_path = editor
            .resolved_path()
            .ok_or_else(|| AppError::EditorNotFound(editor.display_name().to_string()))?;
        Command::new(&app_path)
            .args(&args)
            .status()
            .map_err(|e| AppError::Io(format!("Failed to invoke {}: {e}", app_path.display())))?
    };

    if !status.success() {
        return Err(AppError::Io(format!(
            "External editor launcher exited with status {status}"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn detect_returns_both_editors_with_paths() {
        let editors = detect_external_editors();
        assert_eq!(editors.len(), 2);
        assert_eq!(editors[0].id, ExternalEditorId::VsCode);
        assert_eq!(editors[1].id, ExternalEditorId::Zed);
    }

    #[test]
    fn build_open_args_uses_argument_array_and_rejects_missing_target() {
        let dir = tempdir().expect("tempdir");
        let missing = dir.path().join("nope.ts");

        // Regardless of whether VS Code is installed, missing target or missing app yields a typed error
        let err = build_open_args(ExternalEditorId::VsCode, &missing).expect_err("must reject");
        assert!(matches!(
            err,
            AppError::NotFound(_) | AppError::EditorNotFound(_)
        ));
    }
}
