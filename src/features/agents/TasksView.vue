<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import type { TaskRun, TaskState } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useTasksStore } from '../../stores/tasks';
import { driftGet, formatIpcError, getPlan, getTaskGates, getTaskStages, listSpecs } from '../../ipc/client';
import type { DriftItem, DriftRemediation, SpecSummary, StageRun, TaskGates, WorkflowMode } from '../../ipc/types';
import DriftBanner from './DriftBanner.vue';
import {
  STAGE_LABEL,
  STAGE_STATE_LABEL,
  WORKFLOW_MODES,
  WORKFLOW_MODE_HINT,
  WORKFLOW_MODE_LABEL,
  gateIcon,
  gateStatusText,
  gatesSummary,
  isWorkflowMode,
  sortedStages,
} from '../../utils/workflow';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  TASK_RUN_STATE_LABEL,
  TASK_STATE_LABEL,
  canStartRun,
  isActiveRunState,
  sessionsInRepo,
  taskRepoNames,
  taskStateTone,
  transitionActionLabel,
} from '../../utils/tasks';
import { providerShortLabel } from './providerInstall';
import TaskContextSection from './TaskContextSection.vue';
import TaskMemorySection from './TaskMemorySection.vue';
import TaskOrchestrationSection from './TaskOrchestrationSection.vue';

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const store = useTasksStore();
const emit = defineEmits<{ openSpec: [specId: string, tab: 'overview' | 'evidence'] }>();

const repos = computed(() => workspace.activeGroup?.repos ?? []);
const detail = computed(() => store.detail);

onMounted(() => void store.load());
watch(
  () => workspace.activeGroupId,
  () => {
    composing.value = false;
    editingDeps.value = false;
    void store.load();
  },
);

// New task form.
const composing = ref(false);
const title = ref('');
const description = ref('');
const selectedRepos = ref<string[]>([]);
const busy = ref(false);

function openComposer(): void {
  store.clearSelection();
  composing.value = true;
  title.value = '';
  description.value = '';
  const focused = workspace.focusedRepoId ?? repos.value[0]?.workspaceId;
  selectedRepos.value = focused ? [focused] : [];
}

defineExpose({ openComposer });

async function submit(): Promise<void> {
  if (busy.value || !title.value.trim() || selectedRepos.value.length === 0) return;
  busy.value = true;
  try {
    const ordered = repos.value.map((r) => r.workspaceId).filter((id) => selectedRepos.value.includes(id));
    const focused = workspace.focusedRepoId;
    const primary = focused && ordered.includes(focused) ? focused : (ordered[0] ?? null);
    const d = await store.create(title.value, description.value, ordered, primary);
    if (d) composing.value = false;
  } finally {
    busy.value = false;
  }
}

function names(ids: string[]): string {
  return taskRepoNames(ids, repos.value).join(', ');
}

function repoName(id: string): string {
  return taskRepoNames([id], repos.value)[0];
}

async function run(op: () => Promise<unknown>): Promise<void> {
  if (busy.value) return;
  busy.value = true;
  try {
    await op();
  } finally {
    busy.value = false;
  }
}

function onTransition(to: TaskState): void {
  void run(() => (to === 'canceled' ? store.archive() : store.transition(to)));
}

function startBlocked(to: TaskState): boolean {
  return to === 'running' && (detail.value?.blockedBy.length ?? 0) > 0;
}

// Dependencies editor.
const editingDeps = ref(false);
const depSelection = ref<string[]>([]);
const depCandidates = computed(() =>
  store.tasks.filter((t) => t.id !== detail.value?.id && t.state !== 'canceled'),
);

function editDeps(): void {
  depSelection.value = detail.value?.dependencies.map((d) => d.id) ?? [];
  editingDeps.value = true;
}

async function saveDeps(): Promise<void> {
  await run(async () => {
    if (await store.setDependencies(depSelection.value)) editingDeps.value = false;
  });
}

// Runs.
const runRepo = ref('');
const runSession = ref('');
/** Live sessions working in the selected repository (root or its worktrees). */
const repoSessions = computed(() => sessionsInRepo(agents.sessions, repos.value, runRepo.value));

watch(
  () => detail.value?.id,
  () => {
    editingDeps.value = false;
    runRepo.value = detail.value?.primaryRepoId ?? detail.value?.repoIds[0] ?? '';
    runSession.value = '';
  },
  { immediate: true },
);
watch(runRepo, () => {
  if (!repoSessions.value.some((s) => s.id === runSession.value)) runSession.value = '';
});

function recordRun(): void {
  if (!runRepo.value) return;
  void run(async () => {
    await store.startRun(runRepo.value, runSession.value || null);
    // Gates are re-read from disk on every start; show what was checked.
    await refreshWorkflow();
  });
}

function isLive(sessionId: string | null): boolean {
  return !!sessionId && agents.sessions.some((s) => s.id === sessionId);
}

function openRunSession(r: TaskRun): void {
  if (r.sessionId && isLive(r.sessionId)) agents.openSession(r.sessionId);
}

function sessionLabel(id: string): string {
  const s = agents.sessions.find((x) => x.id === id);
  const t = agents.getSessionTitle(id);
  return t || (s ? providerShortLabel(s.provider) : id);
}

// Optional spec link (SC-04); Rust checks the spec is in this workspace.
// The picker lists every non-archived spec of the task's workspace (up to
// 500), independent of the Specs view's search or page.
const specChoice = ref('');
const specOptions = ref<SpecSummary[]>([]);
const SPEC_PICKER_LIMIT = 500;
watch(
  () => [detail.value?.id, detail.value?.specId],
  () => {
    specChoice.value = detail.value?.specId ?? '';
  },
  { immediate: true },
);
watch(
  () => detail.value?.workspaceId,
  async (ws) => {
    specOptions.value = [];
    if (!ws) return;
    try {
      const page = await listSpecs(ws, { includeArchived: false }, SPEC_PICKER_LIMIT, 0);
      if (detail.value?.workspaceId === ws) specOptions.value = page.specs;
    } catch {
      specOptions.value = [];
    }
  },
  { immediate: true },
);
/** The linked spec stays selectable even when the list does not hold it. */
const linkedMissing = computed(
  () => !!detail.value?.specId && !specOptions.value.some((s) => s.id === detail.value?.specId),
);
function saveSpecLink(): void {
  void run(() => store.setSpec(specChoice.value || null));
}

// Workflow mode, gates and recorded stages (SC-06). Gates are evaluated in
// Rust against the files on disk; nothing here infers a pass.
const modeChoice = ref<WorkflowMode>('direct');
const gates = ref<TaskGates | null>(null);
const gatesError = ref<string | null>(null);
const stages = ref<StageRun[]>([]);
const hasActiveRun = computed(() => detail.value?.runs.some((r) => isActiveRunState(r.state)) ?? false);
const currentMode = computed<WorkflowMode>(() =>
  isWorkflowMode(detail.value?.workflowMode) ? detail.value.workflowMode : 'direct',
);

// SC-11 drift of the task: its spec / plan approvals, evidence, reviews
// and run bases, compared by hash in Rust.
const drift = ref<DriftItem[]>([]);
async function refreshDrift(): Promise<void> {
  const d = detail.value;
  if (!d) return;
  try {
    const items = await driftGet(d.workspaceId, { taskId: d.id });
    if (detail.value?.id === d.id) drift.value = items;
  } catch {
    drift.value = [];
  }
}
/** The live session of the run a review / base item names (Re-review opens it). */
const reReviewSession = computed(() => {
  const d = detail.value;
  if (!d) return null;
  for (const r of d.runs) {
    if (r.sessionId && isLive(r.sessionId)) return r.sessionId;
  }
  return null;
});
const driftAvailable = computed<DriftRemediation[]>(() => {
  const out: DriftRemediation[] = [];
  if (detail.value?.specId) out.push('re_approve', 're_run_validation');
  if (reReviewSession.value) out.push('re_review');
  return out;
});
function onDriftAction(a: DriftRemediation): void {
  const d = detail.value;
  if (!d) return;
  if (a === 're_review') {
    if (reReviewSession.value) agents.openSession(reReviewSession.value);
    return;
  }
  if (d.specId) emit('openSpec', d.specId, a === 're_run_validation' ? 'evidence' : 'overview');
}

async function refreshWorkflow(): Promise<void> {
  const d = detail.value;
  if (!d) return;
  void refreshDrift();
  const ws = d.workspaceId;
  try {
    const [g, s] = await Promise.all([getTaskGates(ws, d.id), getTaskStages(ws, d.id)]);
    if (detail.value?.id !== d.id) return;
    gates.value = g;
    stages.value = sortedStages(s);
    gatesError.value = null;
  } catch (err) {
    gates.value = null;
    gatesError.value = formatIpcError(err);
  }
}

watch(
  () => [detail.value?.id, detail.value?.revision],
  () => {
    modeChoice.value = currentMode.value;
    gates.value = null;
    stages.value = [];
    drift.value = [];
    void refreshWorkflow();
  },
  { immediate: true },
);

/** Links the current plan revision of the task's linked spec (plan first). */
function linkSpecPlan(): void {
  const d = detail.value;
  if (!d?.specId) return;
  void run(async () => {
    try {
      const p = await getPlan(d.workspaceId, d.specId!);
      if (!p.current) {
        store.error = 'The linked spec has no plan.md yet.';
        return;
      }
      await store.linkPlan(p.current.id);
    } catch (err) {
      store.error = formatIpcError(err);
    }
  });
}

function saveMode(): void {
  void run(() => store.setWorkflowMode(modeChoice.value));
}

function when(ms: number): string {
  return new Date(ms).toLocaleString();
}
</script>

<template>
  <div class="tasks" data-testid="tasks-view">
    <div v-if="!workspace.activeGroupId" class="tasks-hint">Open a workspace to track tasks.</div>

    <template v-else-if="detail">
      <div class="td" data-testid="task-detail">
        <button type="button" class="tasks-link" @click="store.clearSelection()">‹ All tasks</button>
        <div class="td-head">
          <span class="task-key">{{ detail.stableKey }}</span>
          <span class="task-chip" :data-tone="taskStateTone(detail.state)" data-testid="task-detail-state">
            {{ TASK_STATE_LABEL[detail.state] }}
          </span>
        </div>
        <div class="td-title">{{ detail.title }}</div>
        <p v-if="detail.stateReason" class="tasks-hint">{{ detail.stateReason }}</p>
        <p v-if="detail.description" class="td-desc">{{ detail.description }}</p>
        <div class="td-meta">Repositories: {{ names(detail.repoIds) }}</div>
        <DriftBanner :items="drift" :available="driftAvailable" @action="onDriftAction" />

        <div class="td-actions" role="group" aria-label="Task state">
          <button
            v-for="to in detail.allowedTransitions"
            :key="to"
            type="button"
            class="tasks-btn"
            :disabled="busy || startBlocked(to)"
            :title="startBlocked(to) ? `Blocked by ${detail.blockedBy.join(', ')}` : undefined"
            :data-testid="`task-transition-${to}`"
            @click="onTransition(to)"
          >
            {{ transitionActionLabel(to) }}
          </button>
        </div>
        <p v-if="detail.blockedBy.length" class="tasks-hint" data-testid="task-blocked-by">
          Waiting for {{ detail.blockedBy.join(', ') }} to complete.
        </p>

        <section class="td-section">
          <div class="td-section-head"><span>Spec</span></div>
          <div class="tasks-row">
            <select v-model="specChoice" aria-label="Linked spec" data-testid="task-spec-picker">
              <option value="">No spec</option>
              <option v-if="linkedMissing" :value="detail.specId">Linked spec (archived or not listed)</option>
              <option v-for="sp in specOptions" :key="sp.id" :value="sp.id">{{ sp.specKey }} {{ sp.title }}</option>
            </select>
            <button
              type="button"
              class="tasks-btn"
              :disabled="busy || specChoice === (detail.specId ?? '')"
              data-testid="task-spec-save"
              @click="saveSpecLink"
            >
              Link
            </button>
          </div>
        </section>

        <TaskContextSection :task="detail" />

        <TaskMemorySection :task="detail" />

        <TaskOrchestrationSection :task="detail" />

        <section class="td-section" data-testid="task-workflow">
          <div class="td-section-head"><span>Workflow mode</span></div>
          <div class="tasks-row">
            <select
              v-model="modeChoice"
              aria-label="Workflow mode"
              data-testid="task-mode-picker"
              :disabled="hasActiveRun"
            >
              <option v-for="m in WORKFLOW_MODES" :key="m" :value="m">{{ WORKFLOW_MODE_LABEL[m] }}</option>
            </select>
            <button
              type="button"
              class="tasks-btn"
              :disabled="busy || hasActiveRun || modeChoice === currentMode"
              data-testid="task-mode-save"
              @click="saveMode"
            >
              Set
            </button>
          </div>
          <div class="td-meta">{{ WORKFLOW_MODE_HINT[currentMode] }}</div>
          <div v-if="hasActiveRun" class="td-meta">
            The mode can change once no run is active. A running session is never altered.
          </div>
          <div v-if="currentMode === 'plan_first'" class="tasks-row">
            <span class="td-meta">{{ detail.planId ? 'A plan is linked.' : 'No plan linked.' }}</span>
            <button
              v-if="detail.specId"
              type="button"
              class="tasks-btn"
              :disabled="busy"
              data-testid="task-link-plan"
              @click="linkSpecPlan"
            >
              Link the linked spec's plan
            </button>
            <button
              v-if="detail.planId"
              type="button"
              class="tasks-btn"
              :disabled="busy"
              @click="run(() => store.linkPlan(null))"
            >
              Unlink
            </button>
          </div>
          <div class="td-section-head"><span>Gates</span></div>
          <div class="td-meta" data-testid="task-gates-summary">
            {{ gatesError ?? gatesSummary(currentMode, gates?.gates ?? null) }}
          </div>
          <ul v-if="gates && gates.gates.length" class="td-list" data-testid="task-gates">
            <li v-for="g in gates.gates" :key="g.key" class="td-item" :data-gate="g.key">
              <span class="td-gate-icon" aria-hidden="true">{{ gateIcon(g) }}</span>
              <span class="td-item-title">{{ g.label }}</span>
              <span class="task-chip" :data-tone="g.met ? 'neutral' : 'attention'">{{ gateStatusText(g) }}</span>
              <span class="td-meta td-gate-detail">{{ g.detail }}</span>
            </li>
          </ul>
          <div class="td-section-head"><span>Recorded stages</span></div>
          <ol v-if="stages.length" class="td-list" data-testid="task-stages">
            <li v-for="s in stages" :key="s.id" class="td-item">
              <span class="td-item-title">{{ STAGE_LABEL[s.stage] }}</span>
              <span class="task-chip">{{ STAGE_STATE_LABEL[s.state] }}</span>
              <span v-if="s.skippedReason" class="td-meta">{{ s.skippedReason }}</span>
            </li>
          </ol>
          <div v-else class="tasks-hint">
            No stages recorded{{ currentMode === 'direct' ? ' (Direct mode records none)' : ' yet' }}.
          </div>
        </section>

        <section class="td-section">
          <div class="td-section-head">
            <span>Depends on</span>
            <button v-if="!editingDeps" type="button" class="tasks-link" @click="editDeps">Edit</button>
          </div>
          <template v-if="!editingDeps">
            <ul v-if="detail.dependencies.length" class="td-list">
              <li v-for="d in detail.dependencies" :key="d.id" class="td-item">
                <button type="button" class="tasks-link" @click="store.select(d.id)">{{ d.stableKey }}</button>
                <span class="td-item-title">{{ d.title }}</span>
                <span class="task-chip" :data-tone="taskStateTone(d.state)">{{ TASK_STATE_LABEL[d.state] }}</span>
              </li>
            </ul>
            <div v-else class="tasks-hint">No prerequisites.</div>
          </template>
          <div v-else class="td-deps" data-testid="task-deps-editor">
            <label v-for="t in depCandidates" :key="t.id" class="tasks-check">
              <input v-model="depSelection" type="checkbox" :value="t.id" />
              <span>{{ t.stableKey }} {{ t.title }}</span>
            </label>
            <div v-if="!depCandidates.length" class="tasks-hint">No other tasks in this workspace.</div>
            <div class="tasks-row">
              <button type="button" class="tasks-btn primary" :disabled="busy" @click="saveDeps">Save</button>
              <button type="button" class="tasks-btn" @click="editingDeps = false">Cancel</button>
            </div>
          </div>
          <div v-if="detail.dependents.length" class="td-meta">
            Needed by {{ detail.dependents.map((d) => d.stableKey).join(', ') }}
          </div>
        </section>

        <section class="td-section">
          <div class="td-section-head"><span>Runs</span></div>
          <ul v-if="detail.runs.length" class="td-list" data-testid="task-runs">
            <li v-for="r in detail.runs" :key="r.id" class="td-run">
              <div class="td-item">
                <span class="td-item-title">{{ repoName(r.repoId) }}</span>
                <span class="task-chip" :data-tone="isActiveRunState(r.state) ? 'active' : 'neutral'">
                  {{ TASK_RUN_STATE_LABEL[r.state] }}
                </span>
              </div>
              <div class="td-meta">
                {{ when(r.startedMs) }}
                <template v-if="r.sessionId">
                  ·
                  <button
                    v-if="isLive(r.sessionId)"
                    type="button"
                    class="tasks-link"
                    @click="openRunSession(r)"
                  >
                    Open session
                  </button>
                  <span v-else>session ended</span>
                </template>
                <template v-if="r.checkpointBase"> · base {{ r.checkpointBase.slice(0, 7) }}</template>
                <template v-if="r.checkpointHead"> · head {{ r.checkpointHead.slice(0, 7) }}</template>
              </div>
              <div v-if="r.error" class="td-meta">{{ r.error }}</div>
              <div v-if="isActiveRunState(r.state)" class="tasks-row">
                <button type="button" class="tasks-btn" :disabled="busy" @click="run(() => store.finishRun(r.id, 'completed'))">
                  Done
                </button>
                <button type="button" class="tasks-btn" :disabled="busy" @click="run(() => store.finishRun(r.id, 'failed'))">
                  Failed
                </button>
                <button type="button" class="tasks-btn" :disabled="busy" @click="run(() => store.finishRun(r.id, 'canceled'))">
                  Cancel
                </button>
              </div>
            </li>
          </ul>
          <div v-else class="tasks-hint">No runs yet.</div>
          <div v-if="canStartRun(detail.state)" class="td-record">
            <select v-model="runRepo" aria-label="Run repository">
              <option v-for="id in detail.repoIds" :key="id" :value="id">{{ repoName(id) }}</option>
            </select>
            <select v-model="runSession" aria-label="Linked session">
              <option value="">No session</option>
              <option v-for="s in repoSessions" :key="s.id" :value="s.id">{{ sessionLabel(s.id) }}</option>
            </select>
            <button
              type="button"
              class="tasks-btn"
              :disabled="busy || !runRepo || detail.blockedBy.length > 0"
              :title="detail.blockedBy.length ? `Blocked by ${detail.blockedBy.join(', ')}` : undefined"
              data-testid="task-start-run"
              @click="recordRun"
            >
              Start run
            </button>
          </div>
        </section>
      </div>
    </template>

    <template v-else>
      <div v-if="composing" class="tasks-form" data-testid="task-new-form">
        <input
          v-model="title"
          class="tasks-input"
          type="text"
          maxlength="200"
          placeholder="Title"
          aria-label="Task title"
          @keydown.enter.prevent="submit"
        />
        <textarea
          v-model="description"
          class="tasks-input"
          rows="3"
          placeholder="Description (optional)"
          aria-label="Task description"
        />
        <fieldset class="tasks-repos">
          <legend>Repositories</legend>
          <label v-for="r in repos" :key="r.workspaceId" class="tasks-check">
            <input v-model="selectedRepos" type="checkbox" :value="r.workspaceId" />
            <span>{{ r.name }}</span>
          </label>
        </fieldset>
        <div class="tasks-row">
          <button
            type="button"
            class="tasks-btn primary"
            :disabled="busy || !title.trim() || selectedRepos.length === 0"
            data-testid="task-create"
            @click="submit"
          >
            Create task
          </button>
          <button type="button" class="tasks-btn" @click="composing = false">Cancel</button>
        </div>
      </div>
      <button v-else type="button" class="tasks-new" data-testid="task-new" @click="openComposer">
        + New task
      </button>

      <ul v-if="store.tasks.length" class="tasks-list" aria-label="Tasks">
        <li v-for="t in store.tasks" :key="t.id">
          <button type="button" class="task-row" data-testid="task-row" @click="store.select(t.id)">
            <span class="task-row-top">
              <span class="task-key">{{ t.stableKey }}</span>
              <span class="task-row-title">{{ t.title }}</span>
              <span class="task-chip" :data-tone="taskStateTone(t.state)" data-testid="task-state">
                {{ TASK_STATE_LABEL[t.state] }}
              </span>
            </span>
            <span class="task-row-repos">{{ names(t.repoIds) }}</span>
          </button>
        </li>
      </ul>
      <div v-else-if="!store.loading && !composing" class="tasks-hint">No tasks in this workspace yet.</div>
      <button v-if="store.nextOffset !== null" type="button" class="tasks-link" @click="store.loadMore()">
        Show more ({{ store.total - store.tasks.length }})
      </button>
    </template>

    <p v-if="store.error" class="tasks-error" role="alert">{{ store.error }}</p>
  </div>
</template>

<style scoped>
.tasks {
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 12px;
  color: var(--text-primary);
}
.tasks-hint {
  margin: 0;
  color: var(--text-secondary);
  font-size: 11.5px;
}
.tasks-error {
  margin: 0;
  white-space: pre-line;
  color: var(--danger);
  font-size: 11.5px;
}
.tasks-new,
.tasks-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11.5px;
  padding: 4px 8px;
  cursor: pointer;
}
.tasks-new {
  text-align: left;
  color: var(--text-secondary);
}
.tasks-new:hover,
.tasks-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  color: var(--text-primary);
}
.tasks-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.tasks-btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}
.tasks-link {
  align-self: flex-start;
  background: none;
  border: none;
  padding: 0;
  color: var(--text-secondary);
  font-size: 11.5px;
  cursor: pointer;
  text-decoration: underline;
}
.tasks-link:hover {
  color: var(--text-primary);
}
.tasks-form,
.td-deps {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.tasks-input,
.td-record select {
  width: 100%;
  box-sizing: border-box;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  padding: 4px 6px;
  resize: vertical;
}
.tasks-repos {
  border: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 10px;
}
.tasks-repos legend {
  color: var(--text-secondary);
  font-size: 11px;
  margin-bottom: 2px;
}
.tasks-check {
  display: flex;
  gap: 4px;
  align-items: center;
  min-width: 0;
}
.tasks-row {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}
.tasks-list,
.td-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.task-row {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 5px 6px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: inherit;
  text-align: left;
  font: inherit;
  cursor: pointer;
}
.task-row:hover,
.task-row:focus-visible {
  background: var(--bg-hover);
}
.task-row-top,
.td-head,
.td-item {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
[data-testid='task-gates'] .td-item,
[data-testid='task-stages'] .td-item {
  flex-wrap: wrap;
}
.td-gate-icon {
  flex: none;
  width: 12px;
  text-align: center;
  color: var(--text-secondary);
}
.td-gate-detail {
  flex-basis: 100%;
  padding-left: 18px;
}
.task-key {
  flex: none;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 10.5px;
}
.task-row-title,
.td-item-title {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.task-row-repos,
.td-meta {
  color: var(--text-muted);
  font-size: 11px;
  overflow-wrap: anywhere;
}
.task-chip {
  flex: none;
  padding: 0 6px;
  border-radius: 9px;
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  font-size: 10.5px;
  line-height: 16px;
  white-space: nowrap;
}
.task-chip[data-tone='active'] {
  color: var(--status-running);
  border-color: color-mix(in srgb, var(--status-running) 40%, transparent);
}
.task-chip[data-tone='attention'] {
  color: var(--status-awaiting);
  border-color: color-mix(in srgb, var(--status-awaiting) 40%, transparent);
}
.task-chip[data-tone='done'] {
  color: var(--status-completed);
  border-color: color-mix(in srgb, var(--status-completed) 40%, transparent);
}
.task-chip[data-tone='danger'] {
  color: var(--danger);
  border-color: color-mix(in srgb, var(--danger) 40%, transparent);
}
.td {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.td-head {
  justify-content: space-between;
}
.td-title {
  font-weight: 600;
  overflow-wrap: anywhere;
}
.td-desc {
  margin: 0;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  color: var(--text-secondary);
  max-height: 160px;
  overflow-y: auto;
}
.td-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}
.td-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding-top: 6px;
  border-top: 1px solid var(--border-subtle);
}
.td-section-head {
  display: flex;
  justify-content: space-between;
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
}
.td-run {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 4px 0;
}
.td-record {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

/* SC-16: visible keyboard focus on every control. */
button:focus-visible,
input:focus-visible,
select:focus-visible,
textarea:focus-visible,
summary:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
