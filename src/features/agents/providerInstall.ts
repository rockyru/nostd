import type { AgentProviderId, ProviderDescriptor } from '../../ipc/types';

/**
 * Official installers for the chat providers nostd can drive. Each one installs
 * its CLI into `~/.local/bin`, which is on the backend's binary allowlist
 * (`src-tauri/src/agents/providers.rs`), so a "Check again" picks it up.
 * The app only shows these; the user runs them in their own terminal.
 */
export const PROVIDER_INSTALL_COMMANDS: Partial<Record<AgentProviderId, string>> = {
  'claude-terminal': 'curl -fsSL https://claude.ai/install.sh | bash',
  antigravity: 'curl -fsSL https://antigravity.google/cli/install.sh | bash',
};

/** Providers the chat picker can use (stream-json Claude Code or ACP v1). */
export function isChatProvider(p: ProviderDescriptor): boolean {
  return p.provider === 'claude-terminal' || p.transport === 'acp-v1';
}

/** Chat providers with a known installer, installed or not (missing ones first). */
export function installableChatProviders(providers: ProviderDescriptor[]): ProviderDescriptor[] {
  return providers
    .filter((p) => isChatProvider(p) && PROVIDER_INSTALL_COMMANDS[p.provider] !== undefined)
    .sort((a, b) => Number(a.enabled) - Number(b.enabled));
}
