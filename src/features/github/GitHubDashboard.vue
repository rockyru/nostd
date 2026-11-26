<script setup lang="ts">
import { computed } from 'vue';
import { useGitHubStore } from '../../stores/github';

const github = useGitHubStore();

const selectedRun = computed(
  () => github.runs.find((r) => r.id === github.selectedRunId) ?? null,
);

function statusBadgeClass(status: string, conclusion: string | null): string {
  if (conclusion === 'success' || status === 'open') return 'ok';
  if (conclusion === 'failure' || conclusion === 'cancelled') return 'danger';
  if (status === 'in_progress' || status === 'queued') return 'warn';
  return '';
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

    <div v-else class="actions-split">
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
  justify-content: space-between;
  padding: 12px 16px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.title-block {
  display: flex;
  align-items: center;
  gap: 8px;
}

.title-block h2 {
  margin: 0;
  font-size: 15px;
}

.header-actions {
  display: flex;
  gap: 8px;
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
  border-color: var(--accent);
  color: var(--text-primary);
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
  border-color: var(--accent);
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
  border-color: var(--accent);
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
