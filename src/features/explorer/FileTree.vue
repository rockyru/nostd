<script setup lang="ts">
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import FileTreeNode from './FileTreeNode.vue';

const store = useWorkspaceStore();
const agents = useAgentsStore();
const showCreateInput = ref(false);
const createMode = ref<'file' | 'folder'>('file');
const createPath = ref('');
const createInputRef = ref<HTMLInputElement | null>(null);
const newMenuOpen = ref(false);

function pickNew(mode: 'file' | 'folder'): void {
  newMenuOpen.value = false;
  openCreatePrompt(mode);
}

function onDocPointer(ev: PointerEvent): void {
  if (newMenuOpen.value && !(ev.target as Element | null)?.closest?.('.new-menu-wrap')) {
    newMenuOpen.value = false;
  }
}

onMounted(() => document.addEventListener('pointerdown', onDocPointer));
onBeforeUnmount(() => document.removeEventListener('pointerdown', onDocPointer));

watch(
  () => store.pendingNewFileDir,
  (prefix) => {
    if (prefix !== null) {
      createMode.value = store.pendingCreateMode;
      showCreateInput.value = true;
      createPath.value = prefix;
      store.pendingNewFileDir = null;
      void nextTick(() => {
        createInputRef.value?.focus();
      });
    }
  },
);

function openCreatePrompt(mode: 'file' | 'folder'): void {
  createMode.value = mode;
  showCreateInput.value = true;
  createPath.value = '';
  void nextTick(() => {
    createInputRef.value?.focus();
  });
}

function cancelCreate(): void {
  showCreateInput.value = false;
  createPath.value = '';
}

async function submitCreate(): Promise<void> {
  const target = createPath.value.trim();
  if (!target) {
    cancelCreate();
    return;
  }
  const ok =
    createMode.value === 'folder'
      ? await store.createFolder(target)
      : await store.createFile(target);
  if (ok) {
    const wasFile = createMode.value === 'file';
    cancelCreate();
    if (wasFile && !agents.splitEditor) {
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
        <div v-if="store.workspace" class="new-menu-wrap">
          <button
            type="button"
            class="new-btn"
            title="New file or folder"
            aria-haspopup="menu"
            :aria-expanded="newMenuOpen"
            data-testid="explorer-new"
            @click="newMenuOpen = !newMenuOpen"
          >
            + New ▾
          </button>
          <div v-if="newMenuOpen" class="new-menu" role="menu" @keydown.esc="newMenuOpen = false">
            <button type="button" role="menuitem" class="new-menu-item" @click="pickNew('file')">
              File
            </button>
            <button type="button" role="menuitem" class="new-menu-item" @click="pickNew('folder')">
              Folder
            </button>
          </div>
        </div>
      </div>
    </div>

    <form v-if="showCreateInput" class="new-file-form" @submit.prevent="submitCreate">
      <input
        ref="createInputRef"
        v-model="createPath"
        type="text"
        class="new-file-input"
        :placeholder="createMode === 'folder' ? 'e.g. src/components' : 'e.g. src/notes.md'"
        @keydown.esc="cancelCreate"
      />
      <button type="submit" class="new-file-ok" title="Create">✓</button>
      <button type="button" class="new-file-cancel" title="Cancel" @click="cancelCreate">×</button>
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
  background: var(--bg-sidebar);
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
  gap: 4px;
  min-width: 0;
}

.ws-name {
  color: var(--text-secondary);
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 68px;
}

.new-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-size: 10px;
  padding: 2px 6px;
  cursor: pointer;
  flex-shrink: 0;
}

.new-menu-wrap {
  position: relative;
}

.new-menu {
  position: absolute;
  right: 0;
  top: calc(100% + 4px);
  z-index: 20;
  min-width: 110px;
  padding: 4px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  box-shadow: 0 8px 20px rgb(0 0 0 / 30%);
}

.new-menu-item {
  display: block;
  width: 100%;
  border: none;
  background: transparent;
  color: var(--text-primary);
  text-align: left;
  font-size: 12px;
  font-weight: 400;
  letter-spacing: 0;
  padding: 4px 8px;
  border-radius: 4px;
  cursor: pointer;
}

.new-menu-item:hover {
  background: var(--bg-hover);
}

.new-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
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

.new-file-ok:hover,
.new-file-cancel:hover {
  background: var(--bg-hover);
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
