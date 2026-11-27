use std::path::PathBuf;
use std::time::Duration;

use serde::Serialize;

use crate::agents::http_provider::probe_ollama_models;
use crate::agents::protocol::{BillingMode, Provider};
use crate::agents::secrets::{
    load_ollama_config, resolve_api_key, OsKeyringSecretStore, SecretStore,
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDescriptor {
    pub provider: Provider,
    pub display_name: String,
    pub transport: String,
    pub billing_mode: BillingMode,
    pub installed: bool,
    pub enabled: bool,
    pub binary_path: Option<String>,
    pub disabled_reason: Option<String>,
    pub compliance_note: String,
}

/// Resolves an allowlisted provider CLI binary without shell interpolation.
pub fn resolve_provider_binary(provider: Provider) -> Option<PathBuf> {
    match provider {
        Provider::Antigravity => crate::platform::resolve_allowlisted_binary(
            "agy",
            &[
                "/opt/homebrew/bin/agy",
                "/usr/local/bin/agy",
                "/usr/bin/agy",
            ],
            &[],
            true,
        ),
        Provider::ClaudeTerminal => crate::platform::resolve_allowlisted_binary(
            "claude",
            &[
                "/opt/homebrew/bin/claude",
                "/usr/local/bin/claude",
                "/usr/bin/claude",
            ],
            &[],
            true,
        ),
        Provider::Codex => crate::platform::resolve_allowlisted_binary(
            "codex",
            &[
                "/opt/homebrew/bin/codex",
                "/usr/local/bin/codex",
                "/usr/bin/codex",
            ],
            &[],
            true,
        ),
        Provider::Local | Provider::OpenRouter | Provider::OpenAiApi | Provider::AnthropicApi => {
            None
        }
    }
}

pub fn list_provider_descriptors() -> Vec<ProviderDescriptor> {
    let store = OsKeyringSecretStore;
    let ollama_cfg = load_ollama_config();
    let ollama_reachable =
        probe_ollama_models(&ollama_cfg.endpoint, Duration::from_millis(400)).is_ok();
    list_provider_descriptors_with(&store, &ollama_cfg.endpoint, ollama_reachable)
}

pub fn list_provider_descriptors_with(
    store: &dyn SecretStore,
    ollama_endpoint: &str,
    ollama_reachable: bool,
) -> Vec<ProviderDescriptor> {
    let agy_path = resolve_provider_binary(Provider::Antigravity);
    let claude_path = resolve_provider_binary(Provider::ClaudeTerminal);
    let codex_path = resolve_provider_binary(Provider::Codex);

    let openrouter_key = resolve_api_key(store, Provider::OpenRouter).ok().flatten();
    let openai_key = resolve_api_key(store, Provider::OpenAiApi).ok().flatten();
    let anthropic_key = resolve_api_key(store, Provider::AnthropicApi)
        .ok()
        .flatten();

    vec![
        ProviderDescriptor {
            provider: Provider::Antigravity,
            display_name: "Google Antigravity (ACP v1)".to_string(),
            transport: "acp-v1".to_string(),
            billing_mode: BillingMode::Subscription,
            installed: agy_path.is_some(),
            enabled: agy_path.is_some(),
            binary_path: agy_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            disabled_reason: if agy_path.is_some() {
                None
            } else {
                Some("`agy` CLI not installed in allowlisted paths".to_string())
            },
            compliance_note:
                "Interactive ACP v1 client (`agy acp --stdio`); provider-managed login, explicit approvals, no headless `agy -p` wrapping."
                    .to_string(),
        },
        ProviderDescriptor {
            provider: Provider::ClaudeTerminal,
            display_name: "Anthropic Claude Code".to_string(),
            transport: "interactive-pty".to_string(),
            billing_mode: BillingMode::Subscription,
            installed: claude_path.is_some(),
            enabled: claude_path.is_some(),
            binary_path: claude_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            disabled_reason: if claude_path.is_some() {
                None
            } else {
                Some("`claude` CLI not installed in allowlisted paths; explicitly disabled".to_string())
            },
            compliance_note:
                "Unmodified official `claude` binary (stream-json prompt mode & interactive PTY); user-managed login, no token interception."
                    .to_string(),
        },
        ProviderDescriptor {
            provider: Provider::Codex,
            display_name: "OpenAI Codex (App Server)".to_string(),
            transport: "codex-app-server".to_string(),
            billing_mode: BillingMode::Subscription,
            installed: codex_path.is_some(),
            enabled: codex_path.is_some(),
            binary_path: codex_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            disabled_reason: if codex_path.is_some() {
                None
            } else {
                Some("`codex` CLI not installed in allowlisted paths; explicitly disabled".to_string())
            },
            compliance_note:
                "Official `codex app-server` over stdio; Codex owns ChatGPT sign-in (personal local use, ledger §5); refuses API-key auth, never falls back to metered billing."
                    .to_string(),
        },
        ProviderDescriptor {
            provider: Provider::Local,
            display_name: "Ollama (Local)".to_string(),
            transport: "ollama-http".to_string(),
            billing_mode: BillingMode::Local,
            installed: ollama_reachable,
            enabled: ollama_reachable,
            binary_path: Some(ollama_endpoint.to_string()),
            disabled_reason: if ollama_reachable {
                None
            } else {
                Some(format!(
                    "Ollama daemon not reachable at {ollama_endpoint}; start `ollama serve` or configure in Settings"
                ))
            },
            compliance_note:
                "Local loopback HTTP endpoint only (no cloud telemetry, no vendor account)."
                    .to_string(),
        },
        ProviderDescriptor {
            provider: Provider::OpenRouter,
            display_name: "OpenRouter (API)".to_string(),
            transport: "http-api".to_string(),
            billing_mode: BillingMode::ApiMetered,
            installed: openrouter_key.is_some(),
            enabled: openrouter_key.is_some(),
            binary_path: openrouter_key.as_ref().map(|(_, src)| format!("key:{src}")),
            disabled_reason: if openrouter_key.is_some() {
                None
            } else {
                Some("Configure an API key in Settings -> AI Providers or set OPENROUTER_API_KEY".to_string())
            },
            compliance_note:
                "Opt-in metered API billing using your own key in OS Keychain or OPENROUTER_API_KEY; never used as automatic fallback."
                    .to_string(),
        },
        ProviderDescriptor {
            provider: Provider::OpenAiApi,
            display_name: "OpenAI (API)".to_string(),
            transport: "http-api".to_string(),
            billing_mode: BillingMode::ApiMetered,
            installed: openai_key.is_some(),
            enabled: openai_key.is_some(),
            binary_path: openai_key.as_ref().map(|(_, src)| format!("key:{src}")),
            disabled_reason: if openai_key.is_some() {
                None
            } else {
                Some("Configure an API key in Settings -> AI Providers or set OPENAI_API_KEY".to_string())
            },
            compliance_note:
                "Opt-in metered API billing using your own key in OS Keychain or OPENAI_API_KEY; never used as automatic fallback for Codex."
                    .to_string(),
        },
        ProviderDescriptor {
            provider: Provider::AnthropicApi,
            display_name: "Anthropic (API)".to_string(),
            transport: "http-api".to_string(),
            billing_mode: BillingMode::ApiMetered,
            installed: anthropic_key.is_some(),
            enabled: anthropic_key.is_some(),
            binary_path: anthropic_key.as_ref().map(|(_, src)| format!("key:{src}")),
            disabled_reason: if anthropic_key.is_some() {
                None
            } else {
                Some("Configure an API key in Settings -> AI Providers or set ANTHROPIC_API_KEY".to_string())
            },
            compliance_note:
                "Opt-in metered API billing using your own key in OS Keychain or ANTHROPIC_API_KEY; never used as automatic fallback for Claude."
                    .to_string(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::secrets::InMemorySecretStore;

    #[test]
    fn descriptors_cover_all_providers_and_enable_configured_http_and_local() {
        let store = InMemorySecretStore::default();
        store
            .set("openrouter", "or-test-key-123456")
            .expect("set key");

        let list = list_provider_descriptors_with(&store, "http://127.0.0.1:11434", true);
        assert_eq!(list.len(), 7);

        let local = list
            .iter()
            .find(|p| p.provider == Provider::Local)
            .expect("local");
        assert!(local.enabled);
        assert!(local.installed);
        assert_eq!(local.transport, "ollama-http");
        assert_eq!(local.billing_mode, BillingMode::Local);

        let openrouter = list
            .iter()
            .find(|p| p.provider == Provider::OpenRouter)
            .expect("openrouter");
        assert!(openrouter.enabled);
        assert_eq!(openrouter.transport, "http-api");
        assert_eq!(openrouter.billing_mode, BillingMode::ApiMetered);
        assert_eq!(openrouter.binary_path.as_deref(), Some("key:keychain"));

        let offline = list_provider_descriptors_with(
            &InMemorySecretStore::default(),
            "http://127.0.0.1:11434",
            false,
        );
        let offline_local = offline
            .iter()
            .find(|p| p.provider == Provider::Local)
            .expect("local");
        assert!(!offline_local.enabled);
        assert!(offline_local.disabled_reason.is_some());
    }
}
