<script setup lang="ts">
import FileTypeIcon from '../../components/FileTypeIcon.vue';
import type { DirEntry } from '../../ipc/types';
import { useWorkspaceStore } from '../../stores/workspace';

defineProps<{
  entry: DirEntry;
  depth: number;
}>();

const store = useWorkspaceStore();

function onClick(entry: DirEntry): void {
  if (entry.isDir) {
    void store.toggleDirectory(entry.relativePath);
  } else {
    void store.openFile(entry.relativePath);
  }
}
</script>

<template>
  <div>
    <button
      type="button"
      class="tree-row"
      :class="{
        active: !entry.isDir && store.activeTabPath === entry.relativePath,
      }"
      :style="{ paddingLeft: `${8 + depth * 14}px` }"
      @click="onClick(entry)"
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
    </button>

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
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.label.dir {
  color: var(--text-primary);
  font-weight: 500;
}

.badge {
  margin-left: auto;
  font-size: 10px;
  color: var(--text-muted);
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  padding: 0 4px;
}
</style>
