<script setup lang="ts">
import type { ExecutionStatus } from '../../../utils/composerControls';
import { queuedLabel } from '../../../utils/composerControls';

defineProps<{
  status: ExecutionStatus;
  /** Time this turn has run (shown only while it runs). */
  elapsed: string | null;
  queuedCount: number;
  queueOpen: boolean;
}>();

const emit = defineEmits<{ (e: 'toggle-queue'): void }>();
</script>

<template>
  <div class="cmp-status" data-testid="composer-status">
    <span class="cmp-status-left" :class="status.tone">
      <span class="cmp-status-dot" aria-hidden="true" />
      <!-- Only the state is announced; the ticking timer would repeat every second. -->
      <span role="status">{{ status.label }}</span>
      <span v-if="elapsed && status.tone === 'run'" class="cmp-status-elapsed" :title="`Running for ${elapsed}`">
        {{ elapsed }}
      </span>
    </span>
    <button
      v-if="queuedCount > 0"
      type="button"
      class="cmp-status-queue"
      :aria-expanded="queueOpen"
      :aria-controls="queueOpen ? 'composer-queue' : undefined"
      :title="queueOpen ? 'Hide queued messages' : 'Show queued messages'"
      @click="emit('toggle-queue')"
    >
      <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true" class="cmp-icon">
        <path
          d="M6 4h8M6 8h8M6 12h8M2.5 4h.01M2.5 8h.01M2.5 12h.01"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-linecap="round"
        />
      </svg>
      <span>{{ queuedLabel(queuedCount) }}</span>
      <svg class="cmp-caret" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
        <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
  </div>
</template>

<style scoped>
.cmp-status {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: 2px 10px;
  min-height: 24px;
  padding: 0 4px;
  font-size: 12px;
}

.cmp-status-left {
  display: inline-flex;
  white-space: nowrap;
  align-items: center;
  gap: 7px;
  font-weight: 500;
  color: var(--text-secondary);
}

.cmp-status-left.run {
  color: var(--accent);
}

.cmp-status-left.warn {
  color: var(--warn);
}

.cmp-status-left.danger {
  color: var(--danger);
}

.cmp-status-dot {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}

.cmp-status-left.run .cmp-status-dot {
  animation: cmp-pulse 1.6s ease-in-out infinite;
}

.cmp-status-elapsed {
  margin-left: 4px;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 11.5px;
  font-weight: 400;
  font-variant-numeric: tabular-nums;
}

.cmp-status-queue {
  display: inline-flex;
  flex: none;
  white-space: nowrap;
  align-items: center;
  gap: 6px;
  padding: 2px 6px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  cursor: pointer;
}

.cmp-status-queue:hover,
.cmp-status-queue[aria-expanded='true'] {
  color: var(--text-primary);
  background: var(--bg-hover);
}

@keyframes cmp-pulse {
  0%,
  100% {
    opacity: 1;
  }
  50% {
    opacity: 0.35;
  }
}

@media (prefers-reduced-motion: reduce) {
  .cmp-status-left.run .cmp-status-dot {
    animation: none;
  }
}
</style>
