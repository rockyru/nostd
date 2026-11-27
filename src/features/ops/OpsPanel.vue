<script setup lang="ts">
import { computed, onMounted } from 'vue';
import { useGitHubStore } from '../../stores/github';
import { useOpsStore, type OpsModule } from '../../stores/ops';
import { useServersStore } from '../../stores/servers';
import { useWorkspaceStore } from '../../stores/workspace';
import { pullState, serverHealth } from '../../utils/ops';
import OpsIcon from './OpsIcon.vue';

const ops = useOpsStore();
const github = useGitHubStore();
const servers = useServersStore();
const workspace = useWorkspaceStore();

onMounted(() => {
  const authPromise = !github.authStatus ? github.refreshAuthStatus() : Promise.resolve();
  if (workspace.workspaceId && !github.binding) {
    void Promise.all([authPromise, github.loadWorkspaceBinding()]).then(() => {
      if (github.repoSlug && github.pulls.length === 0) void github.refreshAll();
    });
  } else if (github.repoSlug && github.pulls.length === 0) {
    void authPromise.then(() => {
      if (github.repoSlug && github.pulls.length === 0 && !github.loading) {
        void github.refreshAll();
      }
    });
  }
});

const openPullCount = computed(
  () => github.pulls.filter((pr) => pullState(pr) === 'open' || pullState(pr) === 'draft').length,
);
const runningRunCount = computed(
  () => github.runs.filter((r) => r.status !== 'completed').length,
);

const workspaceItems = computed<
  Array<{ id: OpsModule; label: string; icon: string; count?: number | null }>
>(() => [
  { id: 'overview', label: 'Overview', icon: 'overview' },
  { id: 'pulls', label: 'Pull requests', icon: 'pulls', count: openPullCount.value || null },
  { id: 'actions', label: 'GitHub Actions', icon: 'actions', count: runningRunCount.value || null },
  { id: 'deployments', label: 'Deployments', icon: 'deployments' },
  { id: 'environments', label: 'Environments', icon: 'environments' },
]);

const githubConnection = computed<'ok' | 'warn'>(() =>
  github.authStatus?.authenticated && github.repoSlug ? 'ok' : 'warn',
);

function isActive(id: OpsModule): boolean {
  return ops.module === id && !(id === 'servers' && servers.selectedServerId && servers.showDashboard);
}

function openModule(id: OpsModule): void {
  if (id === 'servers') servers.closeDashboard();
  ops.openModule(id);
}

function openServer(id: string): void {
  ops.openModule('servers');
  void servers.inspectServer(id);
}

function addServer(): void {
  servers.closeDashboard();
  ops.serverFormOpen = true;
  ops.openModule('servers');
}
</script>

<template>
  <aside class="panel" aria-label="Operations navigation">
    <div class="panel-header">
      <span>OPERATIONS</span>
      <button
        type="button"
        class="icon-btn"
        title="Refresh GitHub data"
        aria-label="Refresh GitHub data"
        :disabled="github.loading || !github.repoSlug"
        @click="github.refreshAll()"
      >
        <OpsIcon name="refresh" :size="13" :class="{ spinning: github.loading }" />
      </button>
    </div>

    <nav class="scroll-body">
      <div class="section-label">WORKSPACE OPERATIONS</div>
      <button
        v-for="item in workspaceItems"
        :key="item.id"
        type="button"
        class="nav-row"
        :class="{ active: isActive(item.id) }"
        :aria-current="isActive(item.id) ? 'page' : undefined"
        @click="openModule(item.id)"
      >
        <OpsIcon :name="item.icon" />
        <span class="nav-label">{{ item.label }}</span>
        <span v-if="item.count" class="nav-count">{{ item.count }}</span>
      </button>

      <div class="divider" />
      <div class="section-label">INFRASTRUCTURE</div>
      <button
        type="button"
        class="nav-row"
        :class="{ active: isActive('servers') }"
        @click="openModule('servers')"
      >
        <OpsIcon name="servers" />
        <span class="nav-label">Servers</span>
        <span v-if="servers.profiles.length" class="nav-count">{{ servers.profiles.length }}</span>
      </button>
      <button
        v-for="srv in servers.profiles"
        :key="srv.id"
        type="button"
        class="nav-row sub"
        :class="{ active: ops.module === 'servers' && servers.showDashboard && servers.selectedServerId === srv.id }"
        :title="`${srv.username}@${srv.host}:${srv.port}`"
        @click="openServer(srv.id)"
      >
        <span
          class="health-dot"
          :class="serverHealth(servers.latestMetricsByServer[srv.id], servers.isMetricsStale(servers.latestMetricsByServer[srv.id]))"
          aria-hidden="true"
        />
        <span class="nav-label">{{ srv.name }}</span>
        <span class="env-tag" :class="srv.environment">{{ srv.environment.slice(0, 4) }}</span>
      </button>
      <button type="button" class="nav-row add" @click="addServer">
        <OpsIcon name="plus" :size="12" />
        <span class="nav-label">Add server</span>
      </button>

      <div class="divider" />
      <div class="section-label">CONNECTIONS</div>
      <button
        type="button"
        class="nav-row"
        :class="{ active: isActive('github') }"
        :title="github.repoSlug ?? 'No repository bound'"
        @click="openModule('github')"
      >
        <OpsIcon name="github" />
        <span class="nav-label">GitHub</span>
        <span
          class="health-dot"
          :class="githubConnection === 'ok' ? 'online' : 'stale'"
          :aria-label="githubConnection === 'ok' ? 'Connected' : 'Needs attention'"
          role="img"
        />
      </button>
    </nav>
  </aside>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: var(--bg-sidebar);
  overflow: hidden;
}

.panel-header {
  height: 32px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 8px 0 12px;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.06em;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
  flex: none;
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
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
  opacity: 0.5;
  cursor: default;
}

.spinning {
  animation: ops-spin 0.9s linear infinite;
}

@keyframes ops-spin {
  to {
    transform: rotate(360deg);
  }
}

.scroll-body {
  flex: 1;
  overflow-y: auto;
  padding: 8px 6px 12px;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.section-label {
  padding: 6px 8px 4px;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.06em;
  color: var(--text-muted);
}

.nav-row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 28px;
  padding: 4px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
}

.nav-row:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.nav-row.active {
  background: var(--accent-muted);
  color: var(--text-primary);
}

.nav-row.active > .ops-icon {
  color: var(--accent);
}

.nav-row.sub {
  padding-left: 30px;
  min-height: 24px;
  font-size: 12px;
}

.nav-row.add {
  color: var(--text-muted);
  font-size: 12px;
}

.nav-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.nav-count {
  font-size: 11px;
  font-variant-numeric: tabular-nums;
  color: var(--text-muted);
}

.nav-row.active .nav-count {
  color: var(--text-secondary);
}

.health-dot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--status-ready);
}

.health-dot.online {
  background: var(--status-completed);
}

.health-dot.stale {
  background: var(--status-awaiting);
}

.env-tag {
  font-size: 10px;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.env-tag.production {
  color: var(--status-failed);
}

.divider {
  height: 1px;
  margin: 8px 6px;
  background: var(--border-subtle);
}
</style>
