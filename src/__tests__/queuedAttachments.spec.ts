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
});
