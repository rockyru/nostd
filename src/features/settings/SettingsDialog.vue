<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import { activeConfirm } from '../../utils/confirm';
import {
  SETTINGS_TABS,
  closeSettings,
  nextTabIndex,
  settingsOpen,
  settingsTab,
  type SettingsTabId,
} from '../../utils/settingsDialog';
import GeneralSettings from './GeneralSettings.vue';
import AiProvidersCard from './AiProvidersCard.vue';
import AiWorkflowCard from './AiWorkflowCard.vue';
import ContextIndexCard from './ContextIndexCard.vue';
import RemoteControlCard from './RemoteControlCard.vue';
import ExtensionsCard from './ExtensionsCard.vue';
import RuntimeBudgetCard from './RuntimeBudgetCard.vue';

const dialogEl = ref<HTMLElement | null>(null);
const bodyEl = ref<HTMLElement | null>(null);
const tabEls = ref<HTMLButtonElement[]>([]);
let returnFocus: HTMLElement | null = null;
let pressedOnBackdrop = false;

const activeIndex = computed(() =>
  Math.max(
    0,
    SETTINGS_TABS.findIndex((t) => t.id === settingsTab.value),
  ),
);
const active = computed(() => SETTINGS_TABS[activeIndex.value]);

function selectTab(id: SettingsTabId): void {
  settingsTab.value = id;
  if (bodyEl.value) bodyEl.value.scrollTop = 0;
}

function onTabKeydown(ev: KeyboardEvent): void {
  const next = nextTabIndex(activeIndex.value, ev.key, SETTINGS_TABS.length);
  if (next === null) return;
  ev.preventDefault();
  selectTab(SETTINGS_TABS[next].id);
  void nextTick(() => tabEls.value[next]?.focus());
}

const FOCUSABLE =
  'a[href], button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

function trapTab(ev: KeyboardEvent): void {
  const root = dialogEl.value;
  if (!root) return;
  const items = Array.from(root.querySelectorAll<HTMLElement>(FOCUSABLE)).filter(
    (el) => el.offsetParent !== null,
  );
  if (items.length === 0) return;
  const first = items[0];
  const last = items[items.length - 1];
  if (ev.shiftKey && document.activeElement === first) {
    ev.preventDefault();
    last.focus();
  } else if (!ev.shiftKey && document.activeElement === last) {
    ev.preventDefault();
    first.focus();
  }
}

function onKeydown(ev: KeyboardEvent): void {
  // A confirm opened from a settings card handles its own keys.
  if (!settingsOpen.value || activeConfirm.value) return;
  if (ev.key === 'Escape') {
    ev.preventDefault();
    ev.stopPropagation();
    closeSettings();
  } else if (ev.key === 'Tab') {
    trapTab(ev);
  }
}

function onBackdropDown(ev: MouseEvent): void {
  pressedOnBackdrop = ev.target === ev.currentTarget;
}

function onBackdropClick(ev: MouseEvent): void {
  // Only a click that starts and ends on the backdrop closes, so a text
  // selection dragged out of the dialog does not.
  if (pressedOnBackdrop && ev.target === ev.currentTarget && !activeConfirm.value) closeSettings();
  pressedOnBackdrop = false;
}

watch(
  settingsOpen,
  (open) => {
    if (open) {
      returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
      window.addEventListener('keydown', onKeydown, true);
      void nextTick(() => tabEls.value[activeIndex.value]?.focus());
    } else {
      window.removeEventListener('keydown', onKeydown, true);
      returnFocus?.focus?.();
      returnFocus = null;
    }
  },
  { immediate: true },
);

onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown, true));
</script>

<template>
  <Transition name="settings-fade">
    <div
      v-if="settingsOpen"
      class="settings-backdrop"
      data-testid="settings-dialog"
      @mousedown="onBackdropDown"
      @click="onBackdropClick"
    >
      <div
        ref="dialogEl"
        class="settings-dialog"
        role="dialog"
        aria-modal="true"
        aria-labelledby="settings-dialog-title"
      >
        <header class="settings-header">
          <h2 id="settings-dialog-title" class="settings-title">Settings</h2>
          <button
            type="button"
            class="close-btn"
            aria-label="Close settings"
            title="Close (Esc)"
            @click="closeSettings"
          >
            <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
              <path
                d="M4 4l8 8M12 4l-8 8"
                stroke="currentColor"
                stroke-width="1.6"
                stroke-linecap="round"
              />
            </svg>
          </button>
        </header>

        <nav class="settings-tabs" role="tablist" aria-label="Settings categories">
          <button
            v-for="(tab, i) in SETTINGS_TABS"
            :id="`settings-tab-${tab.id}`"
            :key="tab.id"
            ref="tabEls"
            type="button"
            role="tab"
            class="settings-tab"
            :class="{ active: i === activeIndex }"
            :aria-selected="i === activeIndex"
            :aria-controls="`settings-panel-${tab.id}`"
            :tabindex="i === activeIndex ? 0 : -1"
            @click="selectTab(tab.id)"
            @keydown="onTabKeydown"
          >
            {{ tab.label }}
          </button>
        </nav>

        <div
          :id="`settings-panel-${active.id}`"
          ref="bodyEl"
          class="settings-body"
          role="tabpanel"
          :aria-labelledby="`settings-tab-${active.id}`"
        >
          <p class="tab-intro">{{ active.description }}</p>
          <div class="groups">
            <GeneralSettings v-if="active.id === 'general'" />
            <template v-else-if="active.id === 'ai'">
              <AiProvidersCard />
              <AiWorkflowCard />
            </template>
            <ContextIndexCard v-else-if="active.id === 'context'" />
            <RemoteControlCard v-else-if="active.id === 'remote'" />
            <ExtensionsCard v-else-if="active.id === 'extensions'" />
            <RuntimeBudgetCard v-else-if="active.id === 'system'" />
          </div>
        </div>
      </div>
    </div>
  </Transition>
</template>

<style scoped>
.settings-backdrop {
  position: fixed;
  inset: 0;
  z-index: 150;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: rgba(0, 0, 0, 0.5);
  backdrop-filter: blur(2px);
}

.settings-dialog {
  display: flex;
  flex-direction: column;
  width: min(820px, 100%);
  height: min(680px, 100%);
  overflow: hidden;
  border: 1px solid var(--border-strong);
  border-radius: 12px;
  background: var(--bg-sidebar);
  box-shadow:
    0 24px 60px rgba(0, 0, 0, 0.45),
    0 2px 8px rgba(0, 0, 0, 0.2);
}

.settings-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 16px 20px 4px;
}

.settings-title {
  margin: 0;
  font-size: 16px;
  font-weight: 600;
  color: var(--text-primary);
}

.close-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.close-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.settings-tabs {
  display: flex;
  gap: 4px;
  padding: 0 14px;
  border-bottom: 1px solid var(--border-subtle);
  overflow-x: auto;
  scrollbar-width: none;
}

.settings-tab {
  position: relative;
  padding: 10px 8px 11px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: 12.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
  transition: color 0.12s ease;
}

.settings-tab::after {
  content: '';
  position: absolute;
  left: 8px;
  right: 8px;
  bottom: -1px;
  height: 2px;
  border-radius: 2px 2px 0 0;
  background: var(--accent);
  transform: scaleX(0);
  transition: transform 0.16s ease;
}

.settings-tab:hover {
  color: var(--text-primary);
}

.settings-tab.active {
  color: var(--text-primary);
}

.settings-tab.active::after {
  transform: scaleX(1);
}

.settings-tab:focus-visible {
  outline: 2px solid var(--accent-border);
  outline-offset: -4px;
  border-radius: 6px;
}

.settings-body {
  flex: 1;
  overflow-y: auto;
  padding: 16px 20px 24px;
}

.tab-intro {
  margin: 0 0 14px;
  font-size: 12px;
  color: var(--text-muted);
}

.groups {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

/* The cards were written for a narrow sidebar; give each one the same
   grouped look here. Extra class depth outranks the cards' own scoped rules. */
.settings-body .groups :deep(.section) {
  display: flex;
  flex-direction: column;
  gap: 10px;
  margin: 0;
  padding: 16px 18px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
}

.settings-body .groups :deep(.section-title) {
  font-size: 13px;
  font-weight: 600;
  letter-spacing: 0;
  color: var(--text-primary);
}

.settings-fade-enter-active,
.settings-fade-leave-active {
  transition: opacity 0.14s ease;
}

.settings-fade-enter-active .settings-dialog,
.settings-fade-leave-active .settings-dialog {
  transition: transform 0.16s ease;
}

.settings-fade-enter-from,
.settings-fade-leave-to {
  opacity: 0;
}

.settings-fade-enter-from .settings-dialog,
.settings-fade-leave-to .settings-dialog {
  transform: translateY(6px) scale(0.985);
}

@media (prefers-reduced-motion: reduce) {
  .settings-fade-enter-active,
  .settings-fade-leave-active,
  .settings-fade-enter-active .settings-dialog,
  .settings-fade-leave-active .settings-dialog,
  .settings-tab::after {
    transition: none;
  }
}
</style>
