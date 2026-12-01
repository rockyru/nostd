import { describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';

const NOSTD = '/Users/me/dev/nostd-dev';
const RGAO = '/Users/me/dev/suri/rgao-central';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async (cmd: string, args?: { sessionId?: string }) => {
    if (cmd === 'agent_session_environment') {
      return {
        sessionId: args?.sessionId,
        workspaceRoot: NOSTD,
        workdir: NOSTD,
        isolated: false,
        isRepo: true,
        branch: 'main',
        changedFiles: 0,
        host: 'local',
      };
    }
    return /list|providers/.test(cmd) ? [] : null;
  }),
  convertFileSrc: (p: string) => p,
  Channel: class {},
}));
vi.mock('../features/agents/codeHighlight', () => ({
  plainLines: (text: string) => text.split('\n'),
  highlightLines: async (text: string) => text.split('\n'),
}));
vi.mock('../features/editor/MonacoEditor.vue', () => ({ default: { render: () => null } }));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));

describe('session environment repository', () => {
  it("names the chat's own repository, not the focused workspace", async () => {
    const pinia = createPinia();
    setActivePinia(pinia);
    const { useWorkspaceStore } = await import('../stores/workspace');
    const { useAgentsStore } = await import('../stores/agents');
    const workspace = useWorkspaceStore();
    const agents = useAgentsStore();
    workspace.workspace = { name: 'rgao-central', canonicalPath: RGAO } as never;
    workspace.workspaceGroups = [
      { id: 'g1', name: 'nostd', repos: [{ workspaceId: 'w1', name: 'nostd-dev', canonicalPath: NOSTD }] },
      { id: 'g2', name: 'SURI', repos: [{ workspaceId: 'w2', name: 'rgao-central', canonicalPath: RGAO }] },
    ] as never;
    agents.activeSessionId = 's1';

    const { default: AgentDashboard } = await import('../features/agents/AgentDashboard.vue');
    const wrapper = mount(AgentDashboard, {
      global: { plugins: [pinia], stubs: { Teleport: true, MonacoEditor: true } },
    });
    await flushPromises();

    expect(wrapper.get('[data-testid="session-env-repo"]').text()).toContain('nostd-dev');
    expect(wrapper.get('[data-testid="session-env-elsewhere"]').text()).toContain(
      'This chat was started in nostd-dev. To work in rgao-central, start a new session.',
    );
    wrapper.unmount();
  });
});
