<script setup lang="ts">
import { computed, onMounted, watch } from 'vue';
import { openGithubUrl } from '../../ipc/client';
import { useWorkspaceStore } from '../../stores/workspace';
import { useWorkspaceOpsStore } from '../../stores/workspaceOps';
import { runTone } from '../../utils/workspaceOps';

const workspace = useWorkspaceStore();
const wsOps = useWorkspaceOpsStore();

const group = computed(() => workspace.activeGroup);
/** Reloads when the workspace or its repository list changes. */
const loadKey = computed(() =>
  group.value ? `${group.value.id}:${group.value.repos.map((r) => r.workspaceId).join(',')}` : null,
);

function refresh(): void {
  const g = group.value;
  if (!g || g.repos.length === 0) return;
  void wsOps.refresh(loadKey.value ?? g.id, g.repos);
}

// Loads once per workspace; further loads only from the Refresh button (no polling).
function ensureLoaded(): void {
  const g = group.value;
  if (g && g.repos.length > 0 && wsOps.loadedKey !== loadKey.value) refresh();
}

onMounted(ensureLoaded);
watch(loadKey, ensureLoaded);

const totals = computed(() => {
  let pulls = 0;
  let failing = 0;
  for (const r of wsOps.rows) {
    pulls += r.openPulls ?? 0;
    failing += r.failingWorkflows;
  }
  return { pulls, failing };
});

function stateNote(state: string): string {
  if (state === 'no-remote') return 'No GitHub remote';
  if (state === 'auth-required') return 'GitHub sign-in required';
  if (state === 'error') return 'Could not load';
  return '';
}

function open(url: string): void {
  void openGithubUrl(url).catch(() => undefined);
}
</script>

<template>
  <section v-if="group && group.repos.length > 0" class="ws-ops" data-testid="workspace-ops">
    <header>
      <h3>Workspace · {{ group.name }}</h3>
      <span v-if="!wsOps.loading && wsOps.rows.length" class="sub">
        {{ totals.pulls }} open PRs · {{ totals.failing }} failing workflows
      </span>
      <button
        type="button"
        class="refresh"
        data-testid="workspace-ops-refresh"
        :disabled="wsOps.loading"
        @click="refresh"
      >
        {{ wsOps.loading ? 'Refreshing…' : 'Refresh' }}
      </button>
    </header>
    <div
      v-for="row in wsOps.rows"
      :key="row.workspaceId"
      class="repo"
      data-testid="workspace-ops-repo"
      :data-repo="row.name"
    >
      <div class="repo-top">
        <strong>{{ row.name }}</strong>
        <span v-if="row.slug" class="slug" :title="row.slugSource === 'binding' ? 'Saved binding' : 'From origin remote'">
          {{ row.slug }}
        </span>
        <span v-if="wsOps.loading && row.state === 'no-remote' && !row.slug" class="muted">Loading…</span>
        <span v-else-if="row.state !== 'ok'" class="note" :class="row.state" data-testid="workspace-ops-note">
          {{ stateNote(row.state) }}
        </span>
      </div>
      <div v-if="row.state === 'ok'" class="stats">
        <span data-testid="workspace-ops-pulls">{{ row.openPulls }}{{ row.pullsTruncated ? '+' : '' }} open PRs</span>
        <span data-testid="workspace-ops-issues">{{ row.openIssues ?? '—' }} open issues</span>
        <span :class="{ danger: row.failingWorkflows > 0 }">{{ row.failingWorkflows }} failing workflows</span>
      </div>
      <ul v-if="row.state === 'ok' && row.recentRuns.length" class="runs">
        <li v-for="run in row.recentRuns" :key="run.id">
          <button type="button" class="run" :class="runTone(run)" @click="open(run.htmlUrl)">
            <i aria-hidden="true" />
            <span class="run-name">{{ run.name }}</span>
            <span class="muted">{{ run.headBranch ?? '' }}</span>
            <span class="muted">{{ run.conclusion ?? run.status }}</span>
          </button>
        </li>
      </ul>
      <div v-else-if="row.state === 'ok'" class="muted">No workflow runs.</div>
      <div v-if="row.servers.length" class="servers" data-testid="workspace-ops-servers">
        <span v-for="s in row.servers" :key="s.id" class="server">{{ s.name }} · {{ s.environment }}</span>
      </div>
    </div>
  </section>
</template>

<style scoped>
.ws-ops {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

header {
  display: flex;
  align-items: center;
  gap: 10px;
}

h3 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
}

.sub,
.muted {
  font-size: 12px;
  color: var(--text-muted);
}

.refresh {
  margin-left: auto;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  color: inherit;
  font: inherit;
  font-size: 12px;
  padding: 3px 10px;
  cursor: pointer;
}

.repo {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 10px 14px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
}

.repo-top {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
}

.slug {
  font-size: 12px;
  color: var(--text-secondary);
}

.note {
  margin-left: auto;
  font-size: 11.5px;
  color: var(--text-muted);
}

.note.auth-required,
.note.error {
  color: var(--status-awaiting);
}

.stats {
  display: flex;
  gap: 14px;
  font-size: 12px;
  color: var(--text-secondary);
}

.danger {
  color: var(--status-failed);
}

.runs {
  list-style: none;
  margin: 0;
  padding: 0;
}

.run {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  border: none;
  background: transparent;
  color: inherit;
  font: inherit;
  font-size: 12px;
  text-align: left;
  padding: 2px 0;
  cursor: pointer;
}

.run i {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--status-ready);
}

.run.success i {
  background: var(--status-completed);
}

.run.failed i {
  background: var(--status-failed);
}

.run.running i {
  background: var(--status-running);
}

.servers {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.server {
  font-size: 11px;
  padding: 1px 8px;
  border-radius: 999px;
  background: var(--bg-hover);
  color: var(--text-secondary);
}
</style>
