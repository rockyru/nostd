<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import FileTreeNode from './FileTreeNode.vue';
import RepoTreeNode from './RepoTreeNode.vue';
import TreeCaret from '../../components/TreeCaret.vue';

const store = useWorkspaceStore();
const agents = useAgentsStore();
const showCreateInput = ref(false);
const createMode = ref<'file' | 'folder'>('file');
const createPath = ref('');
const createInputRef = ref<HTMLInputElement | null>(null);
const newMenuOpen = ref(false);

/** Multi-root view when the current workspace has more than one repository. */
const multiRoot = computed(() => (store.activeGroup?.repos.length ?? 0) > 1);
const openRoots = ref<Record<string, boolean>>({});

function isRootOpen(repoId: string): boolean {
  // The focused repository starts open; others start collapsed.
  return openRoots.value[repoId] ?? repoId === store.focusedRepoId;
}

function toggleRoot(repoId: string): void {
  const open = !isRootOpen(repoId);
  openRoots.value = { ...openRoots.value, [repoId]: open };
  if (open && repoId !== store.focusedRepoId && !store.repoEntries[repoId]?.['']) {
    void store.loadRepoDirectory(repoId, '');
  }
}

function rootMeta(repoId: string): string {
  const st = store.repoStatuses[repoId];
  if (!st?.isRepo) return '';
  const n = st.entries.length;
  return `${st.branch ?? 'detached'}${n ? ` · ${n} change${n === 1 ? '' : 's'}` : ''}`;
}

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
      <template v-else-if="multiRoot && store.activeGroup">
        <section v-for="repo in store.activeGroup.repos" :key="repo.workspaceId" class="repo-root">
          <button
            type="button"
            class="repo-root-head"
            :class="{ focused: repo.workspaceId === store.focusedRepoId }"
            :title="repo.canonicalPath"
            data-testid="explorer-repo-root"
            @click="toggleRoot(repo.workspaceId)"
          >
            <span class="chev"><TreeCaret :open="isRootOpen(repo.workspaceId)" /></span>
            <span class="repo-root-name">{{ repo.name }}</span>
            <span class="repo-root-meta" :title="rootMeta(repo.workspaceId)">{{
              rootMeta(repo.workspaceId)
            }}</span>
          </button>
          <template v-if="isRootOpen(repo.workspaceId)">
            <template v-if="repo.workspaceId === store.focusedRepoId">
              <FileTreeNode
                v-for="entry in store.entriesByDir[''] ?? []"
                :key="entry.relativePath"
                :entry="entry"
                :depth="0"
              />
            </template>
            <template v-else>
              <RepoTreeNode
                v-for="entry in store.repoEntries[repo.workspaceId]?.[''] ?? []"
                :key="entry.relativePath"
                :repo-id="repo.workspaceId"
                :entry="entry"
                :depth="0"
              />
            </template>
          </template>
        </section>
      </template>
      <template v-else>
        <FileTreeNode
          v-for="entry in store.entriesByDir[''] ?? []"
          :key="entry.relativePath"
          :entry="entry"
          :depth="0"
        />
      </template>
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

.repo-root-head {
  display: flex;
  align-items: center;
  gap: 5px;
  width: 100%;
  border: none;
  background: transparent;
  color: var(--text-secondary);
  padding: 4px 8px;
  font-size: 11px;
  font-weight: 600;
  text-align: left;
  cursor: pointer;
}

.repo-root-head:hover {
  background: var(--bg-hover);
}

.repo-root-head.focused .repo-root-name {
  color: var(--text-primary);
}

.repo-root-head .chev {
  display: inline-flex;
  width: 12px;
  flex-shrink: 0;
  color: var(--text-muted);
}

.repo-root-name {
  flex-shrink: 0;
  max-width: 70%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

/* Branch and changes give way first, truncating on the right. */
.repo-root-meta {
  flex: 1 1 auto;
  min-width: 0;
  margin-left: 6px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  text-align: right;
  font-weight: 400;
  font-size: 10.5px;
  color: var(--text-muted);
}

.empty {
  padding: 12px;
  font-size: 12px;
  color: var(--text-muted);
}
</style>
