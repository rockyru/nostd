<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import type { AgentProviderId } from '../ipc/types';
import { useWorkspaceStore } from '../stores/workspace';
import {
  activeExecutionStrategyLabel,
  describeProviderStrategySupport,
  EXECUTION_STRATEGIES,
  normalizeAgentWorkflowConfig,
  workflowPreset,
  type CanonicalExecutionStrategyId,
} from '../utils/agentWorkflow';

const props = defineProps<{
  provider?: AgentProviderId | string | null;
}>();

const workspace = useWorkspaceStore();
const open = ref(false);
const rootRef = ref<HTMLElement | null>(null);

const wf = computed(() => normalizeAgentWorkflowConfig(workspace.settings.agentWorkflow));

const selectedStrategy = computed<CanonicalExecutionStrategyId | 'custom'>(() => {
  if (!wf.value.enabled || wf.value.profile === 'manual') return 'manual';
  if (wf.value.profile === 'custom') return 'custom';
  if (
    wf.value.profile === 'performance' ||
    wf.value.profile === 'balanced' ||
    wf.value.profile === 'economy' ||
    wf.value.profile === 'precision'
  ) {
    return wf.value.profile;
  }
  return 'balanced';
});

const triggerLabel = computed(() => activeExecutionStrategyLabel(wf.value));
const capabilityNote = computed(() => describeProviderStrategySupport(props.provider));

function isSelected(id: CanonicalExecutionStrategyId): boolean {
  return selectedStrategy.value === id;
}

function togglePopover(): void {
  open.value = !open.value;
}

function closePopover(): void {
  open.value = false;
}

function selectStrategy(id: CanonicalExecutionStrategyId): void {
  open.value = false;
  void workspace.updateSettings({ agentWorkflow: workflowPreset(id) });
}

function onOutsideMouseDown(ev: MouseEvent): void {
  if (!open.value) return;
  if (rootRef.value && !rootRef.value.contains(ev.target as Node)) {
    open.value = false;
  }
}

onMounted(() => {
  window.addEventListener('mousedown', onOutsideMouseDown);
});

onBeforeUnmount(() => {
  window.removeEventListener('mousedown', onOutsideMouseDown);
});
</script>

<template>
  <div ref="rootRef" class="strategy-picker-wrap">
    <button
      type="button"
      class="composer-select strategy-trigger"
      :class="{ manual: selectedStrategy === 'manual' }"
      aria-haspopup="dialog"
      :aria-expanded="open"
      aria-label="Execution strategy"
      title="Configure execution strategy and token optimization"
      @click="togglePopover"
    >
      <svg
        class="strategy-icon"
        viewBox="0 0 16 16"
        width="13"
        height="13"
        fill="none"
        stroke="currentColor"
        stroke-width="1.5"
        stroke-linecap="round"
        aria-hidden="true"
      >
        <path d="M2 4h12M2 8h12M2 12h12" />
        <path d="M5.5 2.5v3M10.5 6.5v3M6.5 10.5v3" />
      </svg>
      <span class="strategy-trigger-label">{{ triggerLabel }}</span>
      <svg
        class="caret"
        :class="{ open }"
        viewBox="0 0 16 16"
        width="11"
        height="11"
        aria-hidden="true"
      >
        <path
          d="M4 6l4 4 4-4"
          fill="none"
          stroke="currentColor"
          stroke-width="1.75"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </button>

    <div
      v-if="open"
      class="strategy-popover"
      role="dialog"
      aria-label="Execution strategy"
      @keydown.escape.stop="closePopover"
    >
      <div class="strategy-popover-head">
        <svg
          class="strategy-head-icon"
          viewBox="0 0 16 16"
          width="14"
          height="14"
          fill="none"
          stroke="currentColor"
          stroke-width="1.6"
          stroke-linecap="round"
          aria-hidden="true"
        >
          <path d="M2 4h12M2 8h12M2 12h12" />
          <path d="M5.5 2.5v3M10.5 6.5v3M6.5 10.5v3" />
        </svg>
        <span class="strategy-popover-title">Execution strategy</span>
      </div>

      <div class="strategy-options" role="radiogroup" aria-label="Execution strategy options">
        <button
          v-for="opt in EXECUTION_STRATEGIES"
          :key="opt.id"
          type="button"
          role="radio"
          class="strategy-option"
          :class="{ selected: isSelected(opt.id) }"
          :aria-checked="isSelected(opt.id)"
          @click="selectStrategy(opt.id)"
        >
          <span class="strategy-radio" :class="{ selected: isSelected(opt.id) }" aria-hidden="true">
            <span v-if="isSelected(opt.id)" class="strategy-radio-dot" />
          </span>
          <span class="strategy-option-copy">
            <span class="strategy-option-label">{{ opt.label }}</span>
            <span class="strategy-option-desc">{{ opt.description }}</span>
          </span>
        </button>
      </div>

      <p class="strategy-footnote">
        {{ capabilityNote }}
      </p>
    </div>
  </div>
</template>

<style scoped>
.strategy-picker-wrap {
  position: relative;
  min-width: 0;
}

.strategy-trigger {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 26px;
  padding: 0 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
}

.strategy-trigger:hover {
  color: var(--text-primary);
  border-color: var(--border-strong);
  background: var(--bg-hover);
}

.strategy-icon {
  color: var(--accent);
  flex-shrink: 0;
}

.strategy-trigger.manual .strategy-icon {
  color: var(--text-muted);
}

.strategy-trigger-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.caret {
  color: var(--text-secondary);
  flex-shrink: 0;
  transition: transform 120ms ease;
}

.caret.open {
  transform: rotate(180deg);
}

.strategy-popover {
  position: absolute;
  bottom: calc(100% + 8px);
  right: 0;
  width: min(390px, 88vw);
  padding: 12px 14px;
  border-radius: 10px;
  border: 1px solid var(--border-strong);
  background: var(--bg-elevated);
  box-shadow: 0 14px 32px rgba(0, 0, 0, 0.38);
  z-index: 30;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.strategy-popover-head {
  display: flex;
  align-items: center;
  gap: 7px;
}

.strategy-head-icon {
  color: var(--accent);
  flex-shrink: 0;
}

.strategy-popover-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.strategy-options {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.strategy-option {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  width: 100%;
  padding: 6px 8px;
  border: 1px solid transparent;
  border-radius: 7px;
  background: transparent;
  text-align: left;
  cursor: pointer;
  transition: background-color 120ms ease, border-color 120ms ease;
}

.strategy-option:hover {
  background: var(--bg-hover);
}

.strategy-option.selected {
  background: var(--accent-muted);
  border-color: var(--accent-border);
}

.strategy-radio {
  flex: none;
  margin-top: 2px;
  width: 15px;
  height: 15px;
  border-radius: 50%;
  border: 1.5px solid var(--border-strong);
  background: var(--bg-surface);
  display: grid;
  place-items: center;
  box-sizing: border-box;
}

.strategy-radio.selected {
  border-color: var(--accent);
  background: var(--accent);
}

.strategy-radio-dot {
  width: 5px;
  height: 5px;
  border-radius: 50%;
  background: var(--on-accent);
}

.strategy-option-copy {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 2px 6px;
  min-width: 0;
  font-size: 12px;
  line-height: 1.4;
}

.strategy-option-label {
  font-weight: 600;
  color: var(--text-primary);
}

.strategy-option-desc {
  color: var(--text-secondary);
  font-size: 11.5px;
}

.strategy-footnote {
  margin: 0;
  padding-top: 8px;
  border-top: 1px solid var(--border-subtle);
  font-size: 11px;
  line-height: 1.45;
  color: var(--text-muted);
}
</style>
