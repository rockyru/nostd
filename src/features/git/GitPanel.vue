<script setup lang="ts">
import { computed, ref } from 'vue';
import { useWorkspaceStore } from '../../stores/workspace';
import { requestConfirm } from '../../utils/confirm';
import { changeChip, worktreeRemovalBlocker } from '../../utils/gitStatus';
import type { RepoWorktreeInfo } from '../../ipc/types';

const store = useWorkspaceStore();
const newBranchName = ref('');
const createNewBranch = ref(true);

const multiRoot = computed(() => (store.activeGroup?.repos.length ?? 0) > 1);

function repoLine(repoId: string): string {
  const st = store.repoStatuses[repoId];
  if (st === undefined) return '…';
  if (!st || !st.isRepo) return 'not a Git repository';
  const n = st.entries.length;
  return `${st.branch ?? 'detached'} · ${n ? `${n} change${n === 1 ? '' : 's'}` : 'clean'}`;
}

/** Linked worktrees of a repository (the main checkout is the repo line itself). */
function linkedWorktrees(repoId: string): RepoWorktreeInfo[] {
  return (store.repoWorktreeLists[repoId] ?? []).filter((w) => !w.isMain);
}

function worktreeLabel(wt: RepoWorktreeInfo): string {
  return wt.path.split('/').pop() || wt.path;
}

async function onRemoveRepoWorktree(repoId: string, repoName: string, wt: RepoWorktreeInfo): Promise<void> {
  if (worktreeRemovalBlocker(wt)) return;
  const ok = await requestConfirm({
    title: 'Remove agent worktree',
    message: `Remove the agent worktree "${worktreeLabel(wt)}" of ${repoName}? Its branch ${wt.branch ?? ''} is kept.`,
    confirmLabel: 'Remove',
    danger: true,
  });
  if (!ok) return;
  await store.removeRepoWorktree(repoId, wt.path);
}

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
        class="icon-btn"
        title="Refresh"
        aria-label="Refresh"
        :disabled="!store.workspace || store.gitLoading"
        @click="store.refreshGit()"
      >
        <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <path d="M20 11a8 8 0 0 0-14.6-4.5L4 8M4 4v4h4M4 13a8 8 0 0 0 14.6 4.5L20 16M20 20v-4h-4" />
        </svg>
      </button>
    </div>

    <section v-if="multiRoot && store.activeGroup" class="section repo-list" data-testid="git-repo-list">
      <div class="section-title">REPOSITORIES</div>
      <template v-for="r in store.activeGroup.repos" :key="r.workspaceId">
        <button
          type="button"
          class="repo-line"
          :class="{ focused: r.workspaceId === store.focusedRepoId }"
          :title="r.canonicalPath"
          @click="r.workspaceId !== store.focusedRepoId && store.switchRepository(r.workspaceId)"
        >
          <span class="repo-line-name">{{ r.name }}</span>
          <span
            class="repo-line-meta"
            :class="{ dirty: (store.repoStatuses[r.workspaceId]?.entries.length ?? 0) > 0 }"
          >
            {{ repoLine(r.workspaceId) }}
          </span>
        </button>
        <ul v-if="linkedWorktrees(r.workspaceId).length" class="repo-wt-list" data-testid="repo-worktree-list">
          <li
            v-for="wt in linkedWorktrees(r.workspaceId)"
            :key="wt.path"
            class="repo-wt"
            data-testid="repo-worktree"
            :title="wt.path"
          >
            <span class="repo-wt-name">{{ wt.branch ?? worktreeLabel(wt) }}</span>
            <span v-if="wt.isAgent" class="repo-wt-tag">agent</span>
            <span v-if="wt.inUse" class="repo-wt-tag busy">in use</span>
            <span class="repo-wt-tag" :class="wt.isDirty ? 'dirty' : 'clean'">
              {{ wt.isDirty ? 'dirty' : 'clean' }}
            </span>
            <button
              v-if="wt.isAgent"
              type="button"
              class="repo-wt-remove"
              data-testid="repo-worktree-remove"
              :disabled="worktreeRemovalBlocker(wt) !== null"
              :title="worktreeRemovalBlocker(wt) ?? 'Remove this agent worktree'"
              :aria-label="`Remove worktree ${worktreeLabel(wt)}`"
              @click="onRemoveRepoWorktree(r.workspaceId, r.name, wt)"
            >
              ×
            </button>
          </li>
        </ul>
      </template>
    </section>

    <div v-if="!store.workspace" class="empty">Open a workspace to inspect Git status.</div>
    <div v-else-if="store.gitSummary && !store.gitSummary.isRepo" class="empty">
      Current folder is not a Git repository.
    </div>

    <div v-else class="scroll-body">
      <section class="section">
        <div class="branch-bar">
          <span class="branch-name">{{ store.gitSummary?.branch ?? 'detached HEAD' }}</span>
        </div>
        <div class="chip-row">
          <span v-if="store.gitSummary?.dirty" class="chip warn">
            <i aria-hidden="true" />Dirty · {{ store.gitSummary.entries.length }}
          </span>
          <span v-else class="chip ok"><i aria-hidden="true" />Clean</span>
          <span v-if="store.gitSummary?.headSha" class="chip mono" title="HEAD">
            {{ store.gitSummary.headSha }}
          </span>
          <span
            v-if="store.gitSummary && store.gitSummary.ahead > 0"
            class="chip mono"
            :title="`${store.gitSummary.ahead} commit(s) ahead of upstream`"
          >
            ↑{{ store.gitSummary.ahead }}
          </span>
          <span
            v-if="store.gitSummary && store.gitSummary.behind > 0"
            class="chip mono"
            :title="`${store.gitSummary.behind} commit(s) behind upstream`"
          >
            ↓{{ store.gitSummary.behind }}
          </span>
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
          <span
            class="status-chip"
            :class="changeChip(entry).kind"
            :title="changeChip(entry).title"
          >
            {{ changeChip(entry).letter }}
          </span>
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
          <i class="branch-dot" aria-hidden="true" />
          <span class="branch-label">{{ branch.name }}</span>
          <span v-if="branch.isCurrent" class="chip accent">Current</span>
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
            <span v-if="wt.isMain" class="chip">Main</span>
            <span class="chip" :class="wt.isDirty ? 'warn' : 'ok'">
              <i aria-hidden="true" />{{ wt.isDirty ? 'Dirty' : 'Clean' }}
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
.repo-list {
  border-bottom: 1px solid var(--border-subtle);
}

.repo-line {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  border: none;
  background: transparent;
  color: var(--text-secondary);
  padding: 3px 10px;
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.repo-line:hover {
  background: var(--bg-hover);
}

.repo-line.focused {
  color: var(--text-primary);
  font-weight: 600;
}

.repo-line-name {
  flex-shrink: 0;
  max-width: 70%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.repo-line-meta {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  text-align: right;
  font-size: 10.5px;
  font-weight: 400;
  color: var(--text-muted);
}

.repo-wt-list {
  list-style: none;
  margin: 0 0 2px;
  padding: 0 10px 0 22px;
}

.repo-wt {
  display: flex;
  align-items: center;
  gap: 4px;
  font-size: 11px;
  color: var(--text-muted);
  padding: 1px 0;
}

.repo-wt-name {
  flex: 1 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-mono, monospace);
}

.repo-wt-tag {
  font-size: 10px;
  padding: 0 4px;
  border-radius: 3px;
  border: 1px solid var(--border-subtle);
}

.repo-wt-tag.dirty,
.repo-wt-tag.busy {
  color: var(--warning, #d6a64a);
}

.repo-wt-remove {
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  padding: 0 3px;
}

.repo-wt-remove:hover:not(:disabled) {
  color: var(--danger, #e06c6c);
}

.repo-wt-remove:disabled {
  opacity: 0.35;
  cursor: not-allowed;
}

.repo-line-meta.dirty {
  color: var(--warning, #d6a64a);
}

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

.chip-row {
  display: flex;
  align-items: center;
  gap: 4px;
  flex-wrap: wrap;
  margin-top: 6px;
}

/* Filled, borderless chips; colour comes from a tinted fill + matching text. */
.chip {
  --chip: var(--text-secondary);
  display: inline-flex;
  align-items: center;
  gap: 5px;
  height: 18px;
  padding: 0 7px;
  border-radius: 999px;
  background: color-mix(in srgb, var(--chip) 14%, transparent);
  color: var(--chip);
  font-size: 10.5px;
  font-weight: 500;
  line-height: 1;
  white-space: nowrap;
  flex: none;
}

.chip i {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}

.chip.ok {
  --chip: var(--status-completed);
}

.chip.warn {
  --chip: var(--status-awaiting);
}

.chip.accent {
  --chip: var(--status-running);
}

.chip.mono {
  font-family: var(--font-mono);
  font-size: 10px;
  font-weight: 400;
}

.status-chip {
  --chip: var(--status-awaiting);
  display: inline-grid;
  place-items: center;
  width: 16px;
  height: 16px;
  border-radius: 4px;
  background: color-mix(in srgb, var(--chip) 16%, transparent);
  color: var(--chip);
  font-family: var(--font-mono);
  font-size: 10px;
  font-weight: 600;
  flex: none;
}

.status-chip.added,
.status-chip.untracked {
  --chip: var(--status-completed);
}

.status-chip.deleted,
.status-chip.conflict {
  --chip: var(--status-failed);
}

.status-chip.renamed {
  --chip: var(--status-running);
}

.change-row {
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 3px 0;
  font-size: 11px;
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
  align-items: center;
  gap: 6px;
  padding: 3px 0;
  font-size: 11px;
  color: var(--text-secondary);
}

.branch-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--bg-hover);
  flex: none;
}

.branch-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.branch-item.current {
  color: var(--text-primary);
  font-weight: 600;
}

.branch-item.current .branch-dot {
  background: var(--status-running);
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
  padding: 5px 8px;
  border: none;
  border-radius: 6px;
  background: var(--accent-muted);
  color: var(--status-running);
  font: inherit;
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
}

.action-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--accent) 22%, transparent);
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
  height: 18px;
  padding: 0 7px;
  border: none;
  border-radius: 999px;
  background: color-mix(in srgb, var(--text-secondary) 12%, transparent);
  color: var(--text-secondary);
  font: inherit;
  font-size: 10.5px;
  font-weight: 500;
  cursor: pointer;
}

.mini-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--text-secondary) 22%, transparent);
  color: var(--text-primary);
}

.mini-btn.danger {
  background: color-mix(in srgb, var(--status-failed) 12%, transparent);
  color: var(--status-failed);
}

.mini-btn.danger:hover:not(:disabled) {
  background: color-mix(in srgb, var(--status-failed) 22%, transparent);
  color: var(--status-failed);
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.icon-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.icon-btn:disabled {
  opacity: 0.45;
  cursor: default;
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
