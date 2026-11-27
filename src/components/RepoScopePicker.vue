<script setup lang="ts">
import { computed, watch } from 'vue';
import { useAgentsStore } from '../stores/agents';
import { useWorkspaceStore } from '../stores/workspace';

/** Picks which workspace repository the next agent session runs in (W5). */
const agents = useAgentsStore();
const workspace = useWorkspaceStore();

const repos = computed(() => workspace.activeGroup?.repos ?? []);
const focused = computed(() => repos.value.find((r) => r.workspaceId === workspace.focusedRepoId));

// Forget a choice that no longer belongs to the current workspace.
watch(
  () => [workspace.activeGroupId, repos.value.length],
  () => {
    const id = agents.newSessionRepoId;
    if (id && !repos.value.some((r) => r.workspaceId === id)) agents.setNewSessionRepoId(null);
  },
);

function onChange(ev: Event): void {
  const value = (ev.target as HTMLSelectElement).value;
  // The focused repository is the default (null): the backend uses the open folder.
  agents.setNewSessionRepoId(value && value !== workspace.focusedRepoId ? value : null);
}
</script>

<template>
  <label v-if="repos.length > 1" class="repo-scope">
    <span>Run in</span>
    <select
      :value="agents.newSessionRepoId ?? workspace.focusedRepoId ?? ''"
      aria-label="Repository for new agent sessions"
      data-testid="agent-repo-scope"
      @change="onChange"
    >
      <option v-for="r in repos" :key="r.workspaceId" :value="r.workspaceId">
        {{ r.name }}{{ r.workspaceId === focused?.workspaceId ? ' (focused)' : '' }}
      </option>
    </select>
  </label>
</template>

<style scoped>
.repo-scope {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-secondary);
}

.repo-scope select {
  flex: 1;
  min-width: 0;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  border-radius: 5px;
  padding: 2px 6px;
  font-size: 12px;
}
</style>
