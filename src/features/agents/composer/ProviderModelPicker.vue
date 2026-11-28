<script setup lang="ts">
import { computed, nextTick, ref } from 'vue';
import type { ProviderDescriptor } from '../../../ipc/types';
import type { AiOptionItem } from '../../../utils/composerControls';
import ProviderIcon from '../../../components/ProviderIcon.vue';
import { useAgentsStore } from '../../../stores/agents';
import { usePopover } from './usePopover';

const props = defineProps<{
  items: AiOptionItem[];
  currentLabel: string;
  activeProvider?: ProviderDescriptor;
}>();

const emit = defineEmits<{ (e: 'choose', item: AiOptionItem): void }>();

const agents = useAgentsStore();
const rootRef = ref<HTMLElement | null>(null);
const searchRef = ref<HTMLInputElement | null>(null);
const query = ref('');
const { open, toggle: togglePopover, close, onKeydown } = usePopover(rootRef, { focusItem: false });

const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return props.items;
  return props.items.filter((i) => i.label.toLowerCase().includes(q) || i.model.toLowerCase().includes(q));
});

function isActive(item: AiOptionItem): boolean {
  if (props.activeProvider?.provider !== item.provider) return false;
  switch (item.provider) {
    case 'claude-terminal':
      return agents.claudeModel === item.model;
    case 'codex':
      return agents.codexModel === item.model;
    case 'antigravity':
      return agents.antigravityModel === item.model;
    default:
      return (agents.httpModelsByProvider[item.provider] ?? filtered.value[0]?.model) === item.model;
  }
}

function toggle(): void {
  togglePopover();
  if (open.value) {
    query.value = '';
    void nextTick(() => searchRef.value?.focus());
  }
}

function choose(item: AiOptionItem): void {
  close();
  emit('choose', item);
}
</script>

<template>
  <div v-if="items.length > 0" ref="rootRef" class="cmp-pop-wrap" @keydown="onKeydown">
    <button
      type="button"
      class="cmp-chip"
      :aria-expanded="open"
      aria-haspopup="listbox"
      :aria-label="`AI provider and model: ${currentLabel}`"
      title="Search and pick the AI provider or model"
      data-testid="composer-model-picker"
      @click="toggle"
    >
      <ProviderIcon v-if="activeProvider" :provider="activeProvider.provider" :size="13" />
      <span class="cmp-chip-label cmp-model-label">{{ currentLabel }}</span>
      <svg class="cmp-caret" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
        <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    <div v-if="open" class="cmp-menu cmp-model-menu">
      <input
        ref="searchRef"
        v-model="query"
        type="text"
        class="cmp-search"
        placeholder="Search model or provider..."
        aria-label="Search model or provider"
        @keydown.enter.prevent="filtered[0] && choose(filtered[0])"
      />
      <div class="cmp-model-list" role="listbox" aria-label="AI models">
        <button
          v-for="item in filtered"
          :key="item.id"
          type="button"
          role="option"
          class="cmp-menu-item cmp-model-item"
          :class="{ active: isActive(item) }"
          :aria-selected="isActive(item)"
          @click="choose(item)"
        >
          <span class="cmp-model-main">
            <ProviderIcon :provider="item.provider" :size="14" />
            <span>{{ item.label }}</span>
          </span>
          <span class="cmp-model-group">{{ item.group }}</span>
        </button>
        <div v-if="filtered.length === 0" class="cmp-model-empty">No matching options</div>
      </div>
    </div>
  </div>
  <span v-else class="cmp-no-provider">No provider</span>
</template>

<style scoped>
.cmp-model-label {
  max-width: 190px;
}

.cmp-model-menu {
  gap: 6px;
  width: min(270px, 82vw);
}

.cmp-search {
  width: 100%;
  box-sizing: border-box;
  padding: 5px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  outline: none;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 12px;
}

.cmp-search::placeholder {
  color: var(--text-muted);
  opacity: 1;
}

.cmp-search:focus {
  border-color: var(--border-strong);
}

.cmp-model-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: 220px;
  overflow-y: auto;
}

.cmp-model-item {
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  color: var(--text-secondary);
}

.cmp-model-item.active,
.cmp-model-item:hover {
  color: var(--text-primary);
}

.cmp-model-main {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}

.cmp-model-group {
  flex: none;
  font-size: 10px;
  color: var(--text-muted);
}

.cmp-model-empty {
  padding: 8px;
  font-size: 11px;
  color: var(--text-muted);
  text-align: center;
}

.cmp-no-provider {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}
</style>
