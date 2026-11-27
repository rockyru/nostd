import { describe, expect, it, vi } from 'vitest';
import { mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';

// Every backend call resolves empty; the dashboard must still render.
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async () => null),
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

describe('AgentDashboard', () => {
  it('mounts without setup errors (e.g. watchers reading later declarations)', async () => {
    const pinia = createPinia();
    setActivePinia(pinia);
    const { default: AgentDashboard } = await import('../features/agents/AgentDashboard.vue');
    const errors: unknown[] = [];
    const wrapper = mount(AgentDashboard, {
      global: {
        plugins: [pinia],
        stubs: { Teleport: true, MonacoEditor: true },
        config: { errorHandler: (err: unknown) => errors.push(err) },
      },
    });
    await Promise.resolve();
    expect(errors).toEqual([]);
    expect(wrapper.html().length).toBeGreaterThan(0);
    wrapper.unmount();
  });
});
