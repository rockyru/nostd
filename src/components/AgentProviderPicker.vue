<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue';
import type { AgentProviderId } from '../ipc/types';
import { useAgentsStore } from '../stores/agents';
import ProviderIcon from './ProviderIcon.vue';
import {
  PROVIDER_INSTALL_COMMANDS,
  installableChatProviders,
  isChatProvider,
} from '../features/agents/providerInstall';

const emit = defineEmits<{
  (e: 'selected', provider: AgentProviderId): void;
}>();

const agents = useAgentsStore();
const menuOpen = ref(false);
const searchQuery = ref('');
const pickerRef = ref<HTMLElement | null>(null);
const searchInputRef = ref<HTMLInputElement | null>(null);

const chatProviders = computed(() => agents.providers.filter((p) => isChatProvider(p) && p.enabled));
const installRows = computed(() => installableChatProviders(agents.providers));
const missingCount = computed(() => installRows.value.filter((p) => !p.enabled).length);
const checking = ref(false);
const checkNote = ref('');
const copiedProvider = ref<AgentProviderId | null>(null);
let copiedTimer: ReturnType<typeof setTimeout> | null = null;

const activeChatProvider = computed(() => {
  if (agents.activeSession) {
    return agents.providers.find((p) => p.provider === agents.activeSession?.provider);
  }
  return (
    chatProviders.value.find((p) => p.provider === agents.preferredProvider) ??
    chatProviders.value[0]
  );
});

const filteredChatProviders = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q) return chatProviders.value;
  return chatProviders.value.filter(
    (p) =>
      providerShortLabel(p.provider).toLowerCase().includes(q) ||
      p.displayName.toLowerCase().includes(q) ||
      p.provider.toLowerCase().includes(q) ||
      p.billingMode.toLowerCase().includes(q),
  );
});

function providerShortLabel(provider: AgentProviderId): string {
  if (provider === 'claude-terminal') return 'Claude Code';
  if (provider === 'antigravity') return 'Antigravity';
  if (provider === 'codex') return 'Codex';
  return provider;
}

function providerBillingLabel(mode: string): string {
  if (mode === 'subscription') return 'Subs';
  if (mode === 'api-metered') return 'API';
  if (mode === 'local') return 'Local';
  return '';
}

async function copyInstallCommand(provider: AgentProviderId): Promise<void> {
  const command = PROVIDER_INSTALL_COMMANDS[provider];
  if (!command) return;
  try {
    await navigator.clipboard.writeText(command);
  } catch {
    return;
  }
  copiedProvider.value = provider;
  if (copiedTimer) clearTimeout(copiedTimer);
  copiedTimer = setTimeout(() => (copiedProvider.value = null), 1500);
}

async function checkAgain(): Promise<void> {
  const before = new Set(chatProviders.value.map((p) => p.provider));
  checking.value = true;
  checkNote.value = '';
  await agents.refreshProviders();
  checking.value = false;
  const found = chatProviders.value.filter((p) => !before.has(p.provider));
  checkNote.value = found.length
    ? `Added ${found.map((p) => providerShortLabel(p.provider)).join(', ')}`
    : 'Not found yet. Install, then check again.';
}

function toggleMenu(): void {
  menuOpen.value = !menuOpen.value;
  if (menuOpen.value) {
    searchQuery.value = '';
    checkNote.value = '';
    void nextTick(() => searchInputRef.value?.focus());
  }
}

function chooseProvider(provider: AgentProviderId): void {
  menuOpen.value = false;
  agents.selectChatProvider(provider);
  emit('selected', provider);
}

function onOutsideClick(ev: MouseEvent): void {
  if (!menuOpen.value) return;
  const root = pickerRef.value;
  if (root && !root.contains(ev.target as Node)) {
    menuOpen.value = false;
  }
}

onMounted(() => {
  window.addEventListener('mousedown', onOutsideClick);
});

onBeforeUnmount(() => {
  window.removeEventListener('mousedown', onOutsideClick);
  if (copiedTimer) clearTimeout(copiedTimer);
});
</script>

<template>
  <div
    v-if="installRows.length > 0 || chatProviders.length > 0"
    ref="pickerRef" class="provider-picker-wrap">
    <button
      type="button"
      class="provider-trigger"
      :aria-expanded="menuOpen"
      aria-haspopup="listbox"
      :title="activeChatProvider?.complianceNote ?? 'Switch AI provider'"
      @click="toggleMenu"
    >
      <ProviderIcon v-if="activeChatProvider" :provider="activeChatProvider.provider" :size="14" />
      <span v-else class="provider-dot" />
      <span class="provider-trigger-label">
        {{
          activeChatProvider
            ? providerShortLabel(activeChatProvider.provider)
            : chatProviders.length > 0
              ? 'Select AI'
              : 'Add AI'
        }}
      </span>
      <span v-if="chatProviders.length > 1" class="provider-count">
        {{ chatProviders.length }}
      </span>
      <svg
        class="provider-caret"
        :class="{ open: menuOpen }"
        viewBox="0 0 16 16"
        width="12"
        height="12"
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
      v-if="menuOpen"
      class="provider-menu"
      role="listbox"
      aria-label="AI providers"
      @keydown.escape.stop="menuOpen = false"
    >
      <input
        ref="searchInputRef"
        v-model="searchQuery"
        type="text"
        class="provider-search"
        placeholder="Filter AI providers…"
        @keydown.enter.prevent="
          filteredChatProviders[0] && chooseProvider(filteredChatProviders[0].provider)
        "
      />
      <div class="provider-list">
        <button
          v-for="p in filteredChatProviders"
          :key="p.provider"
          type="button"
          role="option"
          class="provider-option"
          :class="{ active: activeChatProvider?.provider === p.provider }"
          :aria-selected="activeChatProvider?.provider === p.provider"
          :title="p.complianceNote"
          @click="chooseProvider(p.provider)"
        >
          <ProviderIcon :provider="p.provider" :size="16" class="provider-option-icon" />
          <span class="provider-option-main">
            <span class="provider-option-name">{{ providerShortLabel(p.provider) }}</span>
            <span
              v-if="p.displayName !== providerShortLabel(p.provider)"
              class="provider-option-sub"
            >
              {{ p.displayName }}
            </span>
          </span>
          <span class="provider-option-meta">
            <span v-if="providerBillingLabel(p.billingMode)" class="provider-tag">
              {{ providerBillingLabel(p.billingMode) }}
            </span>
          </span>
        </button>
        <div v-if="filteredChatProviders.length === 0" class="provider-empty">
          {{ chatProviders.length === 0 ? 'No AI installed yet' : 'No matching providers' }}
        </div>
      </div>
      <div v-if="installRows.length > 0" class="provider-add">
        <div class="provider-add-head">Add provider</div>
        <div v-for="m in installRows" :key="m.provider" class="provider-add-row">
          <div class="provider-add-title">
            <ProviderIcon :provider="m.provider" :size="14" />
            <span class="provider-option-name">{{ providerShortLabel(m.provider) }}</span>
            <span class="provider-tag" :class="{ installed: m.enabled }">
              {{ m.enabled ? 'Installed' : 'Not installed' }}
            </span>
          </div>
          <div v-if="!m.enabled" class="provider-add-cmd">
            <code :title="PROVIDER_INSTALL_COMMANDS[m.provider]">{{
              PROVIDER_INSTALL_COMMANDS[m.provider]
            }}</code>
            <button
              type="button"
              class="provider-add-btn"
              title="Copy install command"
              @click="copyInstallCommand(m.provider)"
            >
              {{ copiedProvider === m.provider ? 'Copied' : 'Copy' }}
            </button>
          </div>
        </div>
        <div class="provider-add-foot">
          <span>{{
            checkNote ||
            (missingCount > 0 ? 'Run it in a terminal, then' : 'All available AIs are installed')
          }}</span>
          <button
            type="button"
            class="provider-add-btn"
            :disabled="checking"
            @click="checkAgain"
          >
            {{ checking ? 'Checking…' : 'Check again' }}
          </button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.provider-picker-wrap {
  position: relative;
}

.provider-trigger {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  padding: 0 9px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  transition: background-color 120ms ease, border-color 120ms ease;
}

.provider-trigger:hover {
  background: var(--bg-elevated);
  border-color: var(--border-strong);
}

.provider-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent);
  flex-shrink: 0;
}

.provider-trigger-label {
  max-width: 120px;
  overflow: hidden;
  text-overflow: ellipsis;
}

.provider-count {
  font-size: 10px;
  font-family: var(--font-mono);
  padding: 0 5px;
  line-height: 16px;
  border-radius: 999px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  color: var(--text-muted);
}

.provider-caret {
  color: var(--text-muted);
  transition: transform 140ms ease;
  flex-shrink: 0;
}

.provider-caret.open {
  transform: rotate(180deg);
}

.provider-menu {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  z-index: 80;
  width: 248px;
  padding: 6px;
  border-radius: 8px;
  border: 1px solid var(--border-strong);
  background: var(--bg-elevated);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.provider-search {
  width: 100%;
  height: 28px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-input);
  color: var(--text-primary);
  font-size: 12px;
  outline: none;
}

.provider-search:focus {
  border-color: var(--accent);
}

.provider-list {
  max-height: 220px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.provider-option {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
}

.provider-option:hover {
  background: var(--bg-hover);
}

.provider-option.active {
  background: var(--accent-muted);
}

.provider-option-main {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.provider-option-name {
  font-size: 12px;
  font-weight: 500;
  color: var(--text-primary);
}

.provider-option-sub {
  font-size: 10.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.provider-option-meta {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.provider-tag {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  color: var(--text-muted);
}

.provider-add {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding-top: 6px;
  border-top: 1px solid var(--border-subtle);
}

.provider-add-head {
  padding: 0 2px;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--text-muted);
}

.provider-add-row {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 0 2px;
}

.provider-add-title {
  display: flex;
  align-items: center;
  gap: 6px;
}

.provider-add-title .provider-tag {
  margin-left: auto;
}

.provider-tag.installed {
  color: var(--accent);
}

.provider-add-cmd {
  display: flex;
  align-items: center;
  gap: 6px;
}

.provider-add-cmd code {
  flex: 1;
  min-width: 0;
  padding: 3px 6px;
  border-radius: 4px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.provider-add-btn {
  flex-shrink: 0;
  height: 22px;
  padding: 0 8px;
  border-radius: 5px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11px;
  cursor: pointer;
}

.provider-add-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}

.provider-add-btn:disabled {
  opacity: 0.6;
  cursor: default;
}

.provider-add-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  padding: 0 2px;
  font-size: 11px;
  color: var(--text-muted);
}

.provider-empty {
  padding: 10px 8px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-muted);
}
</style>
