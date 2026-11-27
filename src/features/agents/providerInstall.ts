import type { AgentProviderId, HttpModelInfo, ProviderDescriptor } from '../../ipc/types';

/**
 * Official installers for the chat providers nostd can drive. CLI providers
 * install into `~/.local/bin` or Homebrew, which are on the backend allowlist
 * (`src-tauri/src/agents/providers.rs`), so "Check again" picks them up.
 */
export const PROVIDER_INSTALL_COMMANDS: Partial<Record<AgentProviderId, string>> = {
  'claude-terminal': 'curl -fsSL https://claude.ai/install.sh | bash',
  antigravity: 'curl -fsSL https://antigravity.google/cli/install.sh | bash',
  // Homebrew links the cask binary into /opt/homebrew/bin (allowlisted).
  codex: 'brew install --cask codex',
  local: 'brew install ollama && ollama serve',
};

export const HTTP_PROVIDER_CURATED_MODELS: Partial<Record<AgentProviderId, HttpModelInfo[]>> = {
  openrouter: [
    { id: 'anthropic/claude-sonnet-4.5', name: 'Claude Sonnet 4.5' },
    { id: 'openai/gpt-5', name: 'GPT-5' },
    { id: 'google/gemini-2.5-pro', name: 'Gemini 2.5 Pro' },
    { id: 'deepseek/deepseek-r1', name: 'DeepSeek R1' },
  ],
  'openai-api': [
    { id: 'gpt-5', name: 'GPT-5' },
    { id: 'gpt-5-mini', name: 'GPT-5 mini' },
    { id: 'o3', name: 'o3' },
    { id: 'o4-mini', name: 'o4-mini' },
    { id: 'gpt-4.1', name: 'GPT-4.1' },
  ],
  'anthropic-api': [
    { id: 'claude-sonnet-4-5', name: 'Claude Sonnet 4.5' },
    { id: 'claude-opus-4-5', name: 'Claude Opus 4.5' },
    { id: 'claude-haiku-4-5', name: 'Claude Haiku 4.5' },
  ],
};

export function providerShortLabel(provider: AgentProviderId | string): string {
  switch (provider) {
    case 'claude-terminal':
      return 'Claude Code';
    case 'antigravity':
      return 'Antigravity';
    case 'codex':
      return 'Codex';
    case 'local':
      return 'Ollama';
    case 'openrouter':
      return 'OpenRouter';
    case 'openai-api':
      return 'OpenAI API';
    case 'anthropic-api':
      return 'Anthropic API';
    default:
      return provider;
  }
}

export function isHttpChatProvider(provider: AgentProviderId | string): boolean {
  return (
    provider === 'local' ||
    provider === 'openrouter' ||
    provider === 'openai-api' ||
    provider === 'anthropic-api'
  );
}

/** Providers the chat picker can use (Claude Code, ACP v1, Codex App Server, Ollama, HTTP API). */
export function isChatProvider(p: Pick<ProviderDescriptor, 'provider' | 'transport'>): boolean {
  return (
    p.provider === 'claude-terminal' ||
    p.transport === 'acp-v1' ||
    p.transport === 'codex-app-server' ||
    p.transport === 'ollama-http' ||
    p.transport === 'http-api'
  );
}

/** Chat providers with a known installer, installed or not (missing ones first). */
export function installableChatProviders(providers: ProviderDescriptor[]): ProviderDescriptor[] {
  return providers
    .filter((p) => isChatProvider(p) && PROVIDER_INSTALL_COMMANDS[p.provider] !== undefined)
    .sort((a, b) => Number(a.enabled) - Number(b.enabled));
}
