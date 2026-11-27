<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import { useGitHubStore } from '../../stores/github';
import { useOpsStore } from '../../stores/ops';
import { useServersStore } from '../../stores/servers';
import { ciHealth, memoryPct, pullState, serverHealth } from '../../utils/ops';
import { usageTone } from '../../utils/turnTelemetry';
import OpsIcon from './OpsIcon.vue';
import WorkspaceOpsOverview from './WorkspaceOpsOverview.vue';
import WorkspaceReleases from './WorkspaceReleases.vue';

const github = useGitHubStore();
const servers = useServersStore();
const agents = useAgentsStore();
const ops = useOpsStore();

const now = ref(Date.now());
let timer: ReturnType<typeof setInterval> | null = null;
onMounted(() => {
  timer = setInterval(() => (now.value = Date.now()), 30_000);
});
onBeforeUnmount(() => {
  if (timer) clearInterval(timer);
});

const serverRows = computed(() =>
  servers.profiles.map((p) => {
    const snap = servers.latestMetricsByServer[p.id];
    const health = serverHealth(snap, servers.isMetricsStale(snap));
    return {
      profile: p,
      health,
      cpu: snap ? Math.round(snap.cpuPct) : null,
      mem: snap ? memoryPct(snap) : null,
    };
  }),
);

const onlineServers = computed(() => serverRows.value.filter((r) => r.health === 'online').length);

const activeAgents = computed(() => agents.sessions.filter((s) => s.state !== 'closed'));
const executingAgents = computed(
  () =>
    activeAgents.value.filter(
      (s) =>
        s.state === 'running' ||
        s.state === 'awaiting-approval' ||
        (s.id === agents.activeSessionId && agents.loading),
    ).length,
);

const openPulls = computed(() =>
  github.pulls.filter((pr) => ['open', 'draft'].includes(pullState(pr))),
);
const draftPulls = computed(() => openPulls.value.filter((pr) => pr.draft).length);

const ci = computed(() => ciHealth(github.runs, now.value));

function healthLabel(h: string): string {
  if (h === 'online') return 'Online';
  if (h === 'stale') return 'Stale';
  return 'Not polled';
}
</script>

<template>
  <div class="overview">
    <div class="tiles">
      <button type="button" class="tile" @click="ops.openModule('servers')">
        <div class="tile-head">
          <span>Servers reporting</span>
          <OpsIcon name="servers" />
        </div>
        <div class="tile-value">{{ onlineServers }}/{{ servers.profiles.length }}</div>
        <div class="tile-sub" :class="{ warn: onlineServers < servers.profiles.length }">
          {{
            servers.profiles.length === 0
              ? 'No servers added'
              : onlineServers === servers.profiles.length
                ? 'All reporting fresh metrics'
                : `${servers.profiles.length - onlineServers} stale or not polled`
          }}
        </div>
      </button>

      <div class="tile">
        <div class="tile-head">
          <span>Active agents</span>
          <OpsIcon name="bot" />
        </div>
        <div class="tile-value">{{ activeAgents.length }}</div>
        <div class="tile-sub">
          {{ executingAgents > 0 ? `${executingAgents} executing` : 'None executing' }}
        </div>
      </div>

      <button type="button" class="tile" @click="ops.openModule('pulls')">
        <div class="tile-head">
          <span>Open pull requests</span>
          <OpsIcon name="pulls" />
        </div>
        <div class="tile-value">{{ github.repoSlug ? openPulls.length : '—' }}</div>
        <div class="tile-sub">
          {{
            !github.repoSlug
              ? 'GitHub not connected'
              : draftPulls > 0
                ? `${draftPulls} draft`
                : 'In loaded results'
          }}
        </div>
      </button>

      <button type="button" class="tile" @click="ops.openModule('actions')">
        <div class="tile-head">
          <span>CI health</span>
          <OpsIcon name="actions" />
        </div>
        <div class="tile-value">{{ ci.pct === null ? '—' : `${ci.pct}%` }}</div>
        <div class="tile-sub" :class="{ danger: ci.failed > 0 }">
          {{
            ci.pct === null
              ? 'No completed runs in 24h'
              : ci.failed > 0
                ? `${ci.failed} failed of ${ci.completed} · last 24h`
                : `${ci.completed} passed · last 24h`
          }}
        </div>
      </button>
    </div>

    <WorkspaceOpsOverview />
    <WorkspaceReleases />

    <section class="infra">
      <h3>Connected infrastructure</h3>
      <div v-if="serverRows.length === 0" class="empty">
        No servers yet.
        <button type="button" class="link-btn" @click="ops.serverFormOpen = true; ops.openModule('servers')">
          Add a server
        </button>
      </div>
      <button
        v-for="row in serverRows"
        :key="row.profile.id"
        type="button"
        class="infra-row"
        @click="ops.openModule('servers'); servers.inspectServer(row.profile.id)"
      >
        <div class="infra-top">
          <OpsIcon name="servers" />
          <strong>{{ row.profile.name }}</strong>
          <span class="env">{{ row.profile.environment }}</span>
          <span class="health" :class="row.health"><i aria-hidden="true" />{{ healthLabel(row.health) }}</span>
        </div>
        <div v-if="row.cpu !== null && row.mem !== null" class="meters">
          <div class="meter">
            <div class="meter-head"><span>CPU</span><span>{{ row.cpu }}%</span></div>
            <div class="bar"><div class="fill" :class="usageTone(row.cpu)" :style="{ width: `${Math.min(100, row.cpu)}%` }" /></div>
          </div>
          <div class="meter">
            <div class="meter-head"><span>Memory</span><span>{{ row.mem }}%</span></div>
            <div class="bar"><div class="fill" :class="usageTone(row.mem)" :style="{ width: `${row.mem}%` }" /></div>
          </div>
        </div>
        <div v-else class="muted">Open the server to start polling metrics.</div>
      </button>
    </section>
  </div>
</template>

<style scoped>
.overview {
  flex: 1;
  overflow-y: auto;
  padding: 16px 20px 24px;
  display: flex;
  flex-direction: column;
  gap: 20px;
}

.tiles {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
  gap: 10px;
}

.tile {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 12px 14px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
  color: inherit;
  font: inherit;
  text-align: left;
}

button.tile {
  cursor: pointer;
}

button.tile:hover {
  border-color: var(--border-strong);
}

.tile-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 12px;
  color: var(--text-secondary);
}

.tile-head .ops-icon {
  color: var(--text-muted);
}

.tile-value {
  font-size: 24px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.tile-sub {
  font-size: 11.5px;
  color: var(--status-running);
}

.tile-sub.warn {
  color: var(--status-awaiting);
}

.tile-sub.danger {
  color: var(--status-failed);
}

.infra h3 {
  margin: 0 0 8px;
  font-size: 14px;
  font-weight: 600;
}

.infra {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.infra-row {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px 14px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}

.infra-row:hover {
  border-color: var(--border-strong);
}

.infra-top {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 13px;
}

.infra-top .ops-icon {
  color: var(--text-muted);
}

.env {
  font-size: 11px;
  color: var(--text-muted);
  text-transform: capitalize;
}

.health {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11.5px;
  color: var(--text-muted);
}

.health i {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--status-ready);
}

.health.online {
  color: var(--status-completed);
}

.health.online i {
  background: var(--status-completed);
}

.health.stale {
  color: var(--status-awaiting);
}

.health.stale i {
  background: var(--status-awaiting);
}

.meters {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 16px;
}

.meter-head {
  display: flex;
  justify-content: space-between;
  margin-bottom: 5px;
  font-size: 12px;
  color: var(--text-secondary);
  font-variant-numeric: tabular-nums;
}

.bar {
  height: 4px;
  border-radius: 999px;
  background: var(--bg-hover);
  overflow: hidden;
}

.fill {
  height: 100%;
  border-radius: 999px;
  background: var(--status-running);
}

.fill.warn {
  background: var(--status-awaiting);
}

.fill.danger {
  background: var(--status-failed);
}

.empty,
.muted {
  font-size: 12px;
  color: var(--text-muted);
}

.link-btn {
  border: none;
  background: transparent;
  color: var(--accent);
  font: inherit;
  cursor: pointer;
  padding: 0;
}
</style>
