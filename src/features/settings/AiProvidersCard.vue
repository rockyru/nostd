<script setup lang="ts">
import { onMounted, reactive, ref } from 'vue';
import {
  agentDeleteProviderApiKey,
  agentGetOllamaConfig,
  agentGetProviderKeyStatus,
  agentSetOllamaEndpoint,
  agentSetProviderApiKey,
  formatIpcError,
} from '../../ipc/client';
import type { AgentProviderId, OllamaConfigStatus, ProviderKeyStatus } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { providerShortLabel } from '../agents/providerInstall';

const agents = useAgentsStore();

const ollamaEndpoint = ref('http://127.0.0.1:11434');
const ollamaStatus = ref<OllamaConfigStatus | null>(null);
const keyStatuses = ref<ProviderKeyStatus[]>([]);
const draftKeys = reactive<Record<string, string>>({});
const saving = ref(false);
const notice = ref<string | null>(null);
const error = ref<string | null>(null);

async function refreshAll(): Promise<void> {
  try {
    error.value = null;
    const [ollama, keys] = await Promise.all([
      agentGetOllamaConfig(),
      agentGetProviderKeyStatus(),
    ]);
    ollamaStatus.value = ollama;
    ollamaEndpoint.value = ollama.endpoint;
    keyStatuses.value = keys;
  } catch (err) {
    error.value = formatIpcError(err);
  }
}

async function saveOllama(): Promise<void> {
  try {
    error.value = null;
    notice.value = null;
    saving.value = true;
    const updated = await agentSetOllamaEndpoint(ollamaEndpoint.value);
    ollamaStatus.value = updated;
    ollamaEndpoint.value = updated.endpoint;
    await agents.refreshProviders();
    notice.value = updated.reachable
      ? `Ollama reachable (${updated.models.length} model${updated.models.length === 1 ? '' : 's'})`
      : `Saved ${updated.endpoint} (daemon currently offline)`;
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    saving.value = false;
  }
}

async function saveKey(provider: AgentProviderId): Promise<void> {
  const val = (draftKeys[provider] ?? '').trim();
  if (!val) return;
  try {
    error.value = null;
    notice.value = null;
    saving.value = true;
    const updated = await agentSetProviderApiKey(provider, val);
    draftKeys[provider] = '';
    keyStatuses.value = keyStatuses.value.map((item) =>
      item.provider === provider ? updated : item,
    );
    await agents.refreshProviders();
    notice.value = `Saved ${providerShortLabel(provider)} key to OS Keychain.`;
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    saving.value = false;
  }
}

async function removeKey(provider: AgentProviderId): Promise<void> {
  try {
    error.value = null;
    notice.value = null;
    saving.value = true;
    const updated = await agentDeleteProviderApiKey(provider);
    keyStatuses.value = keyStatuses.value.map((item) =>
      item.provider === provider ? updated : item,
    );
    await agents.refreshProviders();
    notice.value = `Removed ${providerShortLabel(provider)} key from OS Keychain.`;
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    saving.value = false;
  }
}

function sourceBadgeLabel(row: ProviderKeyStatus): string {
  if (row.source === 'keychain') return 'Keychain';
  if (row.source === 'env') return 'Env';
  return 'Not set';
}

onMounted(() => {
  void refreshAll();
});
</script>

<template>
  <section class="section" aria-label="AI Providers">
    <div class="section-head">
      <div class="section-title">AI providers</div>
      <button type="button" class="mini-btn" :disabled="saving" @click="refreshAll">Refresh</button>
    </div>

    <div v-if="error" class="err-note">{{ error }}</div>
    <div v-if="notice" class="ok-note">{{ notice }}</div>

    <div class="sub-block">
      <div class="row-between">
        <span class="sub-label">Ollama (Local)</span>
        <span
          v-if="ollamaStatus"
          class="badge"
          :class="{ ok: ollamaStatus.reachable }"
        >
          {{
            ollamaStatus.reachable
              ? `Reachable · ${ollamaStatus.models.length} model${ollamaStatus.models.length === 1 ? '' : 's'}`
              : 'Offline'
          }}
        </span>
      </div>
      <div class="input-row">
        <input
          v-model="ollamaEndpoint"
          type="text"
          class="text-input"
          aria-label="Ollama loopback endpoint"
          placeholder="http://127.0.0.1:11434"
        />
        <button type="button" class="mini-btn" :disabled="saving" @click="saveOllama">
          Save &amp; Test
        </button>
      </div>
    </div>

    <div class="sub-block">
      <div class="sub-label">Metered API Providers</div>
      <p class="policy-note">
        Opt-in metered API billing — stored in OS Keychain only, never used as automatic fallback.
      </p>

      <div v-for="row in keyStatuses" :key="row.provider" class="key-card">
        <div class="row-between">
          <span class="key-name">{{ providerShortLabel(row.provider) }}</span>
          <span class="badge" :class="{ ok: row.configured }">
            {{ sourceBadgeLabel(row) }}
          </span>
        </div>
        <div class="input-row">
          <input
            v-model="draftKeys[row.provider]"
            type="password"
            autocomplete="off"
            spellcheck="false"
            class="text-input"
            :aria-label="`${providerShortLabel(row.provider)} API key`"
            :placeholder="row.envVar"
          />
          <button
            type="button"
            class="mini-btn"
            :disabled="saving || !(draftKeys[row.provider] ?? '').trim()"
            @click="saveKey(row.provider)"
          >
            Save
          </button>
          <button
            v-if="row.source === 'keychain'"
            type="button"
            class="mini-btn danger"
            :disabled="saving"
            @click="removeKey(row.provider)"
          >
            Remove
          </button>
        </div>
      </div>
    </div>
  </section>
</template>

<style scoped>
.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.sub-block {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.row-between {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.sub-label,
.key-name {
  font-size: 11px;
  font-weight: 600;
  color: var(--text-primary);
}

.policy-note {
  margin: 0;
  font-size: 10.5px;
  line-height: 1.35;
  color: var(--text-muted);
}

.key-card {
  padding: 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.input-row {
  display: flex;
  gap: 4px;
}

.text-input {
  flex: 1;
  min-width: 0;
  background: var(--bg-app);
  color: var(--text-primary);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 3px 6px;
  font-family: var(--font-mono);
  font-size: 10.5px;
}

.mini-btn {
  padding: 3px 7px;
  border-radius: 4px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-app);
  color: var(--text-primary);
  font-size: 10.5px;
  cursor: pointer;
  white-space: nowrap;
}

.mini-btn:disabled {
  opacity: 0.5;
  cursor: default;
}

.mini-btn.danger:hover:not(:disabled) {
  border-color: var(--danger);
  color: var(--danger);
}

.badge {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--bg-hover);
  color: var(--text-muted);
}

.badge.ok {
  background: var(--accent-muted);
  color: var(--text-primary);
}

.err-note {
  font-size: 11px;
  color: var(--danger);
}

.ok-note {
  font-size: 11px;
  color: var(--text-muted);
}
</style>
