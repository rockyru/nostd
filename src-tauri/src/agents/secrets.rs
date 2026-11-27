use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::agents::protocol::Provider;
use crate::error::AppError;
use crate::platform;

pub const KEYRING_SERVICE: &str = "io.github.rockyru.nostd.providers";
pub const DEFAULT_OLLAMA_ENDPOINT: &str = "http://127.0.0.1:11434";

pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, AppError>;
    fn set(&self, account: &str, value: &str) -> Result<(), AppError>;
    fn delete(&self, account: &str) -> Result<(), AppError>;
}

pub struct OsKeyringSecretStore;

impl SecretStore for OsKeyringSecretStore {
    fn get(&self, account: &str) -> Result<Option<String>, AppError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, account)
            .map_err(|e| AppError::AgentError(format!("Keychain entry error: {e}")))?;
        match entry.get_password() {
            Ok(secret) => {
                let trimmed = secret.trim().to_string();
                if trimmed.is_empty() {
                    Ok(None)
                } else {
                    Ok(Some(trimmed))
                }
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(AppError::AgentError(format!(
                "Failed reading key from OS Keychain: {err}"
            ))),
        }
    }

    fn set(&self, account: &str, value: &str) -> Result<(), AppError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, account)
            .map_err(|e| AppError::AgentError(format!("Keychain entry error: {e}")))?;
        entry.set_password(value).map_err(|err| {
            AppError::AgentError(format!("Failed storing key in OS Keychain: {err}"))
        })
    }

    fn delete(&self, account: &str) -> Result<(), AppError> {
        let entry = keyring::Entry::new(KEYRING_SERVICE, account)
            .map_err(|e| AppError::AgentError(format!("Keychain entry error: {e}")))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(AppError::AgentError(format!(
                "Failed removing key from OS Keychain: {err}"
            ))),
        }
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct InMemorySecretStore {
    entries: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

#[cfg(test)]
impl SecretStore for InMemorySecretStore {
    fn get(&self, account: &str) -> Result<Option<String>, AppError> {
        let guard = self
            .entries
            .lock()
            .map_err(|_| AppError::AgentError("Secret store lock poisoned".into()))?;
        Ok(guard.get(account).cloned())
    }

    fn set(&self, account: &str, value: &str) -> Result<(), AppError> {
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| AppError::AgentError("Secret store lock poisoned".into()))?;
        guard.insert(account.to_string(), value.to_string());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), AppError> {
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| AppError::AgentError("Secret store lock poisoned".into()))?;
        guard.remove(account);
        Ok(())
    }
}

pub const METERED_API_PROVIDERS: [Provider; 3] = [
    Provider::OpenRouter,
    Provider::OpenAiApi,
    Provider::AnthropicApi,
];

pub fn provider_env_var(provider: Provider) -> Option<&'static str> {
    match provider {
        Provider::OpenRouter => Some("OPENROUTER_API_KEY"),
        Provider::OpenAiApi => Some("OPENAI_API_KEY"),
        Provider::AnthropicApi => Some("ANTHROPIC_API_KEY"),
        Provider::Codex | Provider::ClaudeTerminal | Provider::Antigravity | Provider::Local => {
            None
        }
    }
}

pub fn provider_key_account(provider: Provider) -> Result<&'static str, AppError> {
    match provider {
        Provider::OpenRouter => Ok("openrouter"),
        Provider::OpenAiApi => Ok("openai-api"),
        Provider::AnthropicApi => Ok("anthropic-api"),
        _ => Err(AppError::AgentError(format!(
            "Provider {:?} does not accept API keys",
            provider
        ))),
    }
}

pub fn validate_api_key(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(AppError::AgentError("API key cannot be empty".into()));
    }
    if trimmed.len() > 1024 {
        return Err(AppError::AgentError(
            "API key exceeds maximum length (1024 chars)".into(),
        ));
    }
    if trimmed.contains('\0') || trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(AppError::AgentError(
            "API key contains invalid control characters".into(),
        ));
    }
    Ok(trimmed.to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderKeyStatus {
    pub provider: Provider,
    pub configured: bool,
    pub source: String,
    pub env_var: String,
}

fn resolve_api_key_with_env<F>(
    store: &dyn SecretStore,
    provider: Provider,
    env_lookup: F,
) -> Result<Option<(String, String)>, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    let account = provider_key_account(provider)?;
    if let Some(secret) = store.get(account)? {
        let trimmed = secret.trim();
        if !trimmed.is_empty() {
            return Ok(Some((trimmed.to_string(), "keychain".to_string())));
        }
    }
    if let Some(env_name) = provider_env_var(provider) {
        if let Some(val) = env_lookup(env_name) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Ok(Some((trimmed.to_string(), "env".to_string())));
            }
        }
    }
    Ok(None)
}

pub fn resolve_api_key(
    store: &dyn SecretStore,
    provider: Provider,
) -> Result<Option<(String, String)>, AppError> {
    resolve_api_key_with_env(store, provider, |name| std::env::var(name).ok())
}

pub fn get_provider_key_status_with(
    store: &dyn SecretStore,
    provider: Provider,
) -> Result<ProviderKeyStatus, AppError> {
    get_provider_key_status_with_env(store, provider, |name| std::env::var(name).ok())
}

fn get_provider_key_status_with_env<F>(
    store: &dyn SecretStore,
    provider: Provider,
    env_lookup: F,
) -> Result<ProviderKeyStatus, AppError>
where
    F: Fn(&str) -> Option<String>,
{
    let env_var = provider_env_var(provider)
        .ok_or_else(|| {
            AppError::AgentError(format!("Provider {:?} does not support API keys", provider))
        })?
        .to_string();
    let resolved = resolve_api_key_with_env(store, provider, env_lookup)?;
    match resolved {
        Some((_, source)) => Ok(ProviderKeyStatus {
            provider,
            configured: true,
            source,
            env_var,
        }),
        None => Ok(ProviderKeyStatus {
            provider,
            configured: false,
            source: "none".to_string(),
            env_var,
        }),
    }
}

pub fn list_provider_key_statuses_with(
    store: &dyn SecretStore,
) -> Result<Vec<ProviderKeyStatus>, AppError> {
    let mut out = Vec::with_capacity(METERED_API_PROVIDERS.len());
    for provider in METERED_API_PROVIDERS {
        out.push(get_provider_key_status_with(store, provider)?);
    }
    Ok(out)
}

pub fn set_provider_api_key_with(
    store: &dyn SecretStore,
    provider: Provider,
    raw_key: &str,
) -> Result<ProviderKeyStatus, AppError> {
    let account = provider_key_account(provider)?;
    let validated = validate_api_key(raw_key)?;
    store.set(account, &validated)?;
    get_provider_key_status_with(store, provider)
}

pub fn delete_provider_api_key_with(
    store: &dyn SecretStore,
    provider: Provider,
) -> Result<ProviderKeyStatus, AppError> {
    let account = provider_key_account(provider)?;
    store.delete(account)?;
    get_provider_key_status_with(store, provider)
}

pub fn list_provider_key_statuses() -> Result<Vec<ProviderKeyStatus>, AppError> {
    let store = OsKeyringSecretStore;
    list_provider_key_statuses_with(&store)
}

pub fn set_provider_api_key(
    provider: Provider,
    raw_key: &str,
) -> Result<ProviderKeyStatus, AppError> {
    let store = OsKeyringSecretStore;
    set_provider_api_key_with(&store, provider, raw_key)
}

pub fn delete_provider_api_key(provider: Provider) -> Result<ProviderKeyStatus, AppError> {
    let store = OsKeyringSecretStore;
    delete_provider_api_key_with(&store, provider)
}

/// Non-secret provider configuration persisted in `~/.nostd/provider_config.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OllamaConfig {
    pub endpoint: String,
}

impl Default for OllamaConfig {
    fn default() -> Self {
        Self {
            endpoint: DEFAULT_OLLAMA_ENDPOINT.to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProviderConfigFile {
    ollama_endpoint: Option<String>,
}

/// Validates that an Ollama endpoint is strictly an HTTP loopback URL (`localhost`,
/// `127.0.0.1`, or `[::1]`) with optional port and no credentials, query, or path.
pub fn validate_ollama_endpoint(raw: &str) -> Result<String, AppError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 {
        return Err(AppError::InvalidPath(
            "Ollama endpoint URL is empty or too long".into(),
        ));
    }
    if trimmed.bytes().any(|b| b.is_ascii_control() || b == b' ') {
        return Err(AppError::InvalidPath(
            "Ollama endpoint URL contains invalid whitespace or control characters".into(),
        ));
    }
    if trimmed.contains('@') || trimmed.contains('?') || trimmed.contains('#') {
        return Err(AppError::InvalidPath(
            "Ollama endpoint URL must not contain credentials, queries, or fragments".into(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .ok_or_else(|| AppError::InvalidPath("Ollama endpoint must start with http://".into()))?;
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.contains('/') {
        return Err(AppError::InvalidPath(
            "Ollama endpoint must not include a subpath".into(),
        ));
    }

    let (host, port_opt) = if let Some(after_bracket) = authority.strip_prefix("[::1]") {
        if after_bracket.is_empty() {
            ("[::1]", None)
        } else if let Some(port_str) = after_bracket.strip_prefix(':') {
            ("[::1]", Some(port_str))
        } else {
            return Err(AppError::InvalidPath(
                "Invalid IPv6 loopback host in Ollama endpoint".into(),
            ));
        }
    } else if let Some((h, p)) = authority.split_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };

    if !matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Err(AppError::InvalidPath(
            "Ollama endpoint must target loopback (127.0.0.1, localhost, or [::1])".into(),
        ));
    }

    if let Some(port_str) = port_opt {
        let port: u16 = port_str
            .parse()
            .map_err(|_| AppError::InvalidPath("Invalid port in Ollama endpoint".into()))?;
        if port == 0 {
            return Err(AppError::InvalidPath(
                "Ollama endpoint port must be between 1 and 65535".into(),
            ));
        }
        return Ok(format!("http://{host}:{port}"));
    }

    Ok(format!("http://{host}"))
}

fn default_provider_config_path() -> Result<PathBuf, AppError> {
    let home = platform::user_home_dir().ok_or_else(|| {
        AppError::AgentError("Home directory environment variable is not set".into())
    })?;
    Ok(home.join(".nostd").join("provider_config.json"))
}

pub fn load_ollama_config_in(config_path: &Path) -> OllamaConfig {
    if config_path.is_file() {
        if let Ok(raw) = fs::read_to_string(config_path) {
            if let Ok(parsed) = serde_json::from_str::<ProviderConfigFile>(&raw) {
                if let Some(ep) = parsed.ollama_endpoint {
                    if let Ok(valid) = validate_ollama_endpoint(&ep) {
                        return OllamaConfig { endpoint: valid };
                    }
                }
            }
        }
    }
    if let Ok(env_host) = std::env::var("OLLAMA_HOST") {
        let candidate = if env_host.trim().contains("://") {
            env_host.trim().to_string()
        } else {
            format!("http://{}", env_host.trim())
        };
        if let Ok(valid) = validate_ollama_endpoint(&candidate) {
            return OllamaConfig { endpoint: valid };
        }
    }
    OllamaConfig::default()
}

pub fn save_ollama_config_in(
    config_path: &Path,
    raw_endpoint: &str,
) -> Result<OllamaConfig, AppError> {
    let valid = validate_ollama_endpoint(raw_endpoint)?;
    let parent = config_path
        .parent()
        .ok_or_else(|| AppError::InvalidPath("Provider config path has no parent".into()))?;
    fs::create_dir_all(parent)?;
    let tmp_path = parent.join(format!(".provider_config.tmp.{}", Uuid::new_v4()));
    let body = serde_json::to_string_pretty(&ProviderConfigFile {
        ollama_endpoint: Some(valid.clone()),
    })
    .map_err(|e| AppError::AgentError(format!("Failed serializing provider config: {e}")))?;

    let write_res = (|| -> Result<(), AppError> {
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)?;
        f.write_all(body.as_bytes())?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp_path, config_path)?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    Ok(OllamaConfig { endpoint: valid })
}

pub fn load_ollama_config() -> OllamaConfig {
    match default_provider_config_path() {
        Ok(p) => load_ollama_config_in(&p),
        Err(_) => OllamaConfig::default(),
    }
}

pub fn save_ollama_endpoint(raw_endpoint: &str) -> Result<OllamaConfig, AppError> {
    let path = default_provider_config_path()?;
    save_ollama_config_in(&path, raw_endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn validates_and_prefers_keychain_over_env_with_fallback_on_delete() {
        let store = InMemorySecretStore::default();
        let env = |name: &str| match name {
            "OPENROUTER_API_KEY" => Some("or-env-secret-123456".to_string()),
            _ => None,
        };

        let initial =
            get_provider_key_status_with_env(&store, Provider::OpenRouter, env).expect("status");
        assert!(initial.configured);
        assert_eq!(initial.source, "env");
        assert_eq!(initial.env_var, "OPENROUTER_API_KEY");

        let (key_from_env, src) = resolve_api_key_with_env(&store, Provider::OpenRouter, env)
            .expect("resolve")
            .expect("present");
        assert_eq!(key_from_env, "or-env-secret-123456");
        assert_eq!(src, "env");

        store
            .set("openrouter", "or-keychain-secret-999999")
            .expect("store keychain");
        let after_set = get_provider_key_status_with_env(&store, Provider::OpenRouter, env)
            .expect("status after set");
        assert!(after_set.configured);
        assert_eq!(after_set.source, "keychain");
        let (key_from_kc, kc_src) = resolve_api_key_with_env(&store, Provider::OpenRouter, env)
            .expect("resolve")
            .expect("present");
        assert_eq!(key_from_kc, "or-keychain-secret-999999");
        assert_eq!(kc_src, "keychain");

        store.delete("openrouter").expect("delete");
        let after_del = get_provider_key_status_with_env(&store, Provider::OpenRouter, env)
            .expect("status after delete");
        assert!(after_del.configured);
        assert_eq!(after_del.source, "env");
    }

    #[test]
    fn rejects_invalid_keys_and_non_metered_providers() {
        let store = InMemorySecretStore::default();
        assert!(set_provider_api_key_with(&store, Provider::OpenAiApi, "   ").is_err());
        assert!(set_provider_api_key_with(&store, Provider::OpenAiApi, "sk-bad\nline").is_err());
        assert!(set_provider_api_key_with(&store, Provider::OpenAiApi, "sk-bad\0nul").is_err());
        assert!(set_provider_api_key_with(&store, Provider::Local, "sk-12345678").is_err());
        assert!(set_provider_api_key_with(&store, Provider::Codex, "sk-12345678").is_err());
    }

    #[test]
    fn enforces_loopback_only_ollama_endpoint_and_saves_config_without_secrets() {
        assert_eq!(
            validate_ollama_endpoint("http://127.0.0.1:11434/").unwrap(),
            "http://127.0.0.1:11434"
        );
        assert_eq!(
            validate_ollama_endpoint("http://localhost:11434").unwrap(),
            "http://localhost:11434"
        );
        assert_eq!(
            validate_ollama_endpoint("http://[::1]:11434").unwrap(),
            "http://[::1]:11434"
        );
        assert!(validate_ollama_endpoint("https://127.0.0.1:11434").is_err());
        assert!(validate_ollama_endpoint("http://192.168.1.10:11434").is_err());
        assert!(validate_ollama_endpoint("http://user:pass@127.0.0.1:11434").is_err());
        assert!(validate_ollama_endpoint("http://127.0.0.1:11434/api").is_err());

        let dir = tempdir().expect("tempdir");
        let cfg_path = dir.path().join("provider_config.json");
        let saved = save_ollama_config_in(&cfg_path, "http://localhost:11435").expect("save");
        assert_eq!(saved.endpoint, "http://localhost:11435");
        let loaded = load_ollama_config_in(&cfg_path);
        assert_eq!(loaded.endpoint, "http://localhost:11435");
    }
}
