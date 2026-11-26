use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::AppError;

const MAX_MANIFEST_BYTES: u64 = 128 * 1024;
const MAX_EXTENSION_MEMORY_MB: u32 = 256;
const MAX_EXTENSION_EXEC_MS: u32 = 10_000;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionCapabilities {
    #[serde(default)]
    pub workspace_read: Vec<String>,
    #[serde(default)]
    pub workspace_write: Vec<String>,
    #[serde(default)]
    pub commands_allowlist: Vec<String>,
    #[serde(default)]
    pub network_hosts: Vec<String>,
    #[serde(default)]
    pub ui_panels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionLimits {
    #[serde(default = "default_memory_mb")]
    pub max_memory_mb: u32,
    #[serde(default = "default_exec_ms")]
    pub max_execution_ms: u32,
}

fn default_memory_mb() -> u32 {
    32
}

fn default_exec_ms() -> u32 {
    1500
}

impl Default for ExtensionLimits {
    fn default() -> Self {
        Self {
            max_memory_mb: default_memory_mb(),
            max_execution_ms: default_exec_ms(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionManifest {
    pub id: String,
    pub name: Option<String>,
    pub version: String,
    pub runtime: String,
    pub entrypoint: Option<String>,
    #[serde(default)]
    pub capabilities: ExtensionCapabilities,
    #[serde(default)]
    pub limits: ExtensionLimits,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionRecord {
    pub id: String,
    pub name: String,
    pub version: String,
    pub runtime: String,
    pub entrypoint: Option<String>,
    pub manifest_path: String,
    pub capabilities: ExtensionCapabilities,
    pub limits: ExtensionLimits,
    pub valid: bool,
    pub validation_error: Option<String>,
    pub enabled: bool,
}

fn is_valid_extension_id(id: &str) -> bool {
    let len = id.len();
    (2..=64).contains(&len)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn validate_relative_entrypoint(entry: &str) -> Result<(), String> {
    if entry.is_empty() || entry.contains('\0') {
        return Err("Entrypoint cannot be empty or contain NUL".to_string());
    }
    let p = Path::new(entry);
    if p.is_absolute() {
        return Err("Entrypoint must be relative to the extension directory".to_string());
    }
    for comp in p.components() {
        if matches!(
            comp,
            std::path::Component::ParentDir | std::path::Component::RootDir
        ) {
            return Err("Entrypoint cannot escape extension directory".to_string());
        }
    }
    Ok(())
}

fn validate_manifest(manifest: &ExtensionManifest, ext_dir: &Path) -> Option<String> {
    if !is_valid_extension_id(&manifest.id) {
        return Some("Invalid extension id (allowed: 2-64 chars [a-zA-Z0-9._-])".to_string());
    }
    if manifest.version.trim().is_empty() || manifest.version.len() > 32 {
        return Some("Invalid extension version".to_string());
    }
    match manifest.runtime.as_str() {
        "declarative" => {}
        "wasm-component" | "helper-process" => {
            let Some(ref entry) = manifest.entrypoint else {
                return Some(format!(
                    "Runtime `{}` requires a relative entrypoint",
                    manifest.runtime
                ));
            };
            if let Err(reason) = validate_relative_entrypoint(entry) {
                return Some(reason);
            }
            let resolved = ext_dir.join(entry);
            if let Ok(canon_dir) = fs::canonicalize(ext_dir) {
                if let Ok(canon_entry) = fs::canonicalize(&resolved) {
                    if !canon_entry.starts_with(&canon_dir) {
                        return Some("Entrypoint symlink escapes extension directory".to_string());
                    }
                }
            }
        }
        other => {
            return Some(format!(
                "Unsupported runtime `{other}` (expected declarative, wasm-component, or helper-process)"
            ));
        }
    }
    if manifest.limits.max_memory_mb == 0 || manifest.limits.max_memory_mb > MAX_EXTENSION_MEMORY_MB
    {
        return Some(format!(
            "maxMemoryMb must be between 1 and {MAX_EXTENSION_MEMORY_MB}"
        ));
    }
    if manifest.limits.max_execution_ms < 50
        || manifest.limits.max_execution_ms > MAX_EXTENSION_EXEC_MS
    {
        return Some(format!(
            "maxExecutionMs must be between 50 and {MAX_EXTENSION_EXEC_MS}"
        ));
    }
    if manifest
        .capabilities
        .network_hosts
        .iter()
        .any(|h| h.trim() == "*" || h.contains('*'))
    {
        return Some("Wildcard networkHosts (`*`) are prohibited".to_string());
    }
    None
}

/// Discovers and validates capability-scoped extensions under `<workspace>/.nostd/extensions/`.
pub fn discover_extensions(
    workspace_root: &Path,
    enabled_ids: &[String],
) -> Result<Vec<ExtensionRecord>, AppError> {
    let canon_root = fs::canonicalize(workspace_root)
        .map_err(|e| AppError::InvalidPath(format!("Invalid workspace root: {e}")))?;
    let ext_root = canon_root.join(".nostd").join("extensions");
    if !ext_root.exists() {
        return Ok(Vec::new());
    }
    let canon_ext_root = fs::canonicalize(&ext_root)
        .map_err(|e| AppError::InvalidPath(format!("Invalid extensions dir: {e}")))?;
    if !canon_ext_root.starts_with(&canon_root) {
        return Err(AppError::InvalidPath(
            "Extensions directory escapes workspace root".into(),
        ));
    }

    let mut records = Vec::new();
    let entries = fs::read_dir(&canon_ext_root).map_err(|e| AppError::Io(e.to_string()))?;
    for entry in entries.flatten() {
        let dir_path: PathBuf = entry.path();
        if !dir_path.is_dir() {
            continue;
        }
        let Ok(canon_dir) = fs::canonicalize(&dir_path) else {
            continue;
        };
        if !canon_dir.starts_with(&canon_ext_root) {
            continue;
        }
        let manifest_path = canon_dir.join("nostd-extension.json");
        if !manifest_path.is_file() {
            continue;
        }
        let Ok(meta) = fs::metadata(&manifest_path) else {
            continue;
        };
        if meta.len() > MAX_MANIFEST_BYTES {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&manifest_path) else {
            continue;
        };
        match serde_json::from_str::<ExtensionManifest>(&raw) {
            Ok(manifest) => {
                let validation_error = validate_manifest(&manifest, &canon_dir);
                let valid = validation_error.is_none();
                let enabled = valid && enabled_ids.iter().any(|id| id == &manifest.id);
                let display_name = manifest
                    .name
                    .clone()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| manifest.id.clone());
                records.push(ExtensionRecord {
                    id: manifest.id,
                    name: display_name,
                    version: manifest.version,
                    runtime: manifest.runtime,
                    entrypoint: manifest.entrypoint,
                    manifest_path: manifest_path.to_string_lossy().to_string(),
                    capabilities: manifest.capabilities,
                    limits: manifest.limits,
                    valid,
                    validation_error,
                    enabled,
                });
            }
            Err(err) => {
                let fallback_id = canon_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("invalid-extension")
                    .to_string();
                records.push(ExtensionRecord {
                    id: fallback_id.clone(),
                    name: fallback_id,
                    version: "0.0.0".to_string(),
                    runtime: "unknown".to_string(),
                    entrypoint: None,
                    manifest_path: manifest_path.to_string_lossy().to_string(),
                    capabilities: ExtensionCapabilities::default(),
                    limits: ExtensionLimits::default(),
                    valid: false,
                    validation_error: Some(format!("Invalid manifest JSON: {err}")),
                    enabled: false,
                });
            }
        }
    }

    records.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn discovers_and_validates_capability_scoped_extensions() {
        let dir = tempdir().expect("tempdir");
        let ext_valid = dir.path().join(".nostd/extensions/docker-lint");
        let ext_bad = dir.path().join(".nostd/extensions/bad-net");
        fs::create_dir_all(&ext_valid).expect("mkdir valid");
        fs::create_dir_all(&ext_bad).expect("mkdir bad");

        fs::write(
            ext_valid.join("nostd-extension.json"),
            r#"{
                "id": "org.example.docker-lint",
                "name": "Docker Lint",
                "version": "0.1.0",
                "runtime": "wasm-component",
                "entrypoint": "dist/plugin.wasm",
                "capabilities": {
                    "workspaceRead": ["Dockerfile"],
                    "uiPanels": ["sidebar-diagnostics"]
                },
                "limits": { "maxMemoryMb": 32, "maxExecutionMs": 1500 }
            }"#,
        )
        .expect("write valid manifest");

        fs::write(
            ext_bad.join("nostd-extension.json"),
            r#"{
                "id": "org.example.bad-net",
                "version": "0.1.0",
                "runtime": "helper-process",
                "entrypoint": "../escape.sh",
                "capabilities": { "networkHosts": ["*"] },
                "limits": { "maxMemoryMb": 32, "maxExecutionMs": 1500 }
            }"#,
        )
        .expect("write bad manifest");

        let list = discover_extensions(dir.path(), &["org.example.docker-lint".to_string()])
            .expect("discover");
        assert_eq!(list.len(), 2);

        let bad = list
            .iter()
            .find(|e| e.id == "org.example.bad-net")
            .expect("bad entry");
        assert!(!bad.valid);
        assert!(!bad.enabled);
        assert!(bad.validation_error.is_some());

        let ok = list
            .iter()
            .find(|e| e.id == "org.example.docker-lint")
            .expect("valid entry");
        assert!(ok.valid);
        assert!(ok.enabled);
        assert_eq!(ok.name, "Docker Lint");
    }
}
