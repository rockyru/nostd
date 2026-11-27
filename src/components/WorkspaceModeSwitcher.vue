<script setup lang="ts">
import type { WorkspaceMode } from '../stores/workspace';

defineProps<{
  modelValue: WorkspaceMode;
}>();

const emit = defineEmits<{
  (e: 'select', mode: WorkspaceMode): void;
}>();

const modeTabs: Array<{ id: WorkspaceMode; label: string; shortcut: string }> = [
  { id: 'editor', label: 'Editor', shortcut: '⌘1' },
  { id: 'agents', label: 'Agents', shortcut: '⌘2' },
  { id: 'ops', label: 'Ops', shortcut: '⌘3' },
];
</script>

<template>
  <div class="mode-switcher">
    <span id="workspace-mode-label" class="mode-label">Workspace</span>
    <span class="mode-divider" aria-hidden="true">|</span>
    <div class="mode-tabs" role="tablist" aria-labelledby="workspace-mode-label">
      <button
        v-for="m in modeTabs"
        :key="m.id"
        type="button"
        role="tab"
        class="mode-tab"
        :class="{ active: modelValue === m.id }"
        :aria-selected="modelValue === m.id"
        :title="`${m.label} workspace (${m.shortcut})`"
        @click="emit('select', m.id)"
      >
        <svg
          class="mode-icon"
          width="14"
          height="14"
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <!-- Editor: code brackets -->
          <template v-if="m.id === 'editor'">
            <path d="m8 7-5 5 5 5" />
            <path d="m16 7 5 5-5 5" />
            <path d="m13.5 4-3 16" />
          </template>
          <!-- Agents: geometric orchestration symbol -->
          <template v-else-if="m.id === 'agents'">
            <circle cx="12" cy="5.5" r="2.2" />
            <circle cx="5.5" cy="17.5" r="2" />
            <circle cx="12" cy="17.5" r="2" />
            <circle cx="18.5" cy="17.5" r="2" />
            <path d="M12 7.7v3.8M5.5 11.5h13M5.5 11.5v4M12 11.5v4M18.5 11.5v4" />
          </template>
          <!-- Ops: server stack -->
          <template v-else>
            <rect x="3" y="4" width="18" height="7" rx="1.5" />
            <rect x="3" y="13" width="18" height="7" rx="1.5" />
            <path d="M7 7.5h.01M7 16.5h.01M11 7.5h6M11 16.5h6" />
          </template>
        </svg>
        <span>{{ m.label }}</span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.mode-switcher {
  display: flex;
  align-items: stretch;
  gap: 10px;
  height: 100%;
  flex-shrink: 0;
}

.mode-label {
  display: flex;
  align-items: center;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--text-muted, var(--text-secondary));
  user-select: none;
}

.mode-divider {
  display: flex;
  align-items: center;
  margin: 0 -2px;
  font-size: 13px;
  color: var(--border-strong);
  user-select: none;
}

.mode-tabs {
  display: flex;
  align-items: stretch;
  gap: 2px;
}

.mode-tab {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  border: none;
  background: transparent;
  color: var(--text-secondary);
  padding: 0 10px;
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  transition: color 120ms ease;
}

.mode-tab::after {
  content: '';
  position: absolute;
  left: 8px;
  right: 8px;
  bottom: -1px;
  height: 2px;
  border-radius: 2px 2px 0 0;
  background: transparent;
  transition: background-color 120ms ease;
}

.mode-tab:hover {
  color: var(--text-primary);
}

.mode-tab:hover::after {
  background: var(--border-subtle);
}

.mode-tab.active {
  color: var(--text-primary);
  font-weight: 600;
}

.mode-tab.active .mode-icon {
  color: var(--accent);
}

.mode-tab.active::after {
  background: var(--accent);
}

.mode-tab:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
  border-radius: 4px;
}

.mode-icon {
  flex-shrink: 0;
  display: block;
}
</style>
