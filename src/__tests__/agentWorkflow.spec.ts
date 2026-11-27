import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import {
  activeExecutionStrategyLabel,
  classifyPromptEffort,
  DEFAULT_AGENT_WORKFLOW_CONFIG,
  describeProviderStrategySupport,
  EXECUTION_STRATEGIES,
  findPreferredAntigravityModel,
  normalizeAgentWorkflowConfig,
  workflowPreset,
} from '../utils/agentWorkflow';
import { useWorkspaceStore } from '../stores/workspace';
import * as ipcClient from '../ipc/client';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    updateAppSettings: vi.fn(async (s) => s),
    projectConfigLoad: vi.fn(),
    projectConfigExport: vi.fn(),
  };
});

describe('agentWorkflow utilities and Settings card', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.clearAllMocks();
    vi.mocked(ipcClient.updateAppSettings).mockImplementation(async (s) => s);
  });

  it('provides enabled balanced defaults and distinct execution strategies', () => {
    expect(DEFAULT_AGENT_WORKFLOW_CONFIG.enabled).toBe(true);
    expect(DEFAULT_AGENT_WORKFLOW_CONFIG.profile).toBe('balanced');
    expect(DEFAULT_AGENT_WORKFLOW_CONFIG.httpMaxHistoryMessages).toBe(20);
    expect(DEFAULT_AGENT_WORKFLOW_CONFIG.compactSuggestPct).toBe(75);
    expect(EXECUTION_STRATEGIES.map((s) => s.id)).toEqual([
      'performance',
      'balanced',
      'economy',
      'precision',
      'manual',
    ]);

    const performance = workflowPreset('performance');
    expect(performance.enabled).toBe(true);
    expect(performance.antigravityModelHint).toBe('flash');
    expect(performance.httpMaxHistoryMessages).toBe(16);
    expect(performance.compactSuggestPct).toBe(70);

    const economy = workflowPreset('economy');
    expect(economy.profile).toBe('economy');
    expect(economy.httpMaxHistoryMessages).toBe(12);
    expect(economy.compactSuggestPct).toBe(60);

    const precision = workflowPreset('precision');
    expect(precision.profile).toBe('precision');
    expect(precision.httpMaxHistoryMessages).toBe(40);
    expect(precision.compactSuggestPct).toBe(85);

    const manual = workflowPreset('manual');
    expect(manual.enabled).toBe(false);
    expect(manual.profile).toBe('manual');
    expect(activeExecutionStrategyLabel(manual)).toBe('Manual');

    // Legacy profile aliases remain supported cleanly.
    expect(workflowPreset('max-savings').profile).toBe('economy');
    expect(workflowPreset('max-capability').profile).toBe('precision');
  });

  it('normalizes bounds, legacy aliases, and rejects flag-like fallback models', () => {
    const clean = normalizeAgentWorkflowConfig({
      profile: 'invalid' as unknown as 'balanced',
      antigravityModelHint: '   ',
      claudeFallbackModel: '--dangerously-skip-permissions',
      httpMaxHistoryMessages: 999,
      compactSuggestPct: 12,
    });
    expect(clean.profile).toBe('balanced');
    expect(clean.antigravityModelHint).toBe('orchestrator');
    expect(clean.claudeFallbackModel).toBeNull();
    expect(clean.httpMaxHistoryMessages).toBe(200);
    expect(clean.compactSuggestPct).toBe(50);

    expect(normalizeAgentWorkflowConfig({ profile: 'max-savings' }).profile).toBe('economy');
    expect(normalizeAgentWorkflowConfig({ profile: 'max-capability' }).profile).toBe('precision');
    const manualNormalized = normalizeAgentWorkflowConfig({ enabled: true, profile: 'manual' });
    expect(manualNormalized.enabled).toBe(false);
    expect(manualNormalized.profile).toBe('manual');
  });

  it('classifies prompt complexity, describes provider capabilities, and finds orchestrator model', () => {
    expect(classifyPromptEffort('What is Cargo.lock?', 0, 'balanced')).toBe('low');
    expect(classifyPromptEffort('Update App.vue button spacing', 0, 'balanced')).toBe('medium');
    expect(
      classifyPromptEffort(
        'Refactor and audit authentication across the codebase for deadlock risks',
        0,
        'balanced',
      ),
    ).toBe('high');
    expect(classifyPromptEffort('What is Cargo.toml?', 0, 'precision')).toBe('medium');
    expect(classifyPromptEffort('What is Cargo.toml?', 0, 'performance')).toBe('low');
    expect(classifyPromptEffort('Update App.vue button spacing', 0, 'economy')).toBe('low');

    expect(describeProviderStrategySupport('claude-terminal')).toContain('Claude Code');
    expect(describeProviderStrategySupport('antigravity')).toContain('Antigravity');

    const picked = findPreferredAntigravityModel(
      [
        { modelId: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' },
        { modelId: 'gemini-pro-orchestrator-carbon', name: 'Orchestrator (Carbon)' },
      ],
      DEFAULT_AGENT_WORKFLOW_CONFIG,
    );
    expect(picked?.modelId).toBe('gemini-pro-orchestrator-carbon');
  });

  it('renders AiWorkflowCard, switches preset, and applies nostd.yaml workflow', async () => {
    const store = useWorkspaceStore();
    store.workspace = { canonicalPath: '/tmp/demo', name: 'demo' };
    vi.mocked(ipcClient.projectConfigLoad).mockResolvedValue({
      schemaVersion: 1,
      projectName: 'demo',
      repository: null,
      environments: [],
      untrustedWarnings: [],
      agentWorkflow: {
        ...DEFAULT_AGENT_WORKFLOW_CONFIG,
        profile: 'precision',
        httpMaxHistoryMessages: 40,
        compactSuggestPct: 85,
      },
    });

    const { mount } = await import('@vue/test-utils');
    const { default: AiWorkflowCard } = await import('../features/settings/AiWorkflowCard.vue');
    const wrapper = mount(AiWorkflowCard);

    expect(wrapper.text()).toContain('AI WORKFLOW');
    expect(wrapper.find('.badge').text()).toBe('Active');

    const presetSelect = wrapper.get('select[aria-label="Workflow preset"]');
    await presetSelect.setValue('economy');
    expect(store.settings.agentWorkflow?.profile).toBe('economy');
    expect(store.settings.agentWorkflow?.httpMaxHistoryMessages).toBe(12);
    expect(store.settings.agentWorkflow?.compactSuggestPct).toBe(60);

    const loadBtn = wrapper.findAll('button').find((b) => b.text().includes('Load nostd.yaml'));
    expect(loadBtn).toBeDefined();
    await loadBtn!.trigger('click');
    await Promise.resolve();
    await Promise.resolve();
    expect(store.settings.agentWorkflow?.profile).toBe('precision');
    expect(store.settings.agentWorkflow?.httpMaxHistoryMessages).toBe(40);

    wrapper.unmount();
  });
});
