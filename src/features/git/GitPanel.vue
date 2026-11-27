<script setup lang="ts">
import { ref } from 'vue';
import { useWorkspaceStore } from '../../stores/workspace';
import { requestConfirm } from '../../utils/confirm';

const store = useWorkspaceStore();
const newBranchName = ref('');
const createNewBranch = ref(true);

async function onCreateWorktree(): Promise<void> {
  const branch = newBranchName.value.trim();
  if (!branch) return;
  const created = await store.createWorktree(branch, createNewBranch.value);
  if (created) {
    newBranchName.value = '';
  }
}

async function onRemoveWorktree(wtPath: string): Promise<void> {
  const ok = await requestConfirm({
    title: 'Remove Git worktree',
    message: `Remove worktree at "${wtPath}"?`,
    confirmLabel: 'Remove',
    danger: true,
  });
  if (!ok) return;
  await store.removeWorktree(wtPath);
}
</script>

<template>
  <aside class="panel">
    <div class="panel-header">
      <span>SOURCE CONTROL</span>
      <button
        type="button"
        class="mini-btn"
        :disabled="!store.workspace || store.gitLoading"
        @click="store.refreshGit()"
      >
        ↻
      </button>
    </div>

    <div v-if="!store.workspace" class="empty">Open a workspace to inspect Git status.</div>
    <div v-else-if="store.gitSummary && !store.gitSummary.isRepo" class="empty">
      Current folder is not a Git repository.
    </div>

    <div v-else class="scroll-body">
      <section class="section">
        <div class="branch-bar">
          <span class="branch-name">{{ store.gitSummary?.branch ?? 'detached HEAD' }}</span>
          <span v-if="store.gitSummary?.headSha" class="sha">{{ store.gitSummary.headSha }}</span>
          <span v-if="store.gitSummary?.dirty" class="badge warn">dirty</span>
          <span v-else class="badge ok">clean</span>
        </div>
        <div
          v-if="store.gitSummary && (store.gitSummary.ahead > 0 || store.gitSummary.behind > 0)"
          class="sync-meta"
        >
          ↑{{ store.gitSummary.ahead }} ↓{{ store.gitSummary.behind }}
        </div>
      </section>

      <section class="section">
        <div class="section-title">CHANGES ({{ store.gitSummary?.entries.length ?? 0 }})</div>
        <div v-if="!store.gitSummary?.entries.length" class="empty-inline">Working tree clean.</div>
        <div
          v-for="entry in store.gitSummary?.entries ?? []"
          :key="entry.relativePath"
          class="change-row"
        >
          <span class="status-code">{{ entry.indexStatus }}{{ entry.worktreeStatus }}</span>
          <span class="file-path" :title="entry.relativePath">{{ entry.relativePath }}</span>
          <div class="diff-actions">
            <button
              v-if="entry.staged"
              type="button"
              class="mini-btn"
              title="Inspect staged diff (HEAD vs index)"
              @click="store.openGitDiff(entry.relativePath, true)"
            >
              Staged
            </button>
            <button
              v-if="entry.unstaged || entry.untracked"
              type="button"
              class="mini-btn"
              title="Inspect working tree diff"
              @click="store.openGitDiff(entry.relativePath, false)"
            >
              Diff
            </button>
          </div>
        </div>
      </section>

      <section class="section">
        <div class="section-title">BRANCHES ({{ store.gitBranchList.length }})</div>
        <div
          v-for="branch in store.gitBranchList"
          :key="branch.name"
          class="branch-item"
          :class="{ current: branch.isCurrent }"
        >
          <span>{{ branch.isCurrent ? '●' : '○' }} {{ branch.name }}</span>
          <span class="sha">{{ branch.headSha }}</span>
        </div>
      </section>

      <section class="section">
        <div class="section-title">WORKTREES ({{ store.gitWorktreeList.length }})</div>
        <form class="wt-form" @submit.prevent="onCreateWorktree">
          <input
            v-model="newBranchName"
            type="text"
            class="text-input"
            placeholder="feat/task-branch"
          />
          <label class="checkbox-row">
            <input v-model="createNewBranch" type="checkbox" />
            <span>Create new branch</span>
          </label>
          <button type="submit" class="action-btn" :disabled="!newBranchName.trim()">
            Add Worktree
          </button>
        </form>

        <div v-for="wt in store.gitWorktreeList" :key="wt.path" class="wt-card">
          <div class="wt-head">
            <span class="wt-branch">{{ wt.branch ?? '(detached)' }}</span>
            <span v-if="wt.isMain" class="badge">main</span>
            <span class="badge" :class="wt.isDirty ? 'warn' : 'ok'">
              {{ wt.isDirty ? 'dirty' : 'clean' }}
            </span>
          </div>
          <div class="wt-path" :title="wt.path">{{ wt.path }}</div>
          <div class="wt-actions">
            <button
              type="button"
              class="mini-btn"
              @click="store.openWorkspacePath(wt.path)"
            >
              Open
            </button>
            <button
              v-if="!wt.isMain"
              type="button"
              class="mini-btn danger"
              @click="onRemoveWorktree(wt.path)"
            >
              Remove
            </button>
          </div>
        </div>
      </section>
    </div>
  </aside>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  width: 248px;
  min-width: 180px;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  overflow: hidden;
}

.panel-header {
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

.scroll-body {
  flex: 1;
  overflow-y: auto;
}

.section {
  padding: 8px 10px;
  border-bottom: 1px solid var(--border-subtle);
}

.section-title {
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.05em;
  color: var(--text-muted);
  margin-bottom: 6px;
}

.branch-bar {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.branch-name {
  font-weight: 600;
  font-size: 12px;
}

.sha {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-muted);
}

.sync-meta {
  margin-top: 4px;
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-secondary);
}

.badge {
  font-size: 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  padding: 0 5px;
  color: var(--text-secondary);
}

.badge.ok {
  color: var(--ok);
  border-color: var(--ok);
}

.badge.warn {
  color: var(--warn);
  border-color: var(--warn);
}

.change-row {
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 3px 0;
  font-size: 11px;
}

.status-code {
  font-family: var(--font-mono);
  color: var(--warn);
  flex-shrink: 0;
}

.file-path {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-secondary);
}

.diff-actions {
  display: flex;
  gap: 3px;
}

.branch-item {
  display: flex;
  justify-content: space-between;
  padding: 2px 0;
  font-size: 11px;
  color: var(--text-secondary);
}

.branch-item.current {
  color: var(--text-primary);
  font-weight: 600;
}

.wt-form {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-bottom: 8px;
}

.text-input {
  width: 100%;
  padding: 4px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  font-size: 12px;
}

.checkbox-row {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--text-secondary);
}

.action-btn {
  padding: 4px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  font-size: 11px;
  cursor: pointer;
}

.action-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.action-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.wt-card {
  padding: 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  margin-bottom: 6px;
}

.wt-head {
  display: flex;
  align-items: center;
  gap: 5px;
}

.wt-branch {
  font-size: 11px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wt-path {
  margin-top: 3px;
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.wt-actions {
  margin-top: 5px;
  display: flex;
  gap: 5px;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  border-radius: 3px;
  padding: 1px 6px;
  font-size: 10px;
  cursor: pointer;
}

.mini-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.mini-btn.danger:hover:not(:disabled) {
  border-color: var(--danger);
  color: var(--danger);
}

.empty,
.empty-inline {
  font-size: 12px;
  color: var(--text-muted);
}

.empty {
  padding: 12px;
}
</style>
