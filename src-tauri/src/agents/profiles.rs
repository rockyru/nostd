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
    /// Whether the account has a saved login. `None` when nostd can't tell
    /// (the default account, or a provider whose login it doesn't know).
    /// Worked out on listing; never stored in the manifest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_in: Option<bool>,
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
        signed_in: None,
    }
}

/// Looks for a saved login in a profile's config directory without reading
/// any credential: Claude Code records the signed-in account in
/// `.claude.json` (`oauthAccount`; the token itself is in the keychain or
/// `.credentials.json`), Codex writes `auth.json`.
fn detect_signed_in(provider: Provider, dir: &Path) -> Option<bool> {
    match provider {
        Provider::ClaudeTerminal => {
            if dir.join(".credentials.json").is_file() {
                return Some(true);
            }
            let Ok(raw) = fs::read_to_string(dir.join(".claude.json")) else {
                return Some(false);
            };
            let Ok(json) = serde_json::from_str::<serde_json::Value>(&raw) else {
                return Some(false);
            };
            Some(
                json.get("oauthAccount")
                    .is_some_and(|v| v.is_object() && v.as_object().is_some_and(|o| !o.is_empty())),
            )
        }
        Provider::Codex => Some(dir.join("auth.json").is_file()),
        _ => None,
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
    for mut p in manifest.profiles {
        if p.provider == provider {
            p.signed_in = p
                .config_dir
                .as_deref()
                .and_then(|dir| detect_signed_in(provider, Path::new(dir)));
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
        signed_in: None,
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

/// Claude Code's config directory for a profile: the profile's own directory,
/// or `~/.claude` for the default account.
fn claude_config_dir_in(
    base_dir: &Path,
    home: &Path,
    profile_id: Option<&str>,
) -> Result<PathBuf, AppError> {
    match profile_env_in(base_dir, Provider::ClaudeTerminal, profile_id)?
        .into_iter()
        .find(|(k, _)| k == "CLAUDE_CONFIG_DIR")
    {
        Some((_, dir)) => Ok(PathBuf::from(dir)),
        None => Ok(home.join(".claude")),
    }
}

fn copy_dir_recursive(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

/// Copies a saved Claude Code conversation (`projects/<dir>/<id>.jsonl` and its
/// `<id>/` side folder) from one account's config directory to another's, so
/// `--resume <id>` works there. The source copy is kept. Returns false when the
/// source account has no saved conversation with that id.
fn copy_claude_conversation_in(
    base_dir: &Path,
    home: &Path,
    from_profile: Option<&str>,
    to_profile: Option<&str>,
    claude_session_id: &str,
) -> Result<bool, AppError> {
    let id = Uuid::parse_str(claude_session_id)
        .map_err(|_| AppError::AgentError("Invalid Claude session id".into()))?
        .hyphenated()
        .to_string();
    let from = claude_config_dir_in(base_dir, home, from_profile)?.join("projects");
    let to = claude_config_dir_in(base_dir, home, to_profile)?.join("projects");
    if from == to {
        return Ok(true);
    }
    let Ok(project_dirs) = fs::read_dir(&from) else {
        return Ok(false);
    };
    let io_err = |e: std::io::Error| {
        AppError::AgentError(format!("Failed to copy the chat to the other account: {e}"))
    };
    for project in project_dirs.flatten() {
        if !project.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            continue;
        }
        let transcript = project.path().join(format!("{id}.jsonl"));
        if !transcript.is_file() {
            continue;
        }
        let target_dir = to.join(project.file_name());
        fs::create_dir_all(&target_dir).map_err(io_err)?;
        fs::copy(&transcript, target_dir.join(format!("{id}.jsonl"))).map_err(io_err)?;
        let side = project.path().join(&id);
        if side.is_dir() {
            copy_dir_recursive(&side, &target_dir.join(&id)).map_err(io_err)?;
        }
        return Ok(true);
    }
    Ok(false)
}

pub fn copy_claude_conversation(
    from_profile: Option<&str>,
    to_profile: Option<&str>,
    claude_session_id: &str,
) -> Result<bool, AppError> {
    let base = profiles_base_dir()?;
    let home = crate::platform::user_home_dir().ok_or_else(|| {
        AppError::AgentError("Home directory environment variable is not set".into())
    })?;
    copy_claude_conversation_in(&base, &home, from_profile, to_profile, claude_session_id)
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

    #[test]
    fn copies_a_claude_conversation_between_accounts() {
        let base = tempdir().expect("base");
        let home = tempdir().expect("home");
        let work = create_profile_in(base.path(), Provider::ClaudeTerminal, "Work").expect("work");
        let id = "50fc8cff-3337-4cfc-ac1a-4a1e9fd65e6c";

        // Saved under the default account (~/.claude).
        let project = home.path().join(".claude/projects/-Users-me-repo");
        fs::create_dir_all(project.join(id).join("subagents")).unwrap();
        fs::write(project.join(format!("{id}.jsonl")), "{\"type\":\"user\"}\n").unwrap();
        fs::write(project.join(id).join("subagents/a.jsonl"), "x").unwrap();

        let copied =
            copy_claude_conversation_in(base.path(), home.path(), None, Some(&work.id), id)
                .expect("copy");
        assert!(copied);
        let dest = Path::new(work.config_dir.as_deref().unwrap()).join("projects/-Users-me-repo");
        assert_eq!(
            fs::read_to_string(dest.join(format!("{id}.jsonl"))).unwrap(),
            "{\"type\":\"user\"}\n"
        );
        assert!(dest.join(id).join("subagents/a.jsonl").is_file());
        assert!(
            project.join(format!("{id}.jsonl")).is_file(),
            "source is kept"
        );

        // And back again.
        let back = copy_claude_conversation_in(base.path(), home.path(), Some(&work.id), None, id)
            .expect("copy back");
        assert!(back);

        // Unknown conversation: nothing to copy.
        let missing = copy_claude_conversation_in(
            base.path(),
            home.path(),
            Some(&work.id),
            None,
            "0f8fad5b-d9cb-469f-a165-70867728950e",
        )
        .expect("missing");
        assert!(!missing);

        // Only UUIDs reach the filesystem.
        assert!(copy_claude_conversation_in(
            base.path(),
            home.path(),
            None,
            Some(&work.id),
            "../x"
        )
        .is_err());
    }
}

#[cfg(test)]
mod signed_in_tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn reports_whether_each_account_has_a_saved_login() {
        let dir = tempdir().expect("tempdir");
        let base = dir.path();
        let claude_in = create_profile_in(base, Provider::ClaudeTerminal, "In").expect("create");
        let claude_out = create_profile_in(base, Provider::ClaudeTerminal, "Out").expect("create");
        let claude_file =
            create_profile_in(base, Provider::ClaudeTerminal, "File").expect("create");
        let in_dir = PathBuf::from(claude_in.config_dir.clone().unwrap());
        fs::write(
            in_dir.join(".claude.json"),
            r#"{"oauthAccount":{"accountUuid":"x"},"numStartups":3}"#,
        )
        .unwrap();
        let out_dir = PathBuf::from(claude_out.config_dir.clone().unwrap());
        fs::write(out_dir.join(".claude.json"), r#"{"oauthAccount":null}"#).unwrap();
        let file_dir = PathBuf::from(claude_file.config_dir.clone().unwrap());
        fs::write(file_dir.join(".credentials.json"), "{}").unwrap();

        let listed = list_profiles_in(base, Provider::ClaudeTerminal).expect("list");
        let by_label = |l: &str| listed.iter().find(|p| p.label == l).unwrap().signed_in;
        assert_eq!(by_label("Default"), None);
        assert_eq!(by_label("In"), Some(true));
        assert_eq!(by_label("Out"), Some(false));
        assert_eq!(by_label("File"), Some(true));

        let codex = create_profile_in(base, Provider::Codex, "Cx").expect("create");
        let codex_dir = PathBuf::from(codex.config_dir.clone().unwrap());
        assert_eq!(
            list_profiles_in(base, Provider::Codex).unwrap()[1].signed_in,
            Some(false)
        );
        fs::write(codex_dir.join("auth.json"), "{}").unwrap();
        assert_eq!(
            list_profiles_in(base, Provider::Codex).unwrap()[1].signed_in,
            Some(true)
        );

        let agy = create_profile_in(base, Provider::Antigravity, "Agy").expect("create");
        assert!(agy.signed_in.is_none());
        assert_eq!(
            list_profiles_in(base, Provider::Antigravity).unwrap()[1].signed_in,
            None
        );

        // The status is never written to the manifest.
        let manifest = fs::read_to_string(base.join("profiles.json")).unwrap();
        assert!(!manifest.contains("signedIn"));
    }
}
