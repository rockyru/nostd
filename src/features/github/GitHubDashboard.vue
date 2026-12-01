<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { AgentProviderId, DiagnosticAttachment } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useGitHubStore } from '../../stores/github';
import { useOpsStore } from '../../stores/ops';
import { useServersStore } from '../../stores/servers';
import { useWorkspaceStore } from '../../stores/workspace';
import AgentLaunchButton from '../ops/AgentLaunchButton.vue';
import DiagnosePreviewDialog from './DiagnosePreviewDialog.vue';

const props = defineProps<{
  section: 'actions' | 'deployments' | 'environments';
}>();

const github = useGitHubStore();
const servers = useServersStore();
const ops = useOpsStore();
const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const diagnoseBusy = ref(false);

/** Runs, optionally narrowed to one branch (from a PR's "Inspect workflow checks"). */
const visibleRuns = computed(() =>
  ops.runsBranchFilter
    ? github.runs.filter((r) => r.headBranch === ops.runsBranchFilter)
    : github.runs,
);

const selectedJob = computed(
  () => github.jobs.find((j) => j.id === github.selectedJobId) ?? null,
);

/** Sanitized job log awaiting the user's consent in the preview dialog. */
const diagnosePreview = ref<{
  provider: AgentProviderId;
  title: string;
  attachment: DiagnosticAttachment;
  question: string;
} | null>(null);

/** CI failure → redact + excerpt the job log and show it for consent. Nothing is sent yet. */
async function onDiagnose(provider: AgentProviderId): Promise<void> {
  const logs = github.jobLogs;
  const run = selectedRun.value;
  if (!logs || !run) return;
  diagnoseBusy.value = true;
  try {
    const jobName = selectedJob.value?.name ?? `job ${logs.jobId}`;
    const title = `Diagnose CI: ${jobName}`.slice(0, 120);
    const attachment = await agents.prepareDiagnosticAttachment(title, 'job_logs', logs.content);
    if (!attachment) return;
    diagnosePreview.value = {
      provider,
      title,
      attachment,
      question: `The GitHub Actions job "${jobName}" in run #${run.runNumber} (${run.name}, branch ${run.headBranch ?? run.headSha.slice(0, 7)}) ${run.conclusion ?? run.status}. Find the root cause in this workspace and propose a fix as a diff. Do not push or rerun workflows.`,
    };
  } finally {
    diagnoseBusy.value = false;
  }
}

async function onDiagnoseSend(question: string): Promise<void> {
  const p = diagnosePreview.value;
  if (!p) return;
  diagnoseBusy.value = true;
  try {
    const summary = await agents.startDiagnosisSession(p.provider, p.title, p.attachment, question);
    if (summary) {
      diagnosePreview.value = null;
      workspace.setMode('agents');
    }
  } finally {
    diagnoseBusy.value = false;
  }
}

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
    <div v-if="github.authRequired" class="banner warn-banner">
      GitHub authentication required. Run <code>gh auth login</code> in your terminal and click Refresh.
    </div>
    <div v-else-if="github.rateLimited" class="banner danger-banner">
      GitHub API rate limit exceeded. Wait for reset before retrying.
    </div>
    <div v-else-if="github.error" class="banner danger-banner">
      {{ github.error }}
    </div>

    <div v-if="!github.repoSlug" class="empty pad">
      No GitHub repository connected. Open <strong>GitHub</strong> under Connections to bind one.
    </div>

    <div v-else-if="props.section === 'actions'" class="actions-split">
      <div class="runs-col">
        <div v-if="ops.runsBranchFilter" class="filter-chip">
          <span>Branch <span class="mono">{{ ops.runsBranchFilter }}</span></span>
          <button type="button" aria-label="Clear branch filter" @click="ops.runsBranchFilter = null">×</button>
        </div>
        <div v-if="visibleRuns.length === 0" class="empty">
          {{ ops.runsBranchFilter ? 'No loaded runs for this branch.' : 'No workflow runs loaded.' }}
        </div>
        <button
          v-for="run in visibleRuns"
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
            <div
              v-if="selectedJob && ['failure', 'timed_out', 'cancelled'].includes(selectedJob.conclusion ?? '')"
              class="diagnose"
            >
              <AgentLaunchButton
                label="Diagnose with agent"
                variant="subtle"
                :busy="diagnoseBusy"
                @launch="onDiagnose"
              />
              <span class="muted">You'll review the redacted log before anything is sent.</span>
            </div>
            <DiagnosePreviewDialog
              v-if="diagnosePreview"
              :provider="diagnosePreview.provider"
              :attachment="diagnosePreview.attachment"
              :question="diagnosePreview.question"
              :busy="diagnoseBusy"
              @send="onDiagnoseSend"
              @cancel="diagnosePreview = null"
            />
            <p v-if="diagnosePreview && agents.error" class="muted">{{ agents.error }}</p>
          </div>
        </template>
      </div>
    </div>

    <div v-else-if="props.section === 'environments'" class="tab-content">
      <div v-if="github.environments.length === 0" class="empty">
        No GitHub environments configured for this repository.
      </div>
      <ul v-else class="flat-rows">
        <li v-for="env in github.environments" :key="env.id">
          <span class="mono">{{ env.name }}</span>
          <span v-if="env.protectedBranches" class="badge warn">Protected branches</span>
          <span v-if="env.hasReviewers" class="badge ok">Required reviewers</span>
        </li>
      </ul>
    </div>

    <div v-else class="tab-content">
      <div class="cicd-grid">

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
  border: 1px solid var(--danger-surface-border);
  background: var(--danger-surface);
  color: var(--on-danger-surface);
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

.empty.pad {
  padding: 16px 20px;
}

.muted {
  font-size: 11px;
  color: var(--text-muted);
}

.filter-chip {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 4px 8px;
  border-radius: 6px;
  background: var(--accent-muted);
  font-size: 11.5px;
}

.filter-chip button {
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font-size: 14px;
  cursor: pointer;
}

.diagnose {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 8px;
  border-top: 1px solid var(--border-subtle);
}

.diagnose > :first-child {
  width: 200px;
  flex: none;
}

.flat-rows {
  list-style: none;
  margin: 0;
  padding: 0;
}

.flat-rows li {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 4px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 12.5px;
}
</style>
