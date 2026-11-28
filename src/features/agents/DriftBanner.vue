<script setup lang="ts">
import { computed, ref } from 'vue';
import type { DriftItem, DriftRemediation } from '../../ipc/types';
import { REMEDIATION_LABEL, driftActions, driftReasonLabel, driftSummary } from '../../utils/drift';

/**
 * Stale dependencies of a spec or task (SC-11). Lists each reason and offers
 * only the remediations the host can carry out. Never rewrites requirements.
 */
const props = defineProps<{
  items: DriftItem[];
  available: DriftRemediation[];
}>();
const emit = defineEmits<{ action: [remediation: DriftRemediation] }>();

const open = ref(false);
const actions = computed(() => driftActions(props.items, props.available));
</script>

<template>
  <div v-if="items.length" class="drift" role="status" data-testid="drift-banner">
    <div class="drift-head">
      <span class="drift-icon" aria-hidden="true">!</span>
      <span class="drift-summary">{{ driftSummary(items) }}</span>
      <button type="button" class="drift-link" :aria-expanded="open" @click="open = !open">
        {{ open ? 'Hide' : 'Details' }}
      </button>
    </div>
    <ul v-if="open" class="drift-list">
      <li v-for="i in items" :key="`${i.entity}:${i.id}:${i.reason}`" class="drift-item" :data-reason="i.reason">
        <span class="drift-reason">{{ driftReasonLabel(i.reason) }}</span>
        <span class="drift-detail">{{ i.detail }}</span>
      </li>
    </ul>
    <div v-if="actions.length" class="drift-actions" role="group" aria-label="Drift remediation">
      <button
        v-for="a in actions"
        :key="a"
        type="button"
        class="drift-btn"
        :data-testid="`drift-action-${a}`"
        @click="emit('action', a)"
      >
        {{ REMEDIATION_LABEL[a] }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.drift {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin: 8px 0;
  padding: 8px 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: color-mix(in srgb, var(--warn) 10%, transparent);
  font-size: 12px;
  color: var(--text-primary);
  min-width: 0;
}

.drift-head {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.drift-icon {
  flex: none;
  width: 16px;
  height: 16px;
  border-radius: 50%;
  border: 1px solid var(--warn);
  color: var(--warn);
  font-size: 11px;
  line-height: 14px;
  text-align: center;
  font-weight: 600;
}

.drift-summary {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}

.drift-link {
  flex: none;
  border: 0;
  background: none;
  color: var(--accent);
  cursor: pointer;
  font-size: 12px;
  padding: 0;
}

.drift-list {
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.drift-item {
  display: flex;
  flex-wrap: wrap;
  gap: 2px 8px;
  min-width: 0;
}

.drift-reason {
  font-weight: 600;
}

.drift-detail {
  color: var(--text-secondary);
  overflow-wrap: anywhere;
  min-width: 0;
}

.drift-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.drift-btn {
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  background: var(--bg-elevated, transparent);
  color: var(--text-primary);
  padding: 2px 8px;
  font-size: 12px;
  cursor: pointer;
}

.drift-btn:hover,
.drift-link:hover {
  text-decoration: underline;
}

.drift-btn:focus-visible,
.drift-link:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
