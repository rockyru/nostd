import { describe, expect, it } from 'vitest';
import type { ProviderDescriptor } from '../ipc/types';
import {
  PROVIDER_INSTALL_COMMANDS,
  installableChatProviders,
  isChatProvider,
  providerShortLabel,
} from '../features/agents/providerInstall';

function desc(over: Partial<ProviderDescriptor>): ProviderDescriptor {
  return {
    provider: 'claude-terminal',
    displayName: 'x',
    transport: 'interactive-pty',
    billingMode: 'subscription',
    installed: false,
    enabled: false,
    binaryPath: null,
    disabledReason: null,
    complianceNote: '',
    ...over,
  };
}

describe('installable chat providers', () => {
  it('lists chat providers that have an installer, missing ones first', () => {
    const list = installableChatProviders([
      desc({ provider: 'claude-terminal', enabled: true }),
      desc({ provider: 'antigravity', transport: 'acp-v1' }),
      desc({ provider: 'codex' }),
      desc({ provider: 'local', transport: 'ollama-http', billingMode: 'local' }),
      desc({ provider: 'openrouter', transport: 'http-api', billingMode: 'api-metered' }),
    ]);
    expect(list.map((p) => [p.provider, p.enabled])).toEqual([
      ['antigravity', false],
      ['local', false],
      ['claude-terminal', true],
    ]);
  });

  it('recognizes ollama-http and http-api transports and exposes friendly labels', () => {
    expect(isChatProvider(desc({ provider: 'local', transport: 'ollama-http' }))).toBe(true);
    expect(isChatProvider(desc({ provider: 'openrouter', transport: 'http-api' }))).toBe(true);
    expect(isChatProvider(desc({ provider: 'local', transport: 'disabled' }))).toBe(false);

    expect(providerShortLabel('local')).toBe('Ollama');
    expect(providerShortLabel('openrouter')).toBe('OpenRouter');
    expect(providerShortLabel('openai-api')).toBe('OpenAI API');
    expect(providerShortLabel('anthropic-api')).toBe('Anthropic API');
  });

  it('uses official installers for CLIs and Ollama', () => {
    expect(PROVIDER_INSTALL_COMMANDS['claude-terminal']).toBe(
      'curl -fsSL https://claude.ai/install.sh | bash',
    );
    expect(PROVIDER_INSTALL_COMMANDS.antigravity).toBe(
      'curl -fsSL https://antigravity.google/cli/install.sh | bash',
    );
    expect(PROVIDER_INSTALL_COMMANDS.local).toBe('brew install ollama && ollama serve');
  });
});
