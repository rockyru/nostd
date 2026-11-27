<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import FileTypeIcon from '../../components/FileTypeIcon.vue';
import TreeCaret from '../../components/TreeCaret.vue';
import type { DirEntry } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import { requestConfirm } from '../../utils/confirm';

const props = defineProps<{
  entry: DirEntry;
  depth: number;
}>();

const store = useWorkspaceStore();
const agents = useAgentsStore();
const menuPos = ref<{ x: number; y: number } | null>(null);

const isPreviewable = computed(() =>
  !props.entry.isDir && /\.(md|markdown|mdx|json|jsonc|csv|tsv)$/i.test(props.entry.name),
);

function closeMenu(): void {
  menuPos.value = null;
}

onMounted(() => {
  window.addEventListener('click', closeMenu);
});

onBeforeUnmount(() => {
  window.removeEventListener('click', closeMenu);
});

async function onClick(entry: DirEntry): Promise<void> {
  closeMenu();
  if (entry.isDir) {
    await store.toggleDirectory(entry.relativePath);
  } else {
    store.filePreviewMode = false;
    await store.openFile(entry.relativePath);
    if (!agents.splitEditor) {
      agents.showDashboard = false;
    }
  }
}

function onContextMenu(event: MouseEvent): void {
  menuPos.value = { x: event.clientX, y: event.clientY };
}

async function openAsPreview(): Promise<void> {
  closeMenu();
  await store.openFile(props.entry.relativePath);
  store.filePreviewMode = true;
  if (!agents.splitEditor) {
    agents.showDashboard = false;
  }
}

async function openAsSource(): Promise<void> {
  closeMenu();
  store.filePreviewMode = false;
  await store.openFile(props.entry.relativePath);
  if (!agents.splitEditor) {
    agents.showDashboard = false;
  }
}

async function onCreateInDir(entry: DirEntry, mode: 'file' | 'folder'): Promise<void> {
  closeMenu();
  if (!store.expandedDirs[entry.relativePath]) {
    await store.toggleDirectory(entry.relativePath);
  }
  store.pendingCreateMode = mode;
  store.pendingNewFileDir = `${entry.relativePath}/`;
}

async function onDeleteEntry(entry: DirEntry): Promise<void> {
  closeMenu();
  const kind = entry.isDir ? 'folder' : 'file';
  const ok = await requestConfirm({
    title: `Delete ${kind}`,
    message: `Are you sure you want to permanently delete "${entry.relativePath}"?`,
    confirmLabel: 'Delete',
    danger: true,
  });
  if (!ok) return;
  await store.deleteEntry(entry.relativePath);
}
</script>

<template>
  <div>
    <div
      class="tree-row"
      :class="{
        active: !entry.isDir && store.activeTabPath === entry.relativePath,
      }"
      :style="{ paddingLeft: `${8 + depth * 14}px` }"
      role="button"
      tabindex="0"
      @click="onClick(entry)"
      @keydown.enter="onClick(entry)"
      @contextmenu.prevent.stop="onContextMenu($event)"
    >
      <span class="chevron">
        <TreeCaret v-if="entry.isDir" :open="Boolean(store.expandedDirs[entry.relativePath])" />
      </span>
      <FileTypeIcon
        :name="entry.name"
        :is-dir="entry.isDir"
        :expanded="Boolean(store.expandedDirs[entry.relativePath])"
      />
      <span class="label" :class="{ dir: entry.isDir }">
        {{ entry.name }}
      </span>
      <span v-if="entry.isSymlink" class="badge">link</span>
      <button
        v-if="entry.isDir"
        type="button"
        class="add-in-dir"
        title="New file inside folder"
        @click.stop="onCreateInDir(entry, 'file')"
      >
        +
      </button>
    </div>

    <div
      v-if="menuPos"
      class="ctx-menu"
      :style="{ left: `${menuPos.x}px`, top: `${menuPos.y}px` }"
      @click.stop
    >
      <template v-if="entry.isDir">
        <button
          type="button"
          class="ctx-item"
          @click="onCreateInDir(entry, 'file')"
        >
          New File Here
        </button>
        <button
          type="button"
          class="ctx-item"
          @click="onCreateInDir(entry, 'folder')"
        >
          New Folder Here
        </button>
        <button
          type="button"
          class="ctx-item danger"
          @click="onDeleteEntry(entry)"
        >
          Delete Folder
        </button>
      </template>
      <template v-else>
        <button
          v-if="isPreviewable"
          type="button"
          class="ctx-item"
          @click="openAsPreview"
        >
          Open Preview
        </button>
        <button
          type="button"
          class="ctx-item"
          @click="openAsSource"
        >
          Open in Editor
        </button>
        <button
          type="button"
          class="ctx-item danger"
          @click="onDeleteEntry(entry)"
        >
          Delete File
        </button>
      </template>
    </div>

    <div v-if="entry.isDir && store.expandedDirs[entry.relativePath]">
      <FileTreeNode
        v-for="child in store.entriesByDir[entry.relativePath] ?? []"
        :key="child.relativePath"
        :entry="child"
        :depth="depth + 1"
      />
    </div>
  </div>
</template>

<style scoped>
.tree-row {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  box-sizing: border-box;
  border: 0;
  background: transparent;
  padding: 4px 8px;
  text-align: left;
  cursor: pointer;
  color: var(--text-secondary);
  font-size: 12px;
  line-height: 1.4;
}

.tree-row:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.tree-row.active {
  background: var(--accent-muted);
  color: var(--text-primary);
}

.chevron {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 12px;
  color: var(--text-muted);
  flex-shrink: 0;
}

.label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.label.dir {
  color: var(--text-primary);
  font-weight: 500;
}

.badge {
  font-size: 10px;
  color: var(--text-muted);
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  padding: 0 4px;
}

.add-in-dir {
  opacity: 0;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-size: 11px;
  line-height: 1;
  padding: 1px 5px;
  cursor: pointer;
}

.tree-row:hover .add-in-dir {
  opacity: 1;
}

.ctx-menu {
  position: fixed;
  z-index: 9999;
  min-width: 150px;
  padding: 4px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-elevated);
  box-shadow: 0 10px 24px rgba(0, 0, 0, 0.45);
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.ctx-item {
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-primary);
  padding: 6px 10px;
  text-align: left;
  font-size: 12px;
  cursor: pointer;
}

.ctx-item:hover {
  background: var(--bg-hover);
}
</style>
