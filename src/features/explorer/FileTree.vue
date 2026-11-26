<script setup lang="ts">
import { nextTick, ref, watch } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import FileTreeNode from './FileTreeNode.vue';

const store = useWorkspaceStore();
const agents = useAgentsStore();
const showNewFileInput = ref(false);
const newFilePath = ref('');
const newFileInputRef = ref<HTMLInputElement | null>(null);

watch(
  () => store.pendingNewFileDir,
  (prefix) => {
    if (prefix !== null) {
      showNewFileInput.value = true;
      newFilePath.value = prefix;
      store.pendingNewFileDir = null;
      void nextTick(() => {
        newFileInputRef.value?.focus();
      });
    }
  },
);

function openNewFilePrompt(): void {
  showNewFileInput.value = true;
  newFilePath.value = '';
  void nextTick(() => {
    newFileInputRef.value?.focus();
  });
}

function cancelNewFile(): void {
  showNewFileInput.value = false;
  newFilePath.value = '';
}

async function submitNewFile(): Promise<void> {
  const target = newFilePath.value.trim();
  if (!target) {
    cancelNewFile();
    return;
  }
  const ok = await store.createFile(target);
  if (ok) {
    cancelNewFile();
    if (!agents.splitEditor) {
      agents.showDashboard = false;
    }
  }
}
</script>

<template>
  <aside class="explorer">
    <div class="explorer-header">
      <span>EXPLORER</span>
      <div class="header-right">
        <span v-if="store.workspace" class="ws-name">{{ store.workspace.name }}</span>
        <button
          v-if="store.workspace"
          type="button"
          class="new-file-btn"
          title="New File in Project"
          @click="openNewFilePrompt"
        >
          + File
        </button>
      </div>
    </div>

    <form v-if="showNewFileInput" class="new-file-form" @submit.prevent="submitNewFile">
      <input
        ref="newFileInputRef"
        v-model="newFilePath"
        type="text"
        class="new-file-input"
        placeholder="e.g. src/notes.md"
        @keydown.esc="cancelNewFile"
      />
      <button type="submit" class="new-file-ok" title="Create file">✓</button>
      <button type="button" class="new-file-cancel" title="Cancel" @click="cancelNewFile">×</button>
    </form>

    <div class="explorer-list">
      <div v-if="!store.workspace" class="empty">Open a workspace folder to browse files.</div>
      <FileTreeNode
        v-for="entry in store.entriesByDir[''] ?? []"
        :key="entry.relativePath"
        :entry="entry"
        :depth="0"
      />
    </div>
  </aside>
</template>

<style scoped>
.explorer {
  display: flex;
  flex-direction: column;
  width: 248px;
  min-width: 180px;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  overflow: hidden;
}

.explorer-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  padding: 8px 10px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.header-right {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.ws-name {
  color: var(--text-secondary);
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 90px;
}

.new-file-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 10px;
  padding: 2px 6px;
  cursor: pointer;
  flex-shrink: 0;
}

.new-file-btn:hover {
  border-color: var(--accent);
}

.new-file-form {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 6px 8px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
}

.new-file-input {
  flex: 1;
  min-width: 0;
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  background: var(--bg-surface);
  color: var(--text-primary);
  padding: 3px 6px;
  font-size: 11px;
  font-family: var(--font-mono);
}

.new-file-ok,
.new-file-cancel {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  padding: 2px 6px;
  font-size: 11px;
  cursor: pointer;
}

.explorer-list {
  flex: 1;
  overflow-y: auto;
  padding: 4px 0;
}

.empty {
  padding: 12px;
  font-size: 12px;
  color: var(--text-muted);
}
</style>
