<script setup lang="ts">
import { computed } from 'vue';
import type { DirEntry } from '../../ipc/types';
import { useWorkspaceStore } from '../../stores/workspace';
import FileTypeIcon from '../../components/FileTypeIcon.vue';

defineOptions({ name: 'RepoTreeNode' });

const props = defineProps<{ repoId: string; entry: DirEntry; depth: number }>();
const store = useWorkspaceStore();

const expanded = computed(() => Boolean(store.repoExpanded[props.repoId]?.[props.entry.relativePath]));
const children = computed(() => store.repoEntries[props.repoId]?.[props.entry.relativePath] ?? []);

function onClick(): void {
  if (props.entry.isDir) void store.toggleRepoDirectory(props.repoId, props.entry.relativePath);
  else void store.openRepoFile(props.repoId, props.entry.relativePath);
}
</script>

<template>
  <div>
    <button
      type="button"
      class="repo-node"
      :style="{ paddingLeft: `${12 + depth * 12}px` }"
      :title="entry.relativePath"
      data-testid="repo-tree-node"
      @click="onClick"
    >
      <span class="chev">{{ entry.isDir ? (expanded ? '▾' : '▸') : '' }}</span>
      <FileTypeIcon :name="entry.name" :is-dir="entry.isDir" :expanded="expanded" />
      <span class="label">{{ entry.name }}</span>
    </button>
    <template v-if="entry.isDir && expanded">
      <RepoTreeNode
        v-for="child in children"
        :key="child.relativePath"
        :repo-id="repoId"
        :entry="child"
        :depth="depth + 1"
      />
    </template>
  </div>
</template>

<style scoped>
.repo-node {
  display: flex;
  align-items: center;
  gap: 5px;
  width: 100%;
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  padding-top: 2px;
  padding-bottom: 2px;
  text-align: left;
  cursor: pointer;
}

.repo-node:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.chev {
  width: 10px;
  flex-shrink: 0;
  font-size: 10px;
  color: var(--text-muted);
}

.label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
