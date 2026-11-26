<script setup lang="ts">
import { onMounted, ref, watch } from 'vue';
import { extensionsList, extensionsSetEnabled, formatIpcError } from '../../ipc/client';
import type { ExtensionRecord } from '../../ipc/types';
import { useWorkspaceStore } from '../../stores/workspace';

const store = useWorkspaceStore();
const extensions = ref<ExtensionRecord[]>([]);
const error = ref<string | null>(null);
const loading = ref(false);

async function refresh(): Promise<void> {
  if (!store.workspace) {
    extensions.value = [];
    return;
  }
  loading.value = true;
  error.value = null;
  try {
    extensions.value = await extensionsList();
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    loading.value = false;
  }
}

async function toggleExtension(ext: ExtensionRecord): Promise<void> {
  if (!ext.valid) return;
  error.value = null;
  try {
    extensions.value = await extensionsSetEnabled(ext.id, !ext.enabled);
  } catch (err) {
    error.value = formatIpcError(err);
  }
}

onMounted(() => {
  void refresh();
});

watch(
  () => store.workspace?.canonicalPath,
  () => {
    void refresh();
  },
);
</script>

<template>
  <section class="section">
    <div class="header-row">
      <div class="section-title">EXTENSIONS (CAPABILITY-SCOPED)</div>
      <button type="button" class="mini-btn" :disabled="loading" @click="refresh">Refresh</button>
    </div>

    <div v-if="error" class="err-box">{{ error }}</div>

    <div v-if="!store.workspace" class="muted">
      Open a workspace to inspect <code>.nostd/extensions/*/nostd-extension.json</code>.
    </div>
    <div v-else-if="extensions.length === 0" class="muted">
      No workspace extensions found under <code>.nostd/extensions/</code>.
    </div>

    <div v-for="ext in extensions" :key="ext.id" class="ext-card">
      <div class="ext-top">
        <strong>{{ ext.name }}</strong>
        <span class="badge" :class="ext.valid ? (ext.enabled ? 'ok' : '') : 'warn'">
          {{ !ext.valid ? 'INVALID' : ext.enabled ? 'ENABLED' : 'TRUSTED OFF' }}
        </span>
      </div>
      <div class="ext-meta">
        <span>{{ ext.runtime }}</span>
        <span>v{{ ext.version }}</span>
        <span>{{ ext.limits.maxMemoryMb }} MiB / {{ ext.limits.maxExecutionMs }}ms</span>
      </div>
      <div v-if="ext.validationError" class="err-line">
        {{ ext.validationError }}
      </div>
      <div class="ext-actions">
        <button
          type="button"
          class="mini-btn"
          :disabled="!ext.valid"
          @click="toggleExtension(ext)"
        >
          {{ ext.enabled ? 'Disable' : 'Enable' }}
        </button>
      </div>
    </div>
  </section>
</template>

<style scoped>
.header-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 6px;
}

.section-title {
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.06em;
  color: var(--text-muted);
}

.mini-btn {
  border: none;
  border-radius: 4px;
  padding: 2px 7px;
  font-size: 11px;
  background: var(--bg-hover);
  color: var(--text-primary);
  cursor: pointer;
}

.mini-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.muted {
  font-size: 11px;
  color: var(--text-muted);
}

.ext-card {
  margin-top: 6px;
  padding: 7px 8px;
  border-radius: 5px;
  background: var(--bg-app);
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.ext-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
}

.ext-meta {
  display: flex;
  gap: 8px;
  font-size: 10px;
  color: var(--text-muted);
  font-family: var(--font-mono);
}

.badge {
  font-size: 9px;
  padding: 1px 5px;
  border-radius: 3px;
  background: var(--bg-hover);
}

.badge.ok {
  background: rgba(34, 197, 94, 0.2);
  color: #4ade80;
}

.badge.warn {
  background: rgba(239, 68, 68, 0.2);
  color: #f87171;
}

.err-box,
.err-line {
  font-size: 11px;
  color: #f87171;
}

.ext-actions {
  display: flex;
  justify-content: flex-end;
}
</style>
