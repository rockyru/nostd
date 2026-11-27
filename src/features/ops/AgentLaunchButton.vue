<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import type { AgentProviderId } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import ProviderIcon from '../../components/ProviderIcon.vue';
import OpsIcon from './OpsIcon.vue';
import { isChatProvider } from '../agents/providerInstall';

const props = defineProps<{
  label: string;
  busy?: boolean;
  disabled?: boolean;
  variant?: 'primary' | 'subtle';
}>();

const emit = defineEmits<{
  (e: 'launch', provider: AgentProviderId): void;
}>();

const agents = useAgentsStore();
const open = ref(false);
const root = ref<HTMLElement | null>(null);

onMounted(() => {
  if (agents.providers.length === 0) void agents.refreshProviders();
  window.addEventListener('mousedown', onOutside);
});
onBeforeUnmount(() => window.removeEventListener('mousedown', onOutside));

function onOutside(ev: MouseEvent): void {
  if (open.value && root.value && !root.value.contains(ev.target as Node)) open.value = false;
}

/** Chat-capable providers that are installed and enabled. */
const providers = computed(() =>
  agents.providers.filter((p) => p.enabled && isChatProvider(p)),
);

function providerLabel(id: AgentProviderId): string {
  if (id === 'claude-terminal') return 'Claude Code';
  if (id === 'antigravity') return 'Antigravity';
  if (id === 'codex') return 'Codex';
  return id;
}

function onClick(): void {
  if (providers.value.length === 1) {
    emit('launch', providers.value[0].provider);
    return;
  }
  open.value = !open.value;
}

function choose(id: AgentProviderId): void {
  open.value = false;
  emit('launch', id);
}
</script>

<template>
  <div ref="root" class="launch">
    <button
      type="button"
      class="launch-btn"
      :class="props.variant ?? 'primary'"
      :disabled="props.disabled || props.busy || providers.length === 0"
      :aria-expanded="providers.length > 1 ? open : undefined"
      :title="providers.length === 0 ? 'Install Claude Code or Antigravity to use agents' : undefined"
      @click="onClick"
    >
      <OpsIcon name="bot" :size="13" />
      <span>{{ props.busy ? 'Starting…' : props.label }}</span>
    </button>
    <div v-if="open" class="menu" role="menu">
      <button
        v-for="p in providers"
        :key="p.provider"
        type="button"
        role="menuitem"
        class="menu-item"
        @click="choose(p.provider)"
      >
        <ProviderIcon :provider="p.provider" :size="13" />
        <span>{{ providerLabel(p.provider) }}</span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.launch {
  position: relative;
}

.launch-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 6px;
  width: 100%;
  padding: 8px 12px;
  border-radius: 8px;
  font: inherit;
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
}

.launch-btn.primary {
  border: 1px solid color-mix(in srgb, var(--accent) 35%, transparent);
  background: var(--accent-muted);
  color: var(--status-running);
}

.launch-btn.primary:hover:not(:disabled) {
  background: color-mix(in srgb, var(--accent) 22%, transparent);
}

.launch-btn.subtle {
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  color: var(--text-primary);
}

.launch-btn.subtle:hover:not(:disabled) {
  background: var(--bg-hover);
}

.launch-btn:disabled {
  opacity: 0.55;
  cursor: default;
}

.menu {
  position: absolute;
  z-index: 20;
  left: 0;
  right: 0;
  bottom: calc(100% + 4px);
  padding: 4px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-elevated);
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.35);
}

.menu-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
}

.menu-item:hover {
  background: var(--bg-hover);
}
</style>
