import { describe, expect, it, vi } from 'vitest';
import { mount } from '@vue/test-utils';
import CommandPalette, { type PaletteCommand } from '../components/CommandPalette.vue';

describe('CommandPalette', () => {
  const makeCommands = (): PaletteCommand[] => [
    { id: 'save', category: 'Editor', label: 'Save Active File', run: vi.fn() },
    { id: 'split', category: 'Editor', label: 'Split Editor Right', run: vi.fn() },
    { id: 'disabled', category: 'Editor', label: 'Disabled Action', disabled: true, run: vi.fn() },
  ];

  it('filters commands and executes selected item on click', async () => {
    const commands = makeCommands();
    const wrapper = mount(CommandPalette, {
      props: { open: true, commands },
      global: { stubs: { Teleport: true } },
    });

    const items = wrapper.findAll('.palette-item');
    expect(items).toHaveLength(2);

    await wrapper.find('.palette-input').setValue('split');
    const filtered = wrapper.findAll('.palette-item');
    expect(filtered).toHaveLength(1);
    expect(filtered[0].text()).toContain('Split Editor Right');

    await filtered[0].trigger('click');
    expect(commands[1].run).toHaveBeenCalledTimes(1);
    expect(wrapper.emitted('close')).toHaveLength(1);
  });
});
