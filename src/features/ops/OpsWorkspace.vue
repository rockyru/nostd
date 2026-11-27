<script setup lang="ts">
import { computed } from 'vue';
import { useGitHubStore } from '../../stores/github';
import { useOpsStore } from '../../stores/ops';
import { useServersStore } from '../../stores/servers';
import GitHubDashboard from '../github/GitHubDashboard.vue';
import ServerDashboard from '../servers/ServerDashboard.vue';
import ServersView from '../servers/ServersView.vue';
import GitHubConnectionView from './GitHubConnectionView.vue';
import OpsIcon from './OpsIcon.vue';
import OpsOverview from './OpsOverview.vue';
import PullRequestsView from './PullRequestsView.vue';

const ops = useOpsStore();
const github = useGitHubStore();
const servers = useServersStore();

const showServerDetail = computed(
  () => ops.module === 'servers' && servers.showDashboard && Boolean(servers.selectedServer),
);

const TITLES: Record<string, { title: string; icon: string }> = {
  overview: { title: 'Operations', icon: 'overview' },
  pulls: { title: 'Pull requests', icon: 'pulls' },
  actions: { title: 'GitHub Actions', icon: 'actions' },
  deployments: { title: 'Deployments', icon: 'deployments' },
  environments: { title: 'Environments', icon: 'environments' },
  servers: { title: 'Servers', icon: 'servers' },
  github: { title: 'GitHub connection', icon: 'github' },
};

const heading = computed(() => TITLES[ops.module] ?? TITLES.overview);

const usesGitHub = computed(() =>
  ['overview', 'pulls', 'actions', 'deployments', 'environments'].includes(ops.module),
);

const subtitle = computed(() => {
  if (ops.module === 'servers') return `${servers.profiles.length} configured`;
  if (!github.repoSlug) return 'GitHub not connected';
  return `${github.repoSlug} · ${github.authStatus?.authenticated ? 'read-only' : 'sign-in needed'}`;
});
</script>

<template>
  <div class="ops-workspace">
    <ServerDashboard v-if="showServerDetail" />
    <template v-else>
      <header class="ops-head">
        <OpsIcon :name="heading.icon" :size="16" />
        <div class="titles">
          <h2>{{ heading.title }}</h2>
          <span class="sub">{{ subtitle }}</span>
        </div>
        <button
          v-if="usesGitHub && github.loading && github.activeRequestId"
          type="button"
          class="text-btn"
          @click="github.cancelActiveRequest()"
        >
          Cancel
        </button>
        <button
          v-if="usesGitHub"
          type="button"
          class="icon-btn"
          title="Refresh"
          aria-label="Refresh"
          :disabled="github.loading || !github.repoSlug"
          @click="github.refreshAll()"
        >
          <OpsIcon name="refresh" :size="14" :class="{ spinning: github.loading }" />
        </button>
      </header>

      <div v-if="usesGitHub && github.authRequired" class="banner warn">
        GitHub sign-in required. Run <code>gh auth login</code>, then refresh.
      </div>
      <div v-else-if="usesGitHub && github.rateLimited" class="banner danger">
        GitHub API rate limit reached. See the GitHub connection for the reset time.
      </div>

      <div class="ops-body">
        <OpsOverview v-if="ops.module === 'overview'" />
        <PullRequestsView v-else-if="ops.module === 'pulls'" />
        <GitHubDashboard
          v-else-if="ops.module === 'actions' || ops.module === 'deployments' || ops.module === 'environments'"
          :section="ops.module"
        />
        <ServersView v-else-if="ops.module === 'servers'" />
        <GitHubConnectionView v-else />
      </div>
    </template>
  </div>
</template>

<style scoped>
.ops-workspace {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: 0;
  min-width: 0;
  background: var(--bg-canvas);
  color: var(--text-primary);
}

.ops-head {
  flex: none;
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: 48px;
  padding: 6px 16px 6px 20px;
  border-bottom: 1px solid var(--border-subtle);
}

.ops-head > .ops-icon {
  color: var(--text-muted);
}

.titles {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: baseline;
  gap: 10px;
}

.titles h2 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
}

.sub {
  font-size: 12px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  padding: 0;
  border: none;
  border-radius: 6px;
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

.text-btn {
  border: none;
  background: transparent;
  color: var(--status-failed);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.spinning {
  animation: ops-spin 0.9s linear infinite;
}

@keyframes ops-spin {
  to {
    transform: rotate(360deg);
  }
}

.banner {
  flex: none;
  padding: 8px 20px;
  font-size: 12px;
}

.banner.warn {
  color: var(--status-awaiting);
  background: color-mix(in srgb, var(--status-awaiting) 10%, transparent);
}

.banner.danger {
  color: var(--status-failed);
  background: color-mix(in srgb, var(--status-failed) 10%, transparent);
}

.ops-body {
  flex: 1;
  display: flex;
  min-height: 0;
  min-width: 0;
}
</style>
