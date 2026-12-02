import { ref } from 'vue';

export type SettingsTabId = 'general' | 'ai' | 'context' | 'remote' | 'extensions' | 'system';

export interface SettingsTab {
  id: SettingsTabId;
  label: string;
  /** One line under the tab's heading. */
  description: string;
}

export const SETTINGS_TABS: readonly SettingsTab[] = [
  { id: 'general', label: 'General', description: 'Theme, fonts, the terminal and recent workspaces.' },
  { id: 'ai', label: 'AI', description: 'Providers, accounts and how agent turns use tokens.' },
  { id: 'context', label: 'Context', description: 'The local search index agents use for each repository.' },
  { id: 'remote', label: 'Remote', description: 'Follow and steer shared chats from your phone.' },
  { id: 'extensions', label: 'Extensions', description: 'Workspace extensions and the capabilities they ask for.' },
  { id: 'system', label: 'System', description: 'Memory and process budget, and language servers.' },
];

export const settingsOpen = ref(false);
/** Kept across openings so the dialog reopens where it was left. */
export const settingsTab = ref<SettingsTabId>('general');

export function isSettingsTab(value: unknown): value is SettingsTabId {
  return SETTINGS_TABS.some((t) => t.id === value);
}

export function openSettings(tab?: SettingsTabId): void {
  if (tab) settingsTab.value = tab;
  settingsOpen.value = true;
}

export function closeSettings(): void {
  settingsOpen.value = false;
}

/** Index of the tab an arrow / Home / End key moves to, or null. */
export function nextTabIndex(current: number, key: string, count: number): number | null {
  switch (key) {
    case 'ArrowRight':
      return (current + 1) % count;
    case 'ArrowLeft':
      return (current - 1 + count) % count;
    case 'Home':
      return 0;
    case 'End':
      return count - 1;
    default:
      return null;
  }
}
