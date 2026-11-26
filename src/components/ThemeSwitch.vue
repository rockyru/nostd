<script setup lang="ts">
import { computed } from 'vue';
import { useWorkspaceStore } from '../stores/workspace';

withDefaults(defineProps<{ showLabel?: boolean }>(), { showLabel: false });

const store = useWorkspaceStore();
const isLight = computed(() => store.settings.theme === 'light');

function toggle(): void {
  void store.updateSettings({ theme: isLight.value ? 'dark' : 'light' });
}
</script>

<template>
  <button
    type="button"
    role="switch"
    class="theme-switch"
    :aria-checked="isLight"
    aria-label="Light theme"
    :title="isLight ? 'Switch to dark theme' : 'Switch to light theme'"
    @click="toggle"
  >
    <span class="track">
      <span class="thumb">
        <svg v-if="isLight" viewBox="0 0 24 24" width="10" height="10" aria-hidden="true">
          <circle cx="12" cy="12" r="4.5" fill="currentColor" />
          <g stroke="currentColor" stroke-width="2.2" stroke-linecap="round">
            <line x1="12" y1="1.5" x2="12" y2="4" />
            <line x1="12" y1="20" x2="12" y2="22.5" />
            <line x1="1.5" y1="12" x2="4" y2="12" />
            <line x1="20" y1="12" x2="22.5" y2="12" />
            <line x1="4.6" y1="4.6" x2="6.3" y2="6.3" />
            <line x1="17.7" y1="17.7" x2="19.4" y2="19.4" />
            <line x1="4.6" y1="19.4" x2="6.3" y2="17.7" />
            <line x1="17.7" y1="6.3" x2="19.4" y2="4.6" />
          </g>
        </svg>
        <svg v-else viewBox="0 0 24 24" width="10" height="10" aria-hidden="true">
          <path fill="currentColor" d="M20.5 14.6A8.5 8.5 0 0 1 9.4 3.5a8.5 8.5 0 1 0 11.1 11.1z" />
        </svg>
      </span>
    </span>
    <span v-if="showLabel" class="label">{{ isLight ? 'Light' : 'Dark' }}</span>
  </button>
</template>

<style scoped>
.theme-switch {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 2px;
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  cursor: pointer;
}

.track {
  position: relative;
  display: inline-block;
  width: 36px;
  height: 20px;
  border: 1px solid var(--border-strong);
  border-radius: 999px;
  background: var(--bg-elevated);
  transition: background 0.2s ease, border-color 0.2s ease;
}

.theme-switch[aria-checked='true'] .track {
  background: var(--accent-muted);
  border-color: var(--accent);
}

.thumb {
  position: absolute;
  top: 2px;
  left: 2px;
  display: grid;
  place-items: center;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  background: var(--text-primary);
  color: var(--bg-canvas);
  transition: transform 0.2s ease;
}

.theme-switch[aria-checked='true'] .thumb {
  transform: translateX(16px);
  background: var(--accent);
  color: var(--on-accent);
}

.theme-switch:hover .track {
  border-color: var(--text-muted);
}

.theme-switch:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: 2px;
  border-radius: 999px;
}

.label {
  color: var(--text-primary);
}

@media (prefers-reduced-motion: reduce) {
  .track,
  .thumb {
    transition: none;
  }
}
</style>
