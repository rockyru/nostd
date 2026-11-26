<script setup lang="ts">
import { useWorkspaceStore } from '../../stores/workspace';
import FileTreeNode from './FileTreeNode.vue';

const store = useWorkspaceStore();
</script>

<template>
  <aside class="explorer">
    <div class="explorer-header">
      <span>EXPLORER</span>
      <span v-if="store.workspace" class="ws-name">{{ store.workspace.name }}</span>
    </div>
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
  padding: 8px 10px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.ws-name {
  color: var(--text-secondary);
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 130px;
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
