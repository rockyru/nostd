<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref } from 'vue';

const props = defineProps<{
  label: string;
  pinned: boolean;
  sessionCount: number;
  /** False for the "Other" group, which has no folder to open or reveal. */
  hasFolder: boolean;
}>();

const emit = defineEmits<{
  (e: 'toggle-pin'): void;
  (e: 'open-in-editor'): void;
  (e: 'reveal'): void;
  (e: 'copy-path'): void;
  (e: 'end-all'): void;
}>();

const open = ref(false);
const confirmingEnd = ref(false);
const rootRef = ref<HTMLElement | null>(null);

const revealLabel = (() => {
  const p = typeof navigator === 'undefined' ? '' : navigator.platform || navigator.userAgent;
  if (/mac/i.test(p)) return 'Reveal in Finder';
  if (/win/i.test(p)) return 'Show in Explorer';
  return 'Show in file manager';
})();

function close(): void {
  open.value = false;
  confirmingEnd.value = false;
}

function toggle(): void {
  if (open.value) close();
  else open.value = true;
}

function pick(action: () => void): void {
  close();
  action();
}

/** Ending sessions needs a second click so a stray click can't stop running agents. */
function onEndAll(): void {
  if (!confirmingEnd.value) {
    confirmingEnd.value = true;
    return;
  }
  close();
  emit('end-all');
}

function onOutside(ev: MouseEvent): void {
  if (open.value && rootRef.value && !rootRef.value.contains(ev.target as Node)) close();
}

onMounted(() => window.addEventListener('mousedown', onOutside));
onBeforeUnmount(() => window.removeEventListener('mousedown', onOutside));
</script>

<template>
  <div ref="rootRef" class="group-menu-wrap" @keydown.escape.stop="close">
    <button
      type="button"
      class="group-menu-btn"
      :class="{ active: open }"
      :title="`${props.label} actions`"
      :aria-label="`${props.label} actions`"
      aria-haspopup="menu"
      :aria-expanded="open"
      data-testid="session-group-menu"
      @click="toggle"
    >
      <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
        <circle cx="3.5" cy="8" r="1.2" fill="currentColor" />
        <circle cx="8" cy="8" r="1.2" fill="currentColor" />
        <circle cx="12.5" cy="8" r="1.2" fill="currentColor" />
      </svg>
    </button>

    <div v-if="open" class="group-menu" role="menu" :aria-label="`${props.label} actions`">
      <button type="button" role="menuitem" class="group-menu-item" @click="pick(() => emit('toggle-pin'))">
        <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
          <path
            d="M6 2.5h4l-.5 4 2 2v1H4.5v-1l2-2zM8 9.5v4"
            fill="none"
            stroke="currentColor"
            stroke-width="1.3"
            stroke-linejoin="round"
            stroke-linecap="round"
          />
        </svg>
        {{ props.pinned ? 'Unpin' : 'Pin to top' }}
      </button>
      <template v-if="props.hasFolder">
        <button type="button" role="menuitem" class="group-menu-item" @click="pick(() => emit('open-in-editor'))">
          <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
            <path
              d="M2.5 3.5h11v9h-11zM2.5 6h11M5.5 8.5 4 10l1.5 1.5M8 11.5h3"
              fill="none"
              stroke="currentColor"
              stroke-width="1.3"
              stroke-linejoin="round"
              stroke-linecap="round"
            />
          </svg>
          Open in editor
        </button>
        <div class="group-menu-sep" />
        <button type="button" role="menuitem" class="group-menu-item" @click="pick(() => emit('reveal'))">
          <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
            <path
              d="M1.75 4.25a1 1 0 0 1 1-1h3.2l1.5 1.5h5.8a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1H2.75a1 1 0 0 1-1-1z"
              fill="none"
              stroke="currentColor"
              stroke-width="1.3"
              stroke-linejoin="round"
            />
          </svg>
          {{ revealLabel }}
        </button>
        <button type="button" role="menuitem" class="group-menu-item" @click="pick(() => emit('copy-path'))">
          <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
            <rect x="5" y="5" width="8.5" height="8.5" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.3" />
            <path
              d="M10.5 3.25A1.75 1.75 0 0 0 8.75 1.5h-5A1.75 1.75 0 0 0 2 3.25v5c0 .97.78 1.75 1.75 1.75"
              fill="none"
              stroke="currentColor"
              stroke-width="1.3"
            />
          </svg>
          Copy path
        </button>
      </template>
      <div class="group-menu-sep" />
      <button
        type="button"
        role="menuitem"
        class="group-menu-item danger"
        data-testid="session-group-end-all"
        @click="onEndAll"
      >
        <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
          <path
            d="M4 4l8 8M12 4l-8 8"
            fill="none"
            stroke="currentColor"
            stroke-width="1.4"
            stroke-linecap="round"
          />
        </svg>
        {{
          confirmingEnd
            ? `Click again to end ${props.sessionCount}`
            : props.sessionCount === 1
              ? 'End session'
              : `End all ${props.sessionCount} sessions`
        }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.group-menu-wrap {
  position: relative;
  flex: none;
  display: inline-flex;
}

.group-menu-btn {
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.group-menu-btn:hover,
.group-menu-btn.active {
  background: var(--bg-surface);
  color: var(--text-primary);
}

.group-menu {
  position: absolute;
  top: calc(100% + 4px);
  right: 0;
  z-index: 80;
  min-width: 190px;
  padding: 4px;
  border-radius: 8px;
  border: 1px solid var(--border-strong);
  background: var(--bg-elevated);
  box-shadow: 0 8px 24px rgb(0 0 0 / 35%);
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.group-menu-item {
  display: flex;
  align-items: center;
  gap: 9px;
  width: 100%;
  padding: 6px 9px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  text-align: left;
  white-space: nowrap;
  cursor: pointer;
}

.group-menu-item svg {
  flex: none;
  color: var(--text-secondary);
}

.group-menu-item:hover {
  background: var(--bg-hover);
}

.group-menu-item.danger,
.group-menu-item.danger svg {
  color: #f87171;
}

.group-menu-sep {
  height: 1px;
  margin: 3px 4px;
  background: var(--border-subtle);
}
</style>
