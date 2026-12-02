<script setup lang="ts">
import { onMounted, ref } from 'vue';
import {
  formatIpcError,
  lspListActive,
  lspStartServer,
  lspStopServer,
  runtimeGetBudgetSnapshot,
  runtimeListLspServers,
  runtimeValidatePreviewUrl,
} from '../../ipc/client';
import type { LspServerStatus, LspSessionInfo, RuntimeBudgetSnapshot } from '../../ipc/types';

const budget = ref<RuntimeBudgetSnapshot | null>(null);
const lspServers = ref<LspServerStatus[]>([]);
const activeLspIds = ref<Set<string>>(new Set());
const previewUrl = ref('http://localhost:5173');
const previewStatus = ref<string | null>(null);
const error = ref<string | null>(null);

async function refreshRuntime(): Promise<void> {
  try {
    error.value = null;
    const [b, lsp, active] = await Promise.all([
      runtimeGetBudgetSnapshot(),
      runtimeListLspServers(),
      lspListActive(),
    ]);
    budget.value = b;
    lspServers.value = lsp;
    activeLspIds.value = new Set(active.map((a: LspSessionInfo) => a.serverId));
  } catch (err) {
    error.value = formatIpcError(err);
  }
}

async function toggleLsp(serverId: string): Promise<void> {
  try {
    error.value = null;
    if (activeLspIds.value.has(serverId)) {
      await lspStopServer(serverId);
    } else {
      await lspStartServer(serverId);
    }
    await refreshRuntime();
  } catch (err) {
    error.value = formatIpcError(err);
  }
}

async function checkPreviewUrl(): Promise<void> {
  try {
    error.value = null;
    const valid = await runtimeValidatePreviewUrl(previewUrl.value);
    previewStatus.value = `Allowed local preview: ${valid}`;
  } catch (err) {
    previewStatus.value = null;
    error.value = formatIpcError(err);
  }
}

onMounted(() => {
  void refreshRuntime();
});
</script>

<template>
  <section class="section">
    <div class="section-head">
      <div class="section-title">Runtime budget &amp; language servers</div>
      <button type="button" class="mini-btn" @click="refreshRuntime">Refresh</button>
    </div>

    <div v-if="error" class="err-note">{{ error }}</div>

    <div v-if="budget" class="kv-col">
      <div>
        RSS: <strong>{{ (budget.rssBytes / (1024 * 1024)).toFixed(1) }} MiB</strong>
        ({{ budget.budgetStatus.toUpperCase() }})
      </div>
      <div>
        PTYs: {{ budget.activePtyCount }}/{{ budget.limits.maxPtySessions }} · Agents:
        {{ budget.activeAgentCount }}/{{ budget.limits.maxAgentSessions }}
      </div>
    </div>

    <div class="lsp-list">
      <div v-for="s in lspServers" :key="s.id" class="lsp-row">
        <span>{{ s.language }}</span>
        <div class="lsp-actions">
          <span class="badge" :class="{ ok: s.installed }">
            {{ s.installed ? s.binary : 'missing' }}
          </span>
          <button
            v-if="s.installed"
            type="button"
            class="mini-btn"
            @click="toggleLsp(s.id)"
          >
            {{ activeLspIds.has(s.id) ? 'Stop' : 'Start' }}
          </button>
        </div>
      </div>
    </div>

    <div class="preview-row">
      <input v-model="previewUrl" type="text" class="text-input" placeholder="http://localhost:5173" />
      <button type="button" class="mini-btn" @click="checkPreviewUrl">Check Preview URL</button>
    </div>
    <div v-if="previewStatus" class="ok-note">{{ previewStatus }}</div>
  </section>
</template>

<style scoped>
.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.mini-btn {
  padding: 3px 8px;
  border-radius: 4px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-app);
  color: var(--text-primary);
  font-size: 11px;
  cursor: pointer;
}

.kv-col {
  display: flex;
  flex-direction: column;
  gap: 3px;
  font-size: 11px;
  color: var(--text-primary);
}

.lsp-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.lsp-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
  font-size: 11px;
}

.lsp-actions {
  display: flex;
  align-items: center;
  gap: 4px;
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

.preview-row {
  display: flex;
  gap: 6px;
}

.text-input {
  flex: 1;
  min-width: 0;
  background: var(--bg-app);
  color: var(--text-primary);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 4px 6px;
  font-size: 11px;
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
