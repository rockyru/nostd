import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { mount, type VueWrapper } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import { nextTick } from 'vue';
import SettingsDialog from '../features/settings/SettingsDialog.vue';
import {
  SETTINGS_TABS,
  closeSettings,
  isSettingsTab,
  nextTabIndex,
  openSettings,
  settingsOpen,
  settingsTab,
} from '../utils/settingsDialog';

const stubs = {
  GeneralSettings: { template: '<section class="section" data-stub="general" />' },
  AiProvidersCard: { template: '<section class="section" data-stub="providers" />' },
  AiWorkflowCard: { template: '<section class="section" data-stub="workflow" />' },
  ContextIndexCard: { template: '<section class="section" data-stub="context" />' },
  RemoteControlCard: { template: '<section class="section" data-stub="remote" />' },
  ExtensionsCard: { template: '<section class="section" data-stub="extensions" />' },
  RuntimeBudgetCard: { template: '<section class="section" data-stub="system" />' },
  Transition: false,
};

describe('settings dialog state', () => {
  it('moves between tabs with arrows, Home and End', () => {
    expect(nextTabIndex(0, 'ArrowRight', 6)).toBe(1);
    expect(nextTabIndex(5, 'ArrowRight', 6)).toBe(0);
    expect(nextTabIndex(0, 'ArrowLeft', 6)).toBe(5);
    expect(nextTabIndex(3, 'Home', 6)).toBe(0);
    expect(nextTabIndex(1, 'End', 6)).toBe(5);
    expect(nextTabIndex(1, 'Enter', 6)).toBeNull();
  });

  it('knows its tab ids', () => {
    expect(SETTINGS_TABS.map((t) => t.id)).toEqual([
      'general',
      'ai',
      'context',
      'remote',
      'extensions',
      'system',
    ]);
    expect(isSettingsTab('remote')).toBe(true);
    expect(isSettingsTab('settings')).toBe(false);
  });

  it('opens on a chosen tab and remembers the last one', () => {
    openSettings('remote');
    expect(settingsOpen.value).toBe(true);
    expect(settingsTab.value).toBe('remote');
    closeSettings();
    openSettings();
    expect(settingsTab.value).toBe('remote');
    closeSettings();
  });
});

describe('SettingsDialog', () => {
  let wrapper: VueWrapper | null = null;

  beforeEach(() => {
    setActivePinia(createPinia());
    settingsTab.value = 'general';
    settingsOpen.value = false;
  });

  afterEach(() => {
    wrapper?.unmount();
    wrapper = null;
    closeSettings();
  });

  async function open(): Promise<VueWrapper> {
    wrapper = mount(SettingsDialog, { global: { stubs }, attachTo: document.body });
    openSettings();
    await nextTick();
    await nextTick();
    return wrapper;
  }

  it('renders nothing while closed', () => {
    wrapper = mount(SettingsDialog, { global: { stubs } });
    expect(wrapper.find('[role="dialog"]').exists()).toBe(false);
  });

  it('shows underlined tabs and one category at a time', async () => {
    const w = await open();
    const dialog = w.get('[role="dialog"]');
    expect(dialog.attributes('aria-modal')).toBe('true');
    const tabs = w.findAll('[role="tab"]');
    expect(tabs.map((t) => t.text())).toEqual(SETTINGS_TABS.map((t) => t.label));
    expect(tabs[0].attributes('aria-selected')).toBe('true');
    expect(w.find('[data-stub="general"]').exists()).toBe(true);

    await tabs[1].trigger('click');
    expect(settingsTab.value).toBe('ai');
    expect(w.find('[data-stub="general"]').exists()).toBe(false);
    expect(w.find('[data-stub="providers"]').exists()).toBe(true);
    expect(w.find('[data-stub="workflow"]').exists()).toBe(true);
    expect(w.get('[role="tabpanel"]').attributes('aria-labelledby')).toBe('settings-tab-ai');
  });

  it('focuses the active tab and moves with arrow keys', async () => {
    const w = await open();
    const tabs = w.findAll('[role="tab"]');
    expect(document.activeElement).toBe(tabs[0].element);
    await tabs[0].trigger('keydown', { key: 'ArrowLeft' });
    await nextTick();
    expect(settingsTab.value).toBe('system');
    expect(document.activeElement).toBe(w.findAll('[role="tab"]')[5].element);
    expect(w.find('[data-stub="system"]').exists()).toBe(true);
  });

  it('closes on Escape and from the close button', async () => {
    const w = await open();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    await nextTick();
    expect(settingsOpen.value).toBe(false);
    expect(w.find('[role="dialog"]').exists()).toBe(false);

    openSettings();
    await nextTick();
    await w.get('button[aria-label="Close settings"]').trigger('click');
    expect(settingsOpen.value).toBe(false);
  });

  it('closes on a backdrop click but not on a click inside', async () => {
    const w = await open();
    await w.get('[role="dialog"]').trigger('mousedown');
    await w.get('[role="dialog"]').trigger('click');
    expect(settingsOpen.value).toBe(true);
    const backdrop = w.get('[data-testid="settings-dialog"]');
    await backdrop.trigger('mousedown');
    await backdrop.trigger('click');
    expect(settingsOpen.value).toBe(false);
  });
});
