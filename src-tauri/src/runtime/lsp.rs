use std::env;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::AppError;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct LspServerStatus {
    pub id: String,
    pub language: String,
    pub binary: String,
    pub installed: bool,
    pub binary_path: Option<String>,
    pub transport: String,
}

const KNOWN_LSP_SERVERS: &[(&str, &str, &str)] = &[
    ("rust-analyzer", "Rust", "rust-analyzer"),
    (
        "typescript-language-server",
        "TypeScript / JS",
        "typescript-language-server",
    ),
    ("vue-language-server", "Vue 3", "vue-language-server"),
    ("intelephense", "PHP / Laravel", "intelephense"),
    ("pyright", "Python", "pyright-langserver"),
    ("gopls", "Go", "gopls"),
];

pub fn discover_lsp_servers() -> Vec<LspServerStatus> {
    let path_var = env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = env::split_paths(&path_var).collect();

    KNOWN_LSP_SERVERS
        .iter()
        .map(|(id, lang, bin)| {
            let found = dirs.iter().map(|d| d.join(bin)).find(|p| p.is_file());
            LspServerStatus {
                id: (*id).to_string(),
                language: (*lang).to_string(),
                binary: (*bin).to_string(),
                installed: found.is_some(),
                binary_path: found.map(|p| p.to_string_lossy().to_string()),
                transport: "stdio".to_string(),
            }
        })
        .collect()
}

pub fn validate_local_preview_url(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return Err(AppError::InvalidPath("Preview URL length invalid".into()));
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_local_http = lower.starts_with("http://localhost:")
        || lower == "http://localhost"
        || lower.starts_with("http://localhost/")
        || lower.starts_with("http://127.0.0.1:")
        || lower == "http://127.0.0.1"
        || lower.starts_with("http://127.0.0.1/");

    if !is_local_http {
        return Err(AppError::InvalidPath(
            "Local browser preview only permits http://localhost or http://127.0.0.1 URLs".into(),
        ));
    }
    if trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return Err(AppError::InvalidPath(
            "Preview URL contains invalid whitespace or control characters".into(),
        ));
    }
    Ok(trimmed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_known_lsp_servers() {
        let list = discover_lsp_servers();
        assert_eq!(list.len(), 6);
        assert!(list.iter().any(|s| s.id == "rust-analyzer"));
        assert!(list.iter().any(|s| s.id == "vue-language-server"));
    }

    #[test]
    fn restricts_browser_preview_to_localhost_http() {
        assert!(validate_local_preview_url("http://localhost:5173/dashboard").is_ok());
        assert!(validate_local_preview_url("http://127.0.0.1:8000").is_ok());
        assert!(validate_local_preview_url("https://evil.example.com").is_err());
        assert!(validate_local_preview_url("javascript:alert(1)").is_err());
        assert!(validate_local_preview_url("file:///etc/passwd").is_err());
    }
}
