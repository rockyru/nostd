<script setup lang="ts">
import FileTypeIcon from '../../components/FileTypeIcon.vue';
import type { DirEntry } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';

defineProps<{
  entry: DirEntry;
  depth: number;
}>();

const store = useWorkspaceStore();
const agents = useAgentsStore();

async function onClick(entry: DirEntry): Promise<void> {
  if (entry.isDir) {
    await store.toggleDirectory(entry.relativePath);
  } else {
    await store.openFile(entry.relativePath);
    if (!agents.splitEditor) {
      agents.showDashboard = false;
    }
  }
}

async function onNewFileInDir(entry: DirEntry): Promise<void> {
  if (!store.expandedDirs[entry.relativePath]) {
    await store.toggleDirectory(entry.relativePath);
  }
  store.pendingNewFileDir = `${entry.relativePath}/`;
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
    >
      <span class="chevron">
        <template v-if="entry.isDir">
          {{ store.expandedDirs[entry.relativePath] ? '▾' : '▸' }}
        </template>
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
        @click.stop="onNewFileInDir(entry)"
      >
        +
      </button>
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
  width: 12px;
  text-align: center;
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
</style>
