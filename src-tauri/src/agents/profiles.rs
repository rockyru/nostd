use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::AppError;

use super::protocol::Provider;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AgentAccountProfile {
    pub id: String,
    pub provider: Provider,
    pub label: String,
    pub config_dir: Option<String>,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProfilesManifest {
    profiles: Vec<AgentAccountProfile>,
}

fn default_profile(provider: Provider) -> AgentAccountProfile {
    AgentAccountProfile {
        id: "default".to_string(),
        provider,
        label: "Default".to_string(),
        config_dir: None,
        is_default: true,
    }
}

fn profiles_base_dir() -> Result<PathBuf, AppError> {
    let home = crate::platform::user_home_dir().ok_or_else(|| {
        AppError::AgentError("Home directory environment variable is not set".into())
    })?;
    Ok(home.join(".nostd").join("profiles"))
}

fn provider_slug(provider: Provider) -> &'static str {
    match provider {
        Provider::Antigravity => "antigravity",
        Provider::ClaudeTerminal => "claude-terminal",
        Provider::Codex => "codex",
        Provider::Local => "local",
        Provider::OpenRouter => "openrouter",
        Provider::OpenAiApi => "openai-api",
        Provider::AnthropicApi => "anthropic-api",
    }
}

fn sanitize_profile_slug(label: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in label.trim().chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_alphanumeric() {
            out.push(lower);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
        if out.len() >= 28 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() || trimmed == "default" {
        "account".to_string()
    } else {
        trimmed
    }
}

fn load_manifest_from(base_dir: &Path) -> Result<ProfilesManifest, AppError> {
    let manifest_path = base_dir.join("profiles.json");
    if !manifest_path.exists() {
        return Ok(ProfilesManifest::default());
    }
    let raw = fs::read_to_string(&manifest_path)
        .map_err(|e| AppError::AgentError(format!("Failed to read profiles manifest: {e}")))?;
    serde_json::from_str(&raw)
        .map_err(|e| AppError::AgentError(format!("Failed to parse profiles manifest: {e}")))
}

fn save_manifest_to(base_dir: &Path, manifest: &ProfilesManifest) -> Result<(), AppError> {
    fs::create_dir_all(base_dir)
        .map_err(|e| AppError::AgentError(format!("Failed to create profiles directory: {e}")))?;
    let manifest_path = base_dir.join("profiles.json");
    let tmp_path = base_dir.join(format!("profiles.json.tmp.{}", Uuid::new_v4()));
    let json = serde_json::to_string_pretty(manifest)
        .map_err(|e| AppError::AgentError(format!("Failed to serialize profiles: {e}")))?;
    fs::write(&tmp_path, json)
        .map_err(|e| AppError::AgentError(format!("Failed to write profiles manifest: {e}")))?;
    fs::rename(&tmp_path, &manifest_path)
        .map_err(|e| AppError::AgentError(format!("Failed to commit profiles manifest: {e}")))?;
    Ok(())
}

fn list_profiles_in(
    base_dir: &Path,
    provider: Provider,
) -> Result<Vec<AgentAccountProfile>, AppError> {
    let manifest = load_manifest_from(base_dir)?;
    let mut out = vec![default_profile(provider)];
    for p in manifest.profiles {
        if p.provider == provider {
            out.push(p);
        }
    }
    Ok(out)
}

fn create_profile_in(
    base_dir: &Path,
    provider: Provider,
    label: &str,
) -> Result<AgentAccountProfile, AppError> {
    let clean_label = label.trim();
    if clean_label.is_empty() {
        return Err(AppError::AgentError(
            "Account profile name cannot be empty".into(),
        ));
    }
    if clean_label.len() > 48 {
        return Err(AppError::AgentError(
            "Account profile name must be 48 characters or fewer".into(),
        ));
    }

    let mut manifest = load_manifest_from(base_dir)?;
    let base_slug = sanitize_profile_slug(clean_label);
    let suffix = Uuid::new_v4().to_string();
    let short_id = suffix.split('-').next().unwrap_or("1");
    let profile_id = format!("{base_slug}-{short_id}");

    let profile_dir = base_dir.join(provider_slug(provider)).join(&profile_id);
    fs::create_dir_all(&profile_dir)
        .map_err(|e| AppError::AgentError(format!("Failed to create profile directory: {e}")))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&profile_dir, fs::Permissions::from_mode(0o700));
    }

    let profile = AgentAccountProfile {
        id: profile_id,
        provider,
        label: clean_label.to_string(),
        config_dir: Some(profile_dir.to_string_lossy().to_string()),
        is_default: false,
    };
    manifest.profiles.push(profile.clone());
    save_manifest_to(base_dir, &manifest)?;
    Ok(profile)
}

fn delete_profile_in(
    base_dir: &Path,
    provider: Provider,
    profile_id: &str,
) -> Result<(), AppError> {
    if profile_id == "default" {
        return Err(AppError::AgentError(
            "Cannot delete the default account profile".into(),
        ));
    }
    let mut manifest = load_manifest_from(base_dir)?;
    let before = manifest.profiles.len();
    manifest
        .profiles
        .retain(|p| !(p.provider == provider && p.id == profile_id));
    if manifest.profiles.len() == before {
        return Err(AppError::NotFound(format!(
            "Account profile `{profile_id}` not found"
        )));
    }
    save_manifest_to(base_dir, &manifest)?;

    let profile_dir = base_dir.join(provider_slug(provider)).join(profile_id);
    if profile_dir.exists() && profile_dir.starts_with(base_dir) {
        let _ = fs::remove_dir_all(&profile_dir);
    }
    Ok(())
}

fn profile_env_in(
    base_dir: &Path,
    provider: Provider,
    profile_id: Option<&str>,
) -> Result<Vec<(String, String)>, AppError> {
    let Some(id) = profile_id
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "default")
    else {
        return Ok(Vec::new());
    };
    let manifest = load_manifest_from(base_dir)?;
    let profile = manifest
        .profiles
        .into_iter()
        .find(|p| p.provider == provider && p.id == id)
        .ok_or_else(|| AppError::NotFound(format!("Account profile `{id}` not found")))?;
    let Some(dir) = profile.config_dir else {
        return Ok(Vec::new());
    };
    fs::create_dir_all(&dir)
        .map_err(|e| AppError::AgentError(format!("Failed to prepare profile directory: {e}")))?;

    let env = match provider {
        Provider::ClaudeTerminal => vec![("CLAUDE_CONFIG_DIR".to_string(), dir)],
        Provider::Antigravity => vec![
            ("ANTIGRAVITY_CONFIG_DIR".to_string(), dir.clone()),
            ("GEMINI_CLI_HOME".to_string(), dir.clone()),
            ("XDG_CONFIG_HOME".to_string(), dir),
        ],
        Provider::Codex => vec![("CODEX_HOME".to_string(), dir)],
        Provider::Local | Provider::OpenRouter | Provider::OpenAiApi | Provider::AnthropicApi => {
            Vec::new()
        }
    };
    Ok(env)
}

pub fn list_profiles(provider: Provider) -> Result<Vec<AgentAccountProfile>, AppError> {
    let base = profiles_base_dir()?;
    list_profiles_in(&base, provider)
}

pub fn create_profile(provider: Provider, label: &str) -> Result<AgentAccountProfile, AppError> {
    let base = profiles_base_dir()?;
    create_profile_in(&base, provider, label)
}

pub fn delete_profile(provider: Provider, profile_id: &str) -> Result<(), AppError> {
    let base = profiles_base_dir()?;
    delete_profile_in(&base, provider, profile_id)
}

pub fn profile_env(
    provider: Provider,
    profile_id: Option<&str>,
) -> Result<Vec<(String, String)>, AppError> {
    let base = profiles_base_dir()?;
    profile_env_in(&base, provider, profile_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn creates_lists_resolves_env_and_deletes_profiles() {
        let dir = tempdir().expect("tempdir");
        let initial = list_profiles_in(dir.path(), Provider::ClaudeTerminal).expect("list");
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].id, "default");

        let created =
            create_profile_in(dir.path(), Provider::ClaudeTerminal, "Work Max #2").expect("create");
        assert!(created.id.starts_with("work-max-2-"));
        assert!(!created.is_default);
        let cfg_dir = created.config_dir.clone().expect("config_dir");
        assert!(Path::new(&cfg_dir).is_dir());

        let env = profile_env_in(dir.path(), Provider::ClaudeTerminal, Some(&created.id))
            .expect("profile_env");
        assert_eq!(
            env,
            vec![("CLAUDE_CONFIG_DIR".to_string(), cfg_dir.clone())]
        );

        let agy_created =
            create_profile_in(dir.path(), Provider::Antigravity, "Gemini Sub 2").expect("create");
        let agy_env = profile_env_in(dir.path(), Provider::Antigravity, Some(&agy_created.id))
            .expect("agy_env");
        assert_eq!(agy_env.len(), 3);
        assert_eq!(agy_env[0].0, "ANTIGRAVITY_CONFIG_DIR");

        delete_profile_in(dir.path(), Provider::ClaudeTerminal, &created.id).expect("delete");
        let after = list_profiles_in(dir.path(), Provider::ClaudeTerminal).expect("list after");
        assert_eq!(after.len(), 1);
    }
}
