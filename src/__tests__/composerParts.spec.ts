import { describe, expect, it } from 'vitest';
import { mount } from '@vue/test-utils';
import { nextTick } from 'vue';
import PermissionSelector from '../features/agents/composer/PermissionSelector.vue';
import ExecutionStatus from '../features/agents/composer/ExecutionStatus.vue';

describe('PermissionSelector', () => {
  it('shows Auto-approve in amber and is keyboard operable', async () => {
    const wrapper = mount(PermissionSelector, { props: { mode: 'auto' }, attachTo: document.body });
    const trigger = wrapper.get('[data-testid="composer-permission"]');
    expect(trigger.text()).toContain('Auto-approve');
    expect(trigger.classes()).toContain('elevated');

    await trigger.trigger('click');
    await nextTick();
    const options = wrapper.findAll('[role="option"]');
    // Opening focuses the selected option.
    expect(document.activeElement).toBe(options[1].element);
    await wrapper.trigger('keydown', { key: 'ArrowDown' });
    expect(document.activeElement).toBe(options[0].element);
    await wrapper.trigger('keydown', { key: 'End' });
    expect(document.activeElement).toBe(options[1].element);

    await options[0].trigger('click');
    expect(wrapper.emitted('change')?.[0]).toEqual(['ask']);
    expect(wrapper.find('[role="listbox"]').exists()).toBe(false);
    wrapper.unmount();
  });

  it('closes on Escape and returns focus to the trigger', async () => {
    const wrapper = mount(PermissionSelector, { props: { mode: 'ask' }, attachTo: document.body });
    const trigger = wrapper.get('[data-testid="composer-permission"]');
    expect(trigger.classes()).not.toContain('elevated');
    await trigger.trigger('click');
    await nextTick();
    await wrapper.trigger('keydown', { key: 'Escape' });
    expect(wrapper.find('[role="listbox"]').exists()).toBe(false);
    expect(document.activeElement).toBe(trigger.element);
    // Picking the mode already in effect changes nothing.
    await trigger.trigger('click');
    await wrapper.findAll('[role="option"]')[0].trigger('click');
    expect(wrapper.emitted('change')).toBeUndefined();
    wrapper.unmount();
  });
});

describe('ExecutionStatus', () => {
  it('announces the state but not the ticking timer', () => {
    const wrapper = mount(ExecutionStatus, {
      props: {
        status: { visible: true, tone: 'run', label: 'Agent running' },
        elapsed: '01:24',
        queuedCount: 1,
        queueOpen: false,
      },
    });
    expect(wrapper.text()).toContain('01:24');
    expect(wrapper.get('[role="status"]').text()).toBe('Agent running');
    const toggle = wrapper.get('.cmp-status-queue');
    expect(toggle.text()).toContain('1 queued');
    expect(toggle.attributes('aria-expanded')).toBe('false');
    expect(toggle.attributes('aria-controls')).toBeUndefined();
  });

  it('shows no timer when not running', () => {
    const wrapper = mount(ExecutionStatus, {
      props: { status: { visible: true, tone: 'idle', label: 'Ready' }, elapsed: '00:10', queuedCount: 2, queueOpen: true },
    });
    expect(wrapper.text()).not.toContain('00:10');
    expect(wrapper.get('.cmp-status-queue').attributes('aria-controls')).toBe('composer-queue');
  });
});
