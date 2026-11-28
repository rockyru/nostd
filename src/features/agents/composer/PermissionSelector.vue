<script setup lang="ts">
import { computed, ref } from 'vue';
import type { AgentApprovalMode } from '../../../ipc/types';
import { PERMISSION_MODES, permissionModeMeta } from '../../../utils/composerControls';
import { usePopover } from './usePopover';

const props = defineProps<{ mode: AgentApprovalMode }>();
const emit = defineEmits<{ (e: 'change', mode: AgentApprovalMode): void }>();

const rootRef = ref<HTMLElement | null>(null);
const { open, toggle, close, onKeydown } = usePopover(rootRef);
const current = computed(() => permissionModeMeta(props.mode));

function pick(mode: AgentApprovalMode): void {
  close();
  if (mode !== props.mode) emit('change', mode);
}
</script>

<template>
  <div ref="rootRef" class="cmp-pop-wrap" @keydown="onKeydown">
    <button
      type="button"
      class="cmp-chip"
      :class="{ elevated: current.elevated }"
      :aria-expanded="open"
      aria-haspopup="listbox"
      :aria-label="`Permission mode: ${current.label}`"
      :title="current.description"
      data-testid="composer-permission"
      @click="toggle"
    >
      <svg class="cmp-icon" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
        <path
          d="M8 1.8 3 3.6v4c0 3.1 2.1 5.4 5 6.6 2.9-1.2 5-3.5 5-6.6v-4L8 1.8Z"
          fill="none"
          stroke="currentColor"
          stroke-width="1.4"
          stroke-linejoin="round"
        />
        <path v-if="current.elevated" d="M8 5v3.4M8 10.6h.01" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        <path v-else d="m5.8 8 1.6 1.6 2.9-3" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
      <span class="cmp-chip-label cmp-collapsible">{{ current.label }}</span>
      <svg class="cmp-caret" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
        <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    <div v-if="open" class="cmp-menu" role="listbox" aria-label="Permission mode">
      <button
        v-for="m in PERMISSION_MODES"
        :key="m.value"
        type="button"
        role="option"
        class="cmp-menu-item"
        :class="{ active: m.value === mode }"
        :aria-selected="m.value === mode"
        @click="pick(m.value)"
      >
        <span class="cmp-menu-copy">
          <span class="cmp-menu-title" :class="{ 'cmp-warn': m.elevated }">{{ m.label }}</span>
          <span class="cmp-menu-sub">{{ m.description }}</span>
        </span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.cmp-warn {
  color: var(--warn);
}
</style>
