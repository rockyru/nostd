import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { flushPromises, mount } from '@vue/test-utils';
import AgentProviderPicker from '../components/AgentProviderPicker.vue';
import AiProvidersCard from '../features/settings/AiProvidersCard.vue';
import { useAgentsStore } from '../stores/agents';
import * as ipcClient from '../ipc/client';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    agentListProviders: vi.fn(),
    agentListProfiles: vi.fn(async () => []),
    agentStartAcpSession: vi.fn(),
    agentSendPrompt: vi.fn(),
    agentGetSession: vi.fn(),
    agentSetModel: vi.fn(),
    agentSaveConversation: vi.fn(),
    agentListConversations: vi.fn(async () => []),
    agentGetProviderKeyStatus: vi.fn(),
    agentSetProviderApiKey: vi.fn(),
    agentDeleteProviderApiKey: vi.fn(),
    agentGetOllamaConfig: vi.fn(),
    agentSetOllamaEndpoint: vi.fn(),
    onAgentPermissionRequest: vi.fn(async () => () => {}),
    onAgentStateChanged: vi.fn(async () => () => {}),
  };
});

describe('Ollama and metered HTTP API providers', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.resetAllMocks();
  });

  it('renders Local and API tags in the provider picker', async () => {
    const store = useAgentsStore();
    store.providers = [
      {
        provider: 'local',
        displayName: 'Ollama (Local)',
        transport: 'ollama-http',
        billingMode: 'local',
        installed: true,
        enabled: true,
        binaryPath: 'http://127.0.0.1:11434',
        disabledReason: null,
        complianceNote: 'Local loopback',
      },
      {
        provider: 'openrouter',
        displayName: 'OpenRouter (API)',
        transport: 'http-api',
        billingMode: 'api-metered',
        installed: true,
        enabled: true,
        binaryPath: 'key:keychain',
        disabledReason: null,
        complianceNote: 'Opt-in metered API',
      },
    ];

    const wrapper = mount(AgentProviderPicker);
    await wrapper.find('.provider-trigger').trigger('click');

    const optionsText = wrapper.findAll('.provider-option').map((el) => el.text());
    expect(optionsText[0]).toContain('Ollama');
    expect(optionsText[0]).toContain('Local');
    expect(optionsText[1]).toContain('OpenRouter');
    expect(optionsText[1]).toContain('API');
    wrapper.unmount();
  });

  it('routes selected HTTP provider models in useAgentsStore', async () => {
    const store = useAgentsStore();
    store.httpModelsByProvider = { openrouter: 'deepseek/deepseek-r1' };

    const summary = {
      id: 'sess-or-1',
      provider: 'openrouter' as const,
      billingMode: 'api-metered' as const,
      state: 'ready' as const,
      remoteSessionId: 'or-1',
      authMethods: ['api-key'],
      agentName: 'OpenRouter',
      agentVersion: null,
      lastError: null,
    };
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce(summary);
    vi.mocked(ipcClient.agentGetSession).mockResolvedValue({
      summary,
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });
    vi.mocked(ipcClient.agentSendPrompt).mockResolvedValueOnce({
      sessionId: 'sess-or-1',
      state: 'ready',
      result: { stopReason: 'end_turn' },
    });

    await store.startAcpSession('openrouter');
    expect(ipcClient.agentSetModel).toHaveBeenCalledWith('sess-or-1', 'deepseek/deepseek-r1');

    await store.sendPrompt('explain this diff');
    expect(ipcClient.agentSendPrompt).toHaveBeenCalledWith(
      'sess-or-1',
      'explain this diff',
      'deepseek/deepseek-r1',
      null,
      [],
    );
  });

  it('manages Ollama endpoint and OS Keychain keys in AiProvidersCard', async () => {
    vi.mocked(ipcClient.agentGetOllamaConfig).mockResolvedValueOnce({
      endpoint: 'http://127.0.0.1:11434',
      reachable: false,
      models: [],
    });
    vi.mocked(ipcClient.agentGetProviderKeyStatus).mockResolvedValueOnce([
      { provider: 'openrouter', configured: false, source: 'none', envVar: 'OPENROUTER_API_KEY' },
      { provider: 'openai-api', configured: true, source: 'env', envVar: 'OPENAI_API_KEY' },
      { provider: 'anthropic-api', configured: false, source: 'none', envVar: 'ANTHROPIC_API_KEY' },
    ]);
    vi.mocked(ipcClient.agentSetOllamaEndpoint).mockResolvedValueOnce({
      endpoint: 'http://localhost:11434',
      reachable: true,
      models: [{ id: 'llama3.2', name: 'llama3.2' }],
    });
    vi.mocked(ipcClient.agentSetProviderApiKey).mockResolvedValueOnce({
      provider: 'openrouter',
      configured: true,
      source: 'keychain',
      envVar: 'OPENROUTER_API_KEY',
    });
    vi.mocked(ipcClient.agentDeleteProviderApiKey).mockResolvedValueOnce({
      provider: 'openrouter',
      configured: false,
      source: 'none',
      envVar: 'OPENROUTER_API_KEY',
    });
    vi.mocked(ipcClient.agentListProviders).mockResolvedValue([]);

    const wrapper = mount(AiProvidersCard);
    await flushPromises();

    expect(wrapper.text()).toContain('Opt-in metered API billing');
    expect(wrapper.text()).toContain('Offline');
    expect(wrapper.text()).toContain('Env');

    const ollamaInput = wrapper.get('input[aria-label="Ollama loopback endpoint"]');
    await ollamaInput.setValue('http://localhost:11434');
    await wrapper.findAll('button').find((b) => b.text().includes('Save & Test'))!.trigger('click');
    await flushPromises();

    expect(ipcClient.agentSetOllamaEndpoint).toHaveBeenCalledWith('http://localhost:11434');
    expect(wrapper.text()).toContain('Reachable · 1 model');

    const orInput = wrapper.get('input[aria-label="OpenRouter API key"]');
    await orInput.setValue('sk-or-test-key-123');
    await wrapper.find('.key-card button').trigger('click');
    await flushPromises();

    expect(ipcClient.agentSetProviderApiKey).toHaveBeenCalledWith('openrouter', 'sk-or-test-key-123');
    expect((orInput.element as HTMLInputElement).value).toBe('');
    expect(wrapper.text()).toContain('Keychain');
    expect(ipcClient.agentListProviders).toHaveBeenCalled();

    const removeBtn = wrapper.findAll('.key-card button').find((b) => b.text() === 'Remove');
    await removeBtn!.trigger('click');
    await flushPromises();
    expect(ipcClient.agentDeleteProviderApiKey).toHaveBeenCalledWith('openrouter');
    wrapper.unmount();
  });
});
