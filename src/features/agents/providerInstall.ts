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
  // Homebrew links the cask binary into /opt/homebrew/bin (allowlisted).
  codex: 'brew install --cask codex',
};

/** Providers the chat picker can use (Claude Code stream-json, ACP v1, Codex App Server). */
export function isChatProvider(p: Pick<ProviderDescriptor, 'provider' | 'transport'>): boolean {
  return (
    p.provider === 'claude-terminal' ||
    p.transport === 'acp-v1' ||
    p.transport === 'codex-app-server'
  );
}

/** Chat providers with a known installer, installed or not (missing ones first). */
export function installableChatProviders(providers: ProviderDescriptor[]): ProviderDescriptor[] {
  return providers
    .filter((p) => isChatProvider(p) && PROVIDER_INSTALL_COMMANDS[p.provider] !== undefined)
    .sort((a, b) => Number(a.enabled) - Number(b.enabled));
}
