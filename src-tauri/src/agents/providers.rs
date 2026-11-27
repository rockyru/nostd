use std::path::PathBuf;

use serde::Serialize;

use crate::agents::protocol::{BillingMode, Provider};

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
        Provider::Local => None,
    }
}

pub fn list_provider_descriptors() -> Vec<ProviderDescriptor> {
    let agy_path = resolve_provider_binary(Provider::Antigravity);
    let claude_path = resolve_provider_binary(Provider::ClaudeTerminal);
    let codex_path = resolve_provider_binary(Provider::Codex);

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
            display_name: "Local / Ollama".to_string(),
            transport: "disabled".to_string(),
            billing_mode: BillingMode::Local,
            installed: false,
            enabled: false,
            binary_path: None,
            disabled_reason: Some("Deferred in Phase 4; explicitly disabled".to_string()),
            compliance_note: "Local model endpoint integration deferred to a later phase.".to_string(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptors_cover_all_providers_and_disable_local() {
        let list = list_provider_descriptors();
        assert_eq!(list.len(), 4);

        let local = list
            .iter()
            .find(|p| p.provider == Provider::Local)
            .expect("local");
        assert!(!local.enabled);
        assert!(!local.installed);
        assert!(local.disabled_reason.is_some());

        for item in &list {
            if !item.installed {
                assert!(!item.enabled);
                assert!(item.disabled_reason.is_some());
            }
        }
    }
}
