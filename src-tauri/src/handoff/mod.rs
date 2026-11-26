use std::path::Path;
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::error::AppError;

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
            let app_path = id.app_bundle_path().to_string();
            let available = Path::new(&app_path).exists();
            ExternalEditorInfo {
                id,
                name: id.display_name().to_string(),
                app_path,
                available,
            }
        })
        .collect()
}

pub fn build_open_args(
    editor: ExternalEditorId,
    target_path: &Path,
) -> Result<Vec<String>, AppError> {
    let app_path = editor.app_bundle_path();
    if !Path::new(app_path).exists() {
        return Err(AppError::EditorNotFound(editor.display_name().to_string()));
    }
    if !target_path.exists() {
        return Err(AppError::NotFound(target_path.display().to_string()));
    }
    Ok(vec![
        "-a".to_string(),
        app_path.to_string(),
        target_path.to_string_lossy().to_string(),
    ])
}

pub fn open_in_external_editor(
    editor: ExternalEditorId,
    target_path: &Path,
) -> Result<(), AppError> {
    let args = build_open_args(editor, target_path)?;
    let status = Command::new("/usr/bin/open")
        .args(&args)
        .status()
        .map_err(|e| AppError::Io(format!("Failed to invoke /usr/bin/open: {e}")))?;

    if !status.success() {
        return Err(AppError::Io(format!(
            "/usr/bin/open exited with status {status}"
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
