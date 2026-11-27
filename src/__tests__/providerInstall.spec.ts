import { describe, expect, it } from 'vitest';
import type { ProviderDescriptor } from '../ipc/types';
import {
  PROVIDER_INSTALL_COMMANDS,
  installableChatProviders,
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
      desc({ provider: 'local', transport: 'disabled' }),
    ]);
    expect(list.map((p) => [p.provider, p.enabled])).toEqual([
      ['antigravity', false],
      ['claude-terminal', true],
    ]);
  });

  it('uses official installers that land in ~/.local/bin', () => {
    expect(PROVIDER_INSTALL_COMMANDS['claude-terminal']).toBe(
      'curl -fsSL https://claude.ai/install.sh | bash',
    );
    expect(PROVIDER_INSTALL_COMMANDS.antigravity).toBe(
      'curl -fsSL https://antigravity.google/cli/install.sh | bash',
    );
  });
});
