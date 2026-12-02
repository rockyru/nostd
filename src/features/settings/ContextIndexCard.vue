<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue';
import type { UnlistenFn } from '@tauri-apps/api/event';
import {
  contextIndexCancel,
  contextIndexClear,
  contextIndexEnable,
  contextIndexStart,
  contextIndexStatus,
  formatIpcError,
  memoryDeleteAll,
  memoryExport,
  onContextIndexProgress,
} from '../../ipc/client';
import { memoryExportFileName } from '../../utils/memory';
import type { ContextRepoIndexStatus } from '../../ipc/types';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  applyContextProgress,
  contextIndexBusy,
  formatContextCounts,
  formatContextIndexState,
  isTerminalContextPhase,
  mcpServeCommand,
} from '../../utils/contextIndex';

// SC-15: read-only MCP server command line (nothing is configured here).
const mcpCommand = computed(() =>
  store.activeGroup ? mcpServeCommand(store.activeGroup.id, repos.value) : null,
);
const mcpNotice = ref<string | null>(null);

async function copyMcpCommand(): Promise<void> {
  const cmd = mcpCommand.value;
  if (!cmd) return;
  try {
    if (typeof navigator === 'undefined' || !navigator.clipboard?.writeText) {
      throw new Error('unavailable');
    }
    await navigator.clipboard.writeText(cmd);
    mcpNotice.value = 'Command copied.';
  } catch {
    mcpNotice.value = 'Clipboard unavailable; select the command and copy it.';
  }
}

const store = useWorkspaceStore();
const repos = ref<ContextRepoIndexStatus[]>([]);
const storageWarning = ref<string | null>(null);
const error = ref<string | null>(null);
const loading = ref(false);
const lastSeq = new Map<string, number>();
let unlisten: UnlistenFn | null = null;

async function refresh(): Promise<void> {
  const group = store.activeGroup;
  if (!group) {
    repos.value = [];
    return;
  }
  loading.value = true;
  error.value = null;
  try {
    const status = await contextIndexStatus(group.id);
    if (store.activeGroup?.id !== group.id) return;
    repos.value = status.repos;
    storageWarning.value = status.storageWarning;
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    loading.value = false;
  }
}

async function run(action: () => Promise<unknown>): Promise<void> {
  error.value = null;
  try {
    await action();
  } catch (err) {
    error.value = formatIpcError(err);
  }
  await refresh();
}

function groupId(): string | null {
  return store.activeGroup?.id ?? null;
}

function toggle(repo: ContextRepoIndexStatus): void {
  const gid = groupId();
  if (gid) void run(() => contextIndexEnable(gid, repo.repoId, !repo.enabled));
}

function startIndex(repo: ContextRepoIndexStatus): void {
  const gid = groupId();
  // A repository that already has rows is rebuilt (every file re-read).
  if (gid) void run(() => contextIndexStart(gid, [repo.repoId], repo.fileCount > 0));
}

function cancel(repo: ContextRepoIndexStatus): void {
  const op = repo.opId;
  if (op) void run(() => contextIndexCancel(op));
}

function clear(repo: ContextRepoIndexStatus): void {
  const gid = groupId();
  if (gid) void run(() => contextIndexClear(gid, repo.repoId));
}

// SC-14: engineering memory export / delete (context.db).
const memoryNotice = ref<string | null>(null);
const confirmDeleteMemory = ref(false);

async function exportMemory(): Promise<void> {
  const group = store.activeGroup;
  if (!group) return;
  error.value = null;
  try {
    const json = await memoryExport(group.id);
    const url = URL.createObjectURL(new Blob([json], { type: 'application/json' }));
    const a = document.createElement('a');
    a.href = url;
    a.download = memoryExportFileName(group.name, Date.now());
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    memoryNotice.value = 'Memory exported (repository-relative paths only).';
  } catch (err) {
    error.value = formatIpcError(err);
  }
}

async function deleteAllMemory(): Promise<void> {
  const gid = groupId();
  if (!gid) return;
  error.value = null;
  try {
    const n = await memoryDeleteAll(gid);
    memoryNotice.value = `Deleted ${n} memory record${n === 1 ? '' : 's'}.`;
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    confirmDeleteMemory.value = false;
  }
}

let unmounted = false;

onMounted(async () => {
  void refresh();
  try {
    const fn = await onContextIndexProgress((ev) => {
      if (unmounted || ev.workspaceId !== store.activeGroup?.id) return;
      repos.value = repos.value.map((r) => applyContextProgress(r, ev, lastSeq));
      if (isTerminalContextPhase(ev.phase)) void refresh();
    });
    // Unmounted while `listen` was pending: release it right away.
    if (unmounted) fn();
    else unlisten = fn;
  } catch {
    // Without events the status still refreshes after each action.
  }
});

onUnmounted(() => {
  unmounted = true;
  unlisten?.();
  unlisten = null;
});

watch(
  () => [store.activeGroup?.id, store.activeGroup?.repos.length],
  () => {
    void refresh();
  },
);
</script>

<template>
  <section class="section" aria-labelledby="context-index-title">
    <div class="header-row">
      <div id="context-index-title" class="section-title">Context index</div>
      <button
        type="button"
        class="mini-btn"
        :disabled="loading || !store.activeGroup"
        @click="refresh"
      >
        Refresh
      </button>
    </div>
    <p class="muted">
      Opt-in per repository. A local full-text index in app data; secrets, ignored and
      binary files are never indexed.
    </p>

    <div v-if="storageWarning" class="warn-line" role="status">{{ storageWarning }}</div>
    <div v-if="error" class="err-line" role="alert">{{ error }}</div>

    <div v-if="!store.activeGroup" class="muted">Open a workspace to manage its index.</div>
    <div v-else-if="repos.length === 0 && !loading" class="muted">
      This workspace has no repositories.
    </div>

    <div v-for="repo in repos" :key="repo.repoId" class="repo-row">
      <div class="repo-top">
        <label class="toggle">
          <input
            type="checkbox"
            :checked="repo.enabled"
            :aria-label="`Enable context index for ${repo.name}`"
            @change="toggle(repo)"
          />
          <span class="repo-name" :title="repo.name">{{ repo.name }}</span>
        </label>
        <span class="state" :class="repo.status" aria-live="polite">
          {{ formatContextIndexState(repo) }}
        </span>
      </div>
      <div class="repo-meta">{{ formatContextCounts(repo) }}</div>
      <div v-if="repo.message" class="repo-msg" :class="{ err: repo.status === 'failed' }">
        {{ repo.message }}
      </div>
      <div class="repo-actions">
        <button
          v-if="!contextIndexBusy(repo)"
          type="button"
          class="mini-btn"
          :disabled="!repo.enabled"
          :aria-label="`${repo.fileCount > 0 ? 'Rebuild' : 'Index'} ${repo.name}`"
          @click="startIndex(repo)"
        >
          {{ repo.fileCount > 0 ? 'Rebuild' : 'Index' }}
        </button>
        <button
          v-else
          type="button"
          class="mini-btn"
          :disabled="!repo.opId"
          :aria-label="`Cancel indexing ${repo.name}`"
          @click="cancel(repo)"
        >
          Cancel
        </button>
        <button
          type="button"
          class="mini-btn danger"
          :disabled="contextIndexBusy(repo) || (repo.fileCount === 0 && repo.status === 'not_indexed')"
          :aria-label="`Clear context index of ${repo.name}`"
          @click="clear(repo)"
        >
          Clear
        </button>
      </div>
    </div>

    <div v-if="store.activeGroup" class="repo-row" data-testid="memory-settings">
      <div class="repo-top">
        <span class="repo-name">Engineering memory</span>
      </div>
      <div class="repo-meta">Approved decisions, conventions, facts and checkpoints of this workspace.</div>
      <div class="repo-actions">
        <button type="button" class="mini-btn" data-testid="memory-export" @click="exportMemory">Export memory</button>
        <button
          v-if="!confirmDeleteMemory"
          type="button"
          class="mini-btn danger"
          data-testid="memory-delete-all"
          @click="confirmDeleteMemory = true"
        >
          Delete all memory
        </button>
        <template v-else>
          <button
            type="button"
            class="mini-btn danger"
            data-testid="memory-delete-all-confirm"
            @click="deleteAllMemory"
          >
            Delete all
          </button>
          <button type="button" class="mini-btn" @click="confirmDeleteMemory = false">Cancel</button>
        </template>
      </div>
      <div v-if="memoryNotice" class="repo-msg" role="status">{{ memoryNotice }}</div>
    </div>

    <div v-if="store.activeGroup" class="repo-row" data-testid="mcp-server-panel">
      <div class="repo-top">
        <span class="repo-name">MCP server</span>
        <span class="state">read-only, stdio</span>
      </div>
      <div class="repo-meta">
        Agents that support MCP can read this index through the separate
        <code>nostd-context</code> binary. nostd does not change provider settings; see
        docs/context/mcp.md.
      </div>
      <template v-if="mcpCommand">
        <code class="cmd" data-testid="mcp-command" tabindex="0" aria-label="MCP server command line">{{ mcpCommand }}</code>
        <div class="repo-actions">
          <button
            type="button"
            class="mini-btn"
            data-testid="mcp-copy"
            aria-label="Copy MCP server command line"
            @click="copyMcpCommand"
          >
            Copy
          </button>
        </div>
      </template>
      <div v-else class="repo-meta">Enable and index a repository to get a command line.</div>
      <div v-if="mcpNotice" class="repo-msg" role="status">{{ mcpNotice }}</div>
    </div>
  </section>
</template>

<style scoped>
.section {
  padding: 10px;
  border-bottom: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.header-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.section-title {
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.05em;
  color: var(--text-muted);
}

.muted {
  margin: 0;
  font-size: 11px;
  color: var(--text-muted);
}

.repo-row {
  padding: 6px 2px;
  border-top: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.repo-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  min-width: 0;
}

.toggle {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  font-size: 12px;
  color: var(--text-primary);
}

.repo-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.state {
  flex-shrink: 0;
  font-size: 10px;
  color: var(--text-secondary);
}

.state.failed {
  color: var(--danger);
}

.state.stale,
.state.canceled {
  color: var(--warn);
}

.repo-meta {
  font-size: 10px;
  font-family: var(--font-mono);
  color: var(--text-muted);
}

.repo-msg {
  font-size: 10px;
  color: var(--text-secondary);
  overflow-wrap: anywhere;
}

.repo-msg.err,
.err-line {
  font-size: 11px;
  color: var(--danger);
}

.warn-line {
  font-size: 11px;
  color: var(--warn);
}

.cmd {
  display: block;
  padding: 4px 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  background: var(--bg-base, var(--bg-surface));
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-primary);
  overflow-wrap: anywhere;
  user-select: all;
}

.cmd:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}

.repo-actions {
  display: flex;
  gap: 5px;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  border-radius: 3px;
  padding: 1px 6px;
  font-size: 10px;
  cursor: pointer;
}

.mini-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.mini-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.mini-btn.danger:hover:not(:disabled) {
  border-color: var(--danger);
  color: var(--danger);
}
</style>
