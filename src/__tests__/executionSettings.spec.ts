import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import type { ProviderDescriptor } from '../ipc/types';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async () => null),
  convertFileSrc: (p: string) => p,
  Channel: class {},
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));
vi.mock('../utils/confirm', async (importOriginal) => ({
  ...(await importOriginal<typeof import('../utils/confirm')>()),
  requestConfirm: vi.fn(async () => true),
}));

const claude = {
  provider: 'claude-terminal',
  displayName: 'Claude Code',
  billingMode: 'subscription',
  enabled: true,
} as unknown as ProviderDescriptor;

const codex = {
  provider: 'codex',
  displayName: 'Codex',
  billingMode: 'subscription',
  enabled: true,
} as unknown as ProviderDescriptor;

function profile(provider: string, id: string, label: string) {
  return { id, provider, label, configDir: id === 'default' ? null : `/p/${id}`, isDefault: id === 'default' };
}

const metered = {
  provider: 'openrouter',
  displayName: 'OpenRouter',
  billingMode: 'api-metered',
  enabled: true,
} as unknown as ProviderDescriptor;

async function setup(provider: ProviderDescriptor) {
  const pinia = createPinia();
  setActivePinia(pinia);
  const { default: ExecutionSettings } = await import('../features/agents/composer/ExecutionSettings.vue');
  const { useWorkspaceStore } = await import('../stores/workspace');
  const { useAgentsStore } = await import('../stores/agents');
  const { useReviewStore } = await import('../stores/review');
  const workspace = useWorkspaceStore();
  const agents = useAgentsStore();
  const review = useReviewStore();
  const updateSettings = vi.spyOn(workspace, 'updateSettings').mockResolvedValue(undefined as never);
  vi.spyOn(agents, 'loadProfiles').mockResolvedValue();
  const wrapper = mount(ExecutionSettings, {
    props: { provider },
    global: { plugins: [pinia], stubs: { Teleport: true } },
    attachTo: document.body,
  });
  return { wrapper, workspace, agents, review, updateSettings };
}

describe('ExecutionSettings', () => {
  beforeEach(() => {
    document.body.innerHTML = '';
    localStorage.clear();
  });

  it('applies only on Apply, and only what changed', async () => {
    const { wrapper, agents, updateSettings } = await setup(claude);
    const trigger = wrapper.find('[data-testid="composer-execution-settings"]');
    expect(trigger.text()).toContain('Balanced');
    await trigger.trigger('click');

    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.exists()).toBe(true);
    const apply = wrapper.find('[data-testid="execution-apply"]');
    expect(apply.attributes('disabled')).toBeDefined();

    // Subscription, strategy, effort and the Claude-only subagent switch are offered.
    expect(dialog.find('[data-testid="execution-account"]').text()).toContain('Claude Code');
    expect(dialog.find('[data-testid="execution-effort"]').exists()).toBe(true);
    expect(dialog.text()).toContain('Suggest subagents');
    // Auto-fix is for API billing only.
    expect(dialog.text()).not.toContain('Auto-fix and re-review');

    const economy = dialog.findAll('[role="radio"]').find((r) => r.text().includes('Economy'))!;
    await economy.trigger('click');
    await dialog.find('[data-testid="execution-effort"]').setValue('high');
    expect(updateSettings).not.toHaveBeenCalled();
    expect(agents.claudeEffort).toBe('default');

    await wrapper.find('[data-testid="execution-apply"]').trigger('click');
    await flushPromises();
    expect(updateSettings).toHaveBeenCalledTimes(1);
    expect(updateSettings.mock.calls[0][0].agentWorkflow).toMatchObject({ profile: 'economy', enabled: true });
    expect(agents.claudeEffort).toBe('high');
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
  });

  it('Cancel and Escape discard the draft', async () => {
    const { wrapper, updateSettings } = await setup(claude);
    const trigger = wrapper.find('[data-testid="composer-execution-settings"]');
    await trigger.trigger('click');
    const precision = wrapper.findAll('[role="radio"]').find((r) => r.text().includes('Precision'))!;
    await precision.trigger('click');
    await wrapper.findAll('button').find((b) => b.text() === 'Cancel')!.trigger('click');
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);

    await trigger.trigger('click');
    // Reopened from what is in effect, not the cancelled draft.
    const selected = wrapper.find('[role="radio"][aria-checked="true"]');
    expect(selected.text()).toContain('Balanced');
    await wrapper.find('[role="dialog"]').trigger('keydown', { key: 'Escape' });
    await flushPromises();
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
    expect(updateSettings).not.toHaveBeenCalled();
  });

  it('leaves a Custom config alone unless you pick a strategy', async () => {
    const { wrapper, workspace, updateSettings } = await setup(claude);
    const { workflowPreset } = await import('../utils/agentWorkflow');
    workspace.settings.agentWorkflow = { ...workflowPreset('custom'), httpMaxHistoryMessages: 9 };
    await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
    expect(wrapper.find('[data-testid="execution-custom-note"]').exists()).toBe(true);
    expect(wrapper.find('[role="radio"][aria-checked="true"]').exists()).toBe(false);
    expect(wrapper.find('[data-testid="execution-apply"]').attributes('disabled')).toBeDefined();
    expect(updateSettings).not.toHaveBeenCalled();
  });

  it('offers auto-fix for API billing and no account or effort', async () => {
    const { wrapper, review } = await setup(metered);
    await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
    const dialog = wrapper.find('[role="dialog"]');
    expect(dialog.find('[data-testid="execution-account"]').exists()).toBe(false);
    expect(dialog.find('[data-testid="execution-effort"]').exists()).toBe(false);
    expect(dialog.text()).not.toContain('Suggest subagents');
    const autoFix = dialog.find('[role="switch"][aria-labelledby="xs-autofix"]');
    expect(autoFix.attributes('aria-checked')).toBe('false');
    await autoFix.trigger('click');
    await wrapper.find('[data-testid="execution-apply"]').trigger('click');
    await flushPromises();
    expect(review.autoFixApi).toBe(true);
  });

  it('forgets a drafted account once it is removed', async () => {
    const { wrapper, agents } = await setup(claude);
    agents.profilesByProvider = {
      'claude-terminal': [profile('claude-terminal', 'default', 'Default'), profile('claude-terminal', 'work', 'Work')],
    } as never;
    vi.spyOn(agents, 'deleteProfile').mockImplementation(async () => {
      agents.profilesByProvider = {
        'claude-terminal': [profile('claude-terminal', 'default', 'Default')],
      } as never;
    });
    await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
    await wrapper.find('[data-testid="execution-account"]').trigger('click');
    await wrapper.findAll('.xs-account').find((b) => b.text().includes('Work'))!.trigger('click');
    expect(wrapper.find('[data-testid="execution-apply"]').attributes('disabled')).toBeUndefined();

    await wrapper.find('[data-testid="execution-account"]').trigger('click');
    await wrapper.find('[aria-label="Remove account Work"]').trigger('click');
    await flushPromises();
    expect(wrapper.find('[data-testid="execution-account"]').text()).toContain('Default');
    expect(wrapper.find('[data-testid="execution-apply"]').attributes('disabled')).toBeDefined();
  });

  it('holds Sign in and Add while other changes are pending', async () => {
    const { wrapper, agents } = await setup(claude);
    agents.profilesByProvider = {
      'claude-terminal': [profile('claude-terminal', 'default', 'Default'), profile('claude-terminal', 'work', 'Work')],
    } as never;
    await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
    await wrapper.find('[data-testid="execution-account"]').trigger('click');
    const signIn = () => wrapper.findAll('.xs-mini').find((b) => b.text() === 'Sign in')!;
    expect(signIn().attributes('disabled')).toBeUndefined();
    await wrapper.findAll('[role="radio"]').find((r) => r.text().includes('Precision'))!.trigger('click');
    expect(signIn().attributes('disabled')).toBeDefined();
  });

  it("sets new chats' account for a provider that cannot move an open chat", async () => {
    const { wrapper, agents } = await setup(codex);
    const select = vi.spyOn(agents, 'selectProfile').mockResolvedValue();
    agents.profilesByProvider = {
      codex: [profile('codex', 'default', 'Default'), profile('codex', 'work', 'Work'), profile('codex', 'home', 'Home')],
    } as never;
    agents.sessions = [{ id: 's1', provider: 'codex' }] as never;
    agents.activeSessionId = 's1';
    vi.spyOn(agents, 'sessionProfileId').mockReturnValue('work');
    agents.activeProfileByProvider = { codex: 'home' } as never;

    await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
    expect(wrapper.find('[data-testid="execution-account-hint"]').text()).toContain('Applies to new chats');
    // The pick applies to new chats, so it starts from their account.
    expect(wrapper.find('[data-testid="execution-account"]').text()).toContain('Home');
    await wrapper.find('[data-testid="execution-account"]').trigger('click');
    const rows = wrapper.findAll('.xs-account');
    expect(rows.find((r) => r.text().includes('Work'))!.text()).toContain('This chat');
    expect(rows.find((r) => r.text().includes('Home'))!.text()).toContain('New chats');
    await rows.find((r) => r.text().includes('Work'))!.trigger('click');
    await wrapper.find('[data-testid="execution-apply"]').trigger('click');
    await flushPromises();
    expect(select).toHaveBeenCalledWith('codex', 'work');
  });

  it('shows each account\'s login and only urges Sign in when it is missing', async () => {
    const { wrapper, agents } = await setup(claude);
    agents.profilesByProvider = {
      'claude-terminal': [
        profile('claude-terminal', 'default', 'Default'),
        { ...profile('claude-terminal', 'in', 'In'), signedIn: true },
        { ...profile('claude-terminal', 'out', 'Out'), signedIn: false },
      ],
    } as never;
    await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
    await wrapper.find('[data-testid="execution-account"]').trigger('click');
    expect(wrapper.find('[data-testid="account-login-in"]').text()).toBe('Signed in');
    expect(wrapper.find('[data-testid="account-login-out"]').text()).toBe('Not signed in');
    expect(wrapper.find('[data-testid="account-login-default"]').exists()).toBe(false);
    const buttons = wrapper.findAll('.xs-mini').filter((b) => !b.text().includes('×'));
    expect(buttons.map((b) => b.text())).toEqual(['Re-sign in', 'Sign in']);
    expect(buttons[0].classes()).toContain('quiet');
    expect(buttons[1].classes()).toContain('prominent');
  });

  describe('workflow mode (SC-06)', () => {
    const linked = {
      id: 'task-1',
      workspaceId: 'ws-1',
      stableKey: 'TASK-0001',
      workflowMode: 'direct',
      revision: 3,
      runs: [{ id: 'run-1', state: 'completed' }],
    };

    async function invokeMock() {
      const core = await import('@tauri-apps/api/core');
      return vi.mocked(core.invoke);
    }

    it('is hidden when the session is not linked to a task', async () => {
      const invoke = await invokeMock();
      invoke.mockImplementation(async () => null);
      const { wrapper, agents } = await setup(claude);
      agents.activeSessionId = 'sess-1';
      await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
      await flushPromises();
      expect(invoke).toHaveBeenCalledWith('task_for_session', { sessionId: 'sess-1' });
      expect(wrapper.find('[data-testid="execution-workflow-mode"]').exists()).toBe(false);
    });

    it('shows and changes the linked task mode for the next run', async () => {
      const invoke = await invokeMock();
      invoke.mockImplementation(async (cmd: string) =>
        cmd === 'task_for_session'
          ? structuredClone(linked)
          : cmd === 'task_set_workflow_mode'
            ? { ...structuredClone(linked), workflowMode: 'spec_lean', revision: 4, repoIds: [] }
            : null,
      );
      const { wrapper, agents } = await setup(claude);
      const { useTasksStore } = await import('../stores/tasks');
      const tasks = useTasksStore();
      tasks.workspaceId = 'ws-1';
      tasks.detail = { ...structuredClone(linked), repoIds: [] } as unknown as typeof tasks.detail;
      agents.activeSessionId = 'sess-1';
      await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
      await flushPromises();
      const section = wrapper.find('[data-testid="execution-workflow-mode"]');
      expect(section.exists()).toBe(true);
      expect(section.text()).toContain('TASK-0001');
      expect(section.find('[data-testid="execution-workflow-mode-note"]').text()).toContain('next run');
      const apply = wrapper.find('[data-testid="execution-apply"]');
      expect(apply.attributes('disabled')).toBeDefined();
      await section.find('select').setValue('spec_lean');
      expect(wrapper.find('[data-testid="execution-workflow-mode"]').text()).toContain('linked spec and its plan');
      const applyNow = wrapper.find('[data-testid="execution-apply"]');
      expect(applyNow.attributes('disabled')).toBeUndefined();
      await applyNow.trigger('click');
      await flushPromises();
      expect(invoke).toHaveBeenCalledWith('task_set_workflow_mode', {
        workspaceId: 'ws-1',
        taskId: 'task-1',
        mode: 'spec_lean',
        expectedRevision: 3,
      });
      // The tasks store reflects the new mode.
      expect(tasks.detail?.workflowMode).toBe('spec_lean');
      expect(tasks.tasks.find((t) => t.id === 'task-1')?.workflowMode).toBe('spec_lean');
    });

    it('cannot change the mode while the linked task has an active run', async () => {
      const invoke = await invokeMock();
      const active = { ...linked, runs: [{ id: 'run-1', state: 'running' }] };
      invoke.mockImplementation(async (cmd: string) => (cmd === 'task_for_session' ? structuredClone(active) : null));
      const { wrapper, agents } = await setup(claude);
      agents.activeSessionId = 'sess-1';
      await wrapper.find('[data-testid="composer-execution-settings"]').trigger('click');
      await flushPromises();
      const select = wrapper.find('[data-testid="execution-workflow-mode-select"]');
      expect(select.attributes('disabled')).toBeDefined();
      expect(wrapper.find('[data-testid="execution-workflow-mode-note"]').text()).toContain('never altered');
    });
  });
});
