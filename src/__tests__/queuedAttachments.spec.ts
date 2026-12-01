import { describe, expect, it, vi } from 'vitest';
import { mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(async () => null),
  convertFileSrc: (p: string) => p,
  Channel: class {},
}));
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(async () => () => {}),
  emit: vi.fn(async () => {}),
}));

describe('queued prompts', () => {
  it('show their attachments and open them on click', async () => {
    const pinia = createPinia();
    setActivePinia(pinia);
    const { default: AgentComposer } = await import('../features/agents/AgentComposer.vue');
    const att = { name: 'shot.png', mimeType: 'image/png' as const, data: 'iVBORw0KGgo=' };
    const wrapper = mount(AgentComposer, {
      props: {
        canSendPrompt: true,
        showJumpToBottom: false,
        activeTab: null,
        currentApprovalMode: 'ask',
        aiOptionItems: [],
        currentAiOptionLabel: 'Select AI',
        slashCommandPool: [],
        queuedPrompts: [{ id: 'q1', sessionId: 's1', text: 'look at this', attachments: [att] }],
      },
      global: { plugins: [pinia], stubs: { Teleport: true } },
    });
    // The queue sits folded in the status bar until you open it.
    expect(wrapper.find('.queued-item').exists()).toBe(false);
    const toggle = wrapper.find('.cmp-status-queue');
    expect(toggle.text()).toContain('1 queued');
    await toggle.trigger('click');
    const item = wrapper.find('.queued-item');
    expect(item.text()).toContain('look at this');
    expect(item.text()).toContain('shot.png');
    expect(item.find('img.file-chip-thumb').attributes('src')).toBe('data:image/png;base64,iVBORw0KGgo=');
    await item.find('.queued-att').trigger('click');
    expect(wrapper.emitted('view-attachment')?.[0]).toEqual([att]);
  });

  it('keeps the unsent draft with the chat it was typed in', async () => {
    const pinia = createPinia();
    setActivePinia(pinia);
    const { default: AgentComposer } = await import('../features/agents/AgentComposer.vue');
    const { useAgentsStore } = await import('../stores/agents');
    const agents = useAgentsStore();
    const session = (id: string) => ({ id }) as (typeof agents.sessions)[number];
    agents.sessions = [session('a'), session('b')];
    agents.activeSessionId = 'a';
    const wrapper = mount(AgentComposer, {
      props: {
        canSendPrompt: true,
        showJumpToBottom: false,
        activeTab: null,
        currentApprovalMode: 'ask',
        aiOptionItems: [],
        currentAiOptionLabel: 'Select AI',
        slashCommandPool: [],
        queuedPrompts: [],
      },
      global: { plugins: [pinia], stubs: { Teleport: true } },
    });
    const box = wrapper.find('textarea');
    const value = () => (box.element as HTMLTextAreaElement).value;
    await box.setValue('for chat a');
    agents.activeSessionId = 'b';
    await wrapper.vm.$nextTick();
    expect(value()).toBe('');
    await box.setValue('for chat b');
    agents.activeSessionId = 'a';
    await wrapper.vm.$nextTick();
    expect(value()).toBe('for chat a');

    // Text typed in the new-chat view goes to the chat it starts, not to an existing one.
    agents.activeSessionId = null;
    await wrapper.vm.$nextTick();
    await box.setValue('brand new');
    agents.activeSessionId = 'b';
    await wrapper.vm.$nextTick();
    expect(value()).toBe('for chat b');
    agents.activeSessionId = null;
    await wrapper.vm.$nextTick();
    expect(value()).toBe('brand new');
    agents.sessions = [...agents.sessions, session('c')];
    agents.activeSessionId = 'c';
    await wrapper.vm.$nextTick();
    expect(value()).toBe('brand new');
  });
});
