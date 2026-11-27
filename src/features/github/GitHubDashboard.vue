<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useGitHubStore } from '../../stores/github';
import { useServersStore } from '../../stores/servers';

const github = useGitHubStore();
const servers = useServersStore();

const dispatchWorkflowId = ref('');
const dispatchRef = ref('main');
const dispatchEnv = ref('staging');
const dispatchServerId = ref('');
const dispatchApproveProd = ref(false);

const rollbackEnv = ref('staging');
const rollbackRef = ref('');
const rollbackNotes = ref('');
const rollbackApproveProd = ref(false);

watch(
  () => github.workflows,
  (list) => {
    if (!dispatchWorkflowId.value && list.length > 0) {
      dispatchWorkflowId.value = String(list[0].id);
    }
  },
  { immediate: true },
);

const isProdDispatch = computed(() => dispatchEnv.value.trim().toLowerCase() === 'production');
const isProdRollback = computed(() => rollbackEnv.value.trim().toLowerCase() === 'production');

const selectedRun = computed(
  () => github.runs.find((r) => r.id === github.selectedRunId) ?? null,
);

function statusBadgeClass(status: string, conclusion: string | null): string {
  if (conclusion === 'success' || status === 'open' || status === 'healthy') return 'ok';
  if (conclusion === 'failure' || conclusion === 'cancelled' || status === 'failed') return 'danger';
  if (status === 'in_progress' || status === 'queued' || status === 'rolled_back') return 'warn';
  return '';
}

async function onDispatch(): Promise<void> {
  if (!dispatchWorkflowId.value || !dispatchRef.value.trim()) return;
  await github.dispatchWorkflow({
    workflowId: dispatchWorkflowId.value,
    gitRef: dispatchRef.value.trim(),
    environment: dispatchEnv.value.trim() || 'staging',
    approvedProduction: dispatchApproveProd.value,
    serverId: dispatchServerId.value || null,
  });
  dispatchApproveProd.value = false;
}

async function onRollback(): Promise<void> {
  if (!rollbackRef.value.trim()) return;
  await github.recordRollback({
    environment: rollbackEnv.value.trim() || 'staging',
    targetRef: rollbackRef.value.trim(),
    approvedProduction: rollbackApproveProd.value,
    serverId: dispatchServerId.value || null,
    notes: rollbackNotes.value.trim() || null,
  });
  rollbackApproveProd.value = false;
  rollbackNotes.value = '';
}
</script>

<template>
  <div class="gh-dashboard">
    <header class="dash-header">
      <div class="title-block">
        <h2>{{ github.repoSlug ?? 'GitHub Integration' }}</h2>
        <span class="badge">READ-ONLY</span>
        <span v-if="github.repoSummary?.private" class="badge warn">PRIVATE</span>
        <span v-if="github.repoSummary" class="mono-muted">
          default: {{ github.repoSummary.defaultBranch }}
        </span>
      </div>

      <div v-if="$slots['mode-switcher']" class="dash-header-switcher">
        <slot name="mode-switcher" />
      </div>

      <div class="header-actions">
        <button
          v-if="github.loading && github.activeRequestId"
          type="button"
          class="btn danger-btn"
          @click="github.cancelActiveRequest()"
        >
          Cancel
        </button>
        <button
          type="button"
          class="btn"
          :disabled="github.loading || !github.repoSlug"
          @click="github.refreshAll()"
        >
          {{ github.loading ? 'Refreshing...' : 'Refresh' }}
        </button>
        <button type="button" class="btn" @click="github.closeDashboard()">Close</button>
      </div>
    </header>

    <div v-if="github.authRequired" class="banner warn-banner">
      GitHub authentication required. Run <code>gh auth login</code> in your terminal and click Refresh.
    </div>
    <div v-else-if="github.rateLimited" class="banner danger-banner">
      GitHub API rate limit exceeded. Wait for reset before retrying.
    </div>
    <div v-else-if="github.error" class="banner danger-banner">
      {{ github.error }}
    </div>

    <div class="tabs-bar">
      <button
        type="button"
        class="tab-btn"
        :class="{ active: github.activeTab === 'pulls' }"
        @click="github.activeTab = 'pulls'"
      >
        Pull Requests ({{ github.pulls.length }})
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: github.activeTab === 'actions' }"
        @click="github.activeTab = 'actions'"
      >
        Actions Runs ({{ github.runs.length }})
      </button>
      <button
        type="button"
        class="tab-btn"
        :class="{ active: github.activeTab === 'deployments' }"
        @click="github.activeTab = 'deployments'"
      >
        CI/CD &amp; Deploys ({{ github.deploymentHistory.length }})
      </button>
      <span v-if="github.rateLimit?.remaining !== null && github.rateLimit" class="rate-pill">
        API remaining: {{ github.rateLimit.remaining }} / {{ github.rateLimit.limit ?? '?' }}
      </span>
    </div>

    <div v-if="github.activeTab === 'pulls'" class="tab-content">
      <div class="toolbar">
        <button
          v-for="filter in (['all', 'open', 'closed'] as const)"
          :key="filter"
          type="button"
          class="btn"
          :class="{ active: github.pullsState === filter }"
          @click="github.setPullsFilter(filter)"
        >
          {{ filter }}
        </button>
      </div>

      <div v-if="github.pulls.length === 0" class="empty">
        No pull requests loaded for this filter.
      </div>

      <div class="list">
        <div v-for="pr in github.pulls" :key="pr.number" class="item-card">
          <div class="item-top">
            <span class="mono">#{{ pr.number }}</span>
            <strong class="item-title">{{ pr.title }}</strong>
            <span class="badge" :class="statusBadgeClass(pr.state, null)">
              {{ pr.draft ? 'draft' : pr.state }}
            </span>
          </div>
          <div class="item-meta">
            <span>@{{ pr.author }}</span>
            <span class="mono">{{ pr.headRef }} -> {{ pr.baseRef }}</span>
          </div>
        </div>
      </div>

      <div v-if="github.pullsNextPage" class="pager">
        <button
          type="button"
          class="btn"
          :disabled="github.loading"
          @click="github.fetchPulls(github.pullsNextPage, true)"
        >
          Load More (Page {{ github.pullsNextPage }})
        </button>
      </div>
    </div>

    <div v-else-if="github.activeTab === 'actions'" class="actions-split">
      <div class="runs-col">
        <div v-if="github.runs.length === 0" class="empty">No workflow runs loaded.</div>
        <button
          v-for="run in github.runs"
          :key="run.id"
          type="button"
          class="run-row"
          :class="{ selected: run.id === github.selectedRunId }"
          @click="github.selectRun(run.id)"
        >
          <div class="item-top">
            <strong class="item-title">{{ run.displayTitle || run.name }}</strong>
            <span class="badge" :class="statusBadgeClass(run.status, run.conclusion)">
              {{ run.conclusion || run.status }}
            </span>
          </div>
          <div class="item-meta">
            <span>#{{ run.runNumber }}</span>
            <span>{{ run.event }}</span>
            <span class="mono">{{ run.headBranch ?? run.headSha.slice(0, 7) }}</span>
          </div>
        </button>
        <div v-if="github.runsNextPage" class="pager">
          <button
            type="button"
            class="btn"
            :disabled="github.loading"
            @click="github.fetchWorkflowRuns(github.runsNextPage, true)"
          >
            Load More (Page {{ github.runsNextPage }})
          </button>
        </div>
      </div>

      <div class="jobs-col">
        <div v-if="!selectedRun" class="empty">Select a workflow run to inspect jobs and logs.</div>
        <template v-else>
          <div class="jobs-header">
            <strong>Jobs for #{{ selectedRun.runNumber }}</strong>
            <div class="header-actions">
              <button
                type="button"
                class="btn"
                :disabled="github.loading"
                @click="github.rerunWorkflow(selectedRun.id, false)"
              >
                Rerun All
              </button>
              <button
                type="button"
                class="btn"
                :disabled="github.loading"
                @click="github.rerunWorkflow(selectedRun.id, true)"
              >
                Rerun Failed
              </button>
            </div>
          </div>
          <div class="jobs-list">
            <button
              v-for="job in github.jobs"
              :key="job.id"
              type="button"
              class="job-row"
              :class="{ selected: job.id === github.selectedJobId }"
              @click="github.loadJobLogs(job.id)"
            >
              <span>{{ job.name }}</span>
              <span class="badge" :class="statusBadgeClass(job.status, job.conclusion)">
                {{ job.conclusion || job.status }}
              </span>
            </button>
          </div>

          <div v-if="github.jobLogs" class="logs-box">
            <div class="logs-meta">
              <span>Job #{{ github.jobLogs.jobId }} logs ({{ github.jobLogs.byteLen }} bytes)</span>
              <span v-if="github.jobLogs.truncated" class="badge warn">TRUNCATED</span>
            </div>
            <pre class="logs-pre">{{ github.jobLogs.content }}</pre>
          </div>
        </template>
      </div>
    </div>

    <div v-else class="tab-content">
      <div class="cicd-grid">
        <section class="item-card">
          <strong>Environments &amp; Protection</strong>
          <div v-if="github.environments.length === 0" class="empty">
            No GitHub environments configured for this repository.
          </div>
          <div v-for="env in github.environments" :key="env.id" class="item-top">
            <span class="mono">{{ env.name }}</span>
            <span v-if="env.protectedBranches" class="badge warn">PROTECTED</span>
            <span v-if="env.hasReviewers" class="badge ok">REVIEWERS</span>
          </div>
        </section>

        <form class="item-card" @submit.prevent="onDispatch">
          <strong>Dispatch Workflow</strong>
          <div class="form-row">
            <select v-model="dispatchWorkflowId" class="text-input">
              <option v-if="github.workflows.length === 0" value="">No workflows</option>
              <option v-for="wf in github.workflows" :key="wf.id" :value="String(wf.id)">
                {{ wf.name }} ({{ wf.path }})
              </option>
            </select>
            <input v-model="dispatchRef" type="text" class="text-input" placeholder="git ref (e.g. main)" required />
            <select v-model="dispatchEnv" class="text-input">
              <option value="staging">staging</option>
              <option value="production">production</option>
            </select>
          </div>
          <select v-if="servers.profiles.length > 0" v-model="dispatchServerId" class="text-input">
            <option value="">Link server health (optional)</option>
            <option v-for="srv in servers.profiles" :key="srv.id" :value="srv.id">
              {{ srv.name }} ({{ srv.environment }})
            </option>
          </select>
          <label v-if="isProdDispatch" class="prod-gate">
            <input v-model="dispatchApproveProd" type="checkbox" />
            <span>I explicitly approve this production deployment</span>
          </label>
          <button
            type="submit"
            class="btn"
            :disabled="github.loading || !dispatchWorkflowId || (isProdDispatch && !dispatchApproveProd)"
          >
            Dispatch Workflow
          </button>
        </form>

        <form class="item-card" @submit.prevent="onRollback">
          <strong>Rollback Control</strong>
          <div class="form-row">
            <select v-model="rollbackEnv" class="text-input">
              <option value="staging">staging</option>
              <option value="production">production</option>
            </select>
            <input v-model="rollbackRef" type="text" class="text-input" placeholder="Target tag/SHA (e.g. v1.0.0)" required />
            <input v-model="rollbackNotes" type="text" class="text-input" placeholder="Reason / runbook note" />
          </div>
          <label v-if="isProdRollback" class="prod-gate">
            <input v-model="rollbackApproveProd" type="checkbox" />
            <span>I explicitly approve this production rollback</span>
          </label>
          <button
            type="submit"
            class="btn danger-btn"
            :disabled="github.loading || !rollbackRef.trim() || (isProdRollback && !rollbackApproveProd)"
          >
            Record &amp; Trigger Rollback
          </button>
        </form>
      </div>

      <div class="list">
        <strong>Deployment &amp; Rollback Audit History</strong>
        <div v-if="github.deploymentHistory.length === 0 && github.deployments.length === 0" class="empty">
          No deployment history recorded yet.
        </div>
        <div v-for="rec in github.deploymentHistory" :key="rec.id" class="item-card">
          <div class="item-top">
            <span class="mono">{{ rec.environment }}</span>
            <strong class="item-title">{{ rec.action }} -> {{ rec.gitRef }}</strong>
            <span class="badge" :class="statusBadgeClass(rec.status, null)">{{ rec.status }}</span>
            <span v-if="rec.approvedByUser" class="badge ok">PROD APPROVED</span>
          </div>
          <div class="item-meta">
            <span>{{ rec.repoSlug }}</span>
            <span v-if="rec.notes">{{ rec.notes }}</span>
            <span v-if="rec.serverId && servers.latestMetricsByServer[rec.serverId]">
              CPU {{ servers.latestMetricsByServer[rec.serverId]?.cpuPct.toFixed(1) }}%
            </span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.gh-dashboard {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--bg-canvas);
  color: var(--text-primary);
}

.dash-header {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 40px;
  padding: 6px 16px;
  box-sizing: border-box;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.dash-header-switcher {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  padding-left: 12px;
  border-left: 1px solid var(--border-subtle);
}

.title-block {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.title-block h2 {
  margin: 0;
  font-size: 15px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.header-actions {
  display: flex;
  gap: 8px;
  flex-shrink: 0;
  margin-left: auto;
}

.banner {
  margin: 10px 16px 0;
  padding: 8px 12px;
  border-radius: 6px;
  font-size: 12px;
}

.warn-banner {
  border: 1px solid var(--warn);
  color: var(--warn);
}

.danger-banner {
  border: 1px solid var(--danger);
  color: var(--danger);
}

.tabs-bar {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 16px;
  border-bottom: 1px solid var(--border-subtle);
}

.tab-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: transparent;
  color: var(--text-secondary);
  padding: 4px 10px;
  font-size: 12px;
  cursor: pointer;
}

.tab-btn.active {
  background: var(--accent-muted);
  border-color: transparent;
  color: var(--text-primary);
  font-weight: 600;
}

.rate-pill {
  margin-left: auto;
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--text-muted);
}

.tab-content {
  flex: 1;
  overflow-y: auto;
  padding: 12px 16px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.toolbar {
  display: flex;
  gap: 6px;
}

.btn {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  padding: 4px 10px;
  font-size: 12px;
  cursor: pointer;
}

.btn.active {
  background: var(--accent-muted);
  border-color: transparent;
  color: var(--text-primary);
}

.danger-btn {
  border-color: var(--danger);
  color: var(--danger);
}

.list {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.item-card,
.run-row,
.job-row {
  text-align: left;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  padding: 8px 10px;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.run-row,
.job-row {
  cursor: pointer;
}

.run-row.selected,
.job-row.selected {
  background: var(--accent-muted);
  border-color: transparent;
}

.job-row {
  flex-direction: row;
  align-items: center;
  justify-content: space-between;
}

.item-top {
  display: flex;
  align-items: center;
  gap: 8px;
}

.item-title {
  flex: 1;
  font-size: 13px;
}

.item-meta {
  display: flex;
  gap: 12px;
  font-size: 11px;
  color: var(--text-muted);
}

.actions-split {
  flex: 1;
  min-height: 0;
  display: grid;
  grid-template-columns: 340px 1fr;
}

.runs-col {
  overflow-y: auto;
  padding: 12px;
  border-right: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.jobs-col {
  overflow-y: auto;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  min-height: 0;
}

.jobs-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.cicd-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
  gap: 10px;
}

.form-row {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.text-input {
  width: 100%;
  box-sizing: border-box;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  color: var(--text-primary);
  padding: 5px 7px;
  font-size: 12px;
}

.prod-gate {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--warn);
}

.jobs-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.logs-box {
  flex: 1;
  min-height: 180px;
  display: flex;
  flex-direction: column;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  overflow: hidden;
}

.logs-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 10px;
  font-size: 11px;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
}

.logs-pre {
  margin: 0;
  padding: 10px;
  overflow: auto;
  font-family: var(--font-mono);
  font-size: 11px;
  line-height: 1.45;
  white-space: pre-wrap;
  word-break: break-word;
}

.badge {
  font-size: 10px;
  font-family: var(--font-mono);
  padding: 1px 5px;
  border-radius: 4px;
  border: 1px solid var(--border-strong);
}

.badge.ok {
  border-color: var(--ok);
  color: var(--ok);
}

.badge.warn {
  border-color: var(--warn);
  color: var(--warn);
}

.badge.danger {
  border-color: var(--danger);
  color: var(--danger);
}

.mono {
  font-family: var(--font-mono);
}

.mono-muted {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}

.pager {
  display: flex;
  justify-content: center;
  padding: 8px 0;
}

.empty {
  color: var(--text-muted);
  font-size: 12px;
  padding: 16px 0;
}
</style>
