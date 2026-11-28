<script setup lang="ts">
/**
 * SC-09: requirement links and stage context packages in the task detail.
 * Requirements are picked from the linked spec's current spec.md (checked
 * again in Rust). Build makes a package for the chosen stage; "Attach to
 * session" renders it and hands it to the composer of the session linked to
 * the task's active run. Nothing is sent until the user presses Send there.
 */
import { computed, onBeforeUnmount, ref, shallowRef, watch } from 'vue';
import {
  contextIndexCancel,
  contextPackageRender,
  formatIpcError,
  getSpec,
  taskContextBuild,
} from '../../ipc/client';
import type {
  ContextManifest,
  SpecRequirement,
  TaskContextStage,
  TaskDetail,
} from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useTasksStore } from '../../stores/tasks';
import {
  TASK_CONTEXT_STAGES,
  TASK_CONTEXT_STAGE_LABEL,
  contextAttachmentName,
  isInsufficientBudget,
} from '../../utils/contextPackage';
import { queueComposerAttachment } from '../../utils/composerHandoff';
import { isActiveRunState } from '../../utils/tasks';
import ContextManifestSummary from './ContextManifestSummary.vue';

const props = defineProps<{ task: TaskDetail }>();

const agents = useAgentsStore();
const store = useTasksStore();

// Requirement links.
const requirements = shallowRef<SpecRequirement[]>([]);
const specKey = ref<string | null>(null);
const reqError = ref<string | null>(null);
const editingReqs = ref(false);
const reqSelection = ref<string[]>([]);
const savingReqs = ref(false);

async function loadSpec(): Promise<void> {
  requirements.value = [];
  specKey.value = null;
  reqError.value = null;
  const t = props.task;
  if (!t.specId) return;
  try {
    const d = await getSpec(t.workspaceId, t.specId);
    if (props.task.id !== t.id || props.task.specId !== t.specId) return;
    requirements.value = d.requirements;
    specKey.value = d.specKey;
  } catch (err) {
    reqError.value = formatIpcError(err);
  }
}

watch(
  () => [props.task.id, props.task.specId],
  () => {
    editingReqs.value = false;
    void loadSpec();
  },
  { immediate: true },
);

const linkedRows = computed(() =>
  props.task.requirementKeys.map((k) => ({
    key: k,
    text: requirements.value.find((r) => r.key === k)?.text ?? null,
  })),
);

function editReqs(): void {
  reqSelection.value = [...props.task.requirementKeys];
  editingReqs.value = true;
}

async function saveReqs(): Promise<void> {
  if (savingReqs.value) return;
  savingReqs.value = true;
  try {
    if (await store.setRequirements(reqSelection.value)) editingReqs.value = false;
  } finally {
    savingReqs.value = false;
  }
}

// Stage packages.
const stage = ref<TaskContextStage>('implement');
const building = ref(false);
const attaching = ref(false);
const error = ref<string | null>(null);
const notice = ref<string | null>(null);
const manifest = shallowRef<ContextManifest | null>(null);
let currentOp: string | null = null;

/** The live session of the task's active run, if any. */
const runSession = computed(() => {
  const run = props.task.runs.find(
    (r) => isActiveRunState(r.state) && r.sessionId && agents.sessions.some((s) => s.id === r.sessionId),
  );
  return run?.sessionId ?? null;
});

function abandon(): void {
  const op = currentOp;
  currentOp = null;
  building.value = false;
  if (op) void contextIndexCancel(op).catch(() => undefined);
}

watch(
  () => props.task.id,
  () => {
    abandon();
    manifest.value = null;
    error.value = null;
    notice.value = null;
  },
);
onBeforeUnmount(abandon);

async function build(): Promise<void> {
  if (building.value) return;
  const t = props.task;
  building.value = true;
  error.value = null;
  notice.value = null;
  const opId = crypto.randomUUID();
  currentOp = opId;
  try {
    const m = await taskContextBuild(t.workspaceId, t.id, stage.value, null, null, opId);
    if (currentOp === opId) manifest.value = m;
  } catch (err) {
    if (currentOp !== opId) return;
    const msg = formatIpcError(err);
    error.value = isInsufficientBudget(msg)
      ? 'Insufficient budget: the required requirements, acceptance criteria or instructions do not fit. Nothing was truncated.'
      : msg;
  } finally {
    if (currentOp === opId) {
      currentOp = null;
      building.value = false;
    }
  }
}

async function attach(): Promise<void> {
  const m = manifest.value;
  const sessionId = runSession.value;
  if (!m || !sessionId || attaching.value) return;
  attaching.value = true;
  error.value = null;
  try {
    const text = await contextPackageRender(m.workspaceId, m.packageId);
    queueComposerAttachment(sessionId, contextAttachmentName(m), text);
    agents.openSession(sessionId);
    notice.value = 'Attached to the session composer. Nothing is sent until you press Send.';
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    attaching.value = false;
  }
}
</script>

<template>
  <section class="td-section tcx" data-testid="task-context">
    <div class="td-section-head">
      <span>Requirements</span>
      <button
        v-if="task.specId && !editingReqs && requirements.length"
        type="button"
        class="tasks-link"
        data-testid="task-reqs-edit"
        @click="editReqs"
      >
        Edit
      </button>
    </div>
    <div v-if="!task.specId" class="tasks-hint">Link a spec to choose the requirements this task addresses.</div>
    <div v-else-if="reqError" class="tasks-hint" role="alert">{{ reqError }}</div>
    <template v-else-if="!editingReqs">
      <ul v-if="linkedRows.length" class="td-list" data-testid="task-reqs">
        <li v-for="r in linkedRows" :key="r.key" class="td-item">
          <span class="task-key">{{ r.key }}</span>
          <span class="td-item-title">{{ r.text ?? 'No longer in spec.md' }}</span>
        </li>
      </ul>
      <div v-else class="tasks-hint">
        No requirement linked; packages include every requirement of {{ specKey ?? 'the spec' }}.
      </div>
    </template>
    <div v-else class="td-deps" data-testid="task-reqs-editor">
      <label v-for="r in requirements" :key="r.key" class="tasks-check">
        <input v-model="reqSelection" type="checkbox" :value="r.key" />
        <span><span class="task-key">{{ r.key }}</span> {{ r.text }}</span>
      </label>
      <div class="tasks-row">
        <button
          type="button"
          class="tasks-btn primary"
          :disabled="savingReqs"
          data-testid="task-reqs-save"
          @click="saveReqs"
        >
          Save
        </button>
        <button type="button" class="tasks-btn" @click="editingReqs = false">Cancel</button>
      </div>
    </div>

    <div class="td-section-head"><span>Context</span></div>
    <div class="tasks-row">
      <select v-model="stage" aria-label="Stage" data-testid="task-context-stage" :disabled="building">
        <option v-for="s in TASK_CONTEXT_STAGES" :key="s" :value="s">{{ TASK_CONTEXT_STAGE_LABEL[s] }}</option>
      </select>
      <button
        type="button"
        class="tasks-btn primary"
        :disabled="building"
        data-testid="task-context-build"
        @click="build"
      >
        {{ building ? 'Building…' : 'Build' }}
      </button>
      <button v-if="building" type="button" class="tasks-btn" @click="abandon">Cancel</button>
      <button
        v-if="manifest && !building"
        type="button"
        class="tasks-btn"
        data-testid="task-context-attach"
        :disabled="attaching || !runSession || manifest.evidence.length === 0"
        :title="runSession ? undefined : 'Start a run linked to a live session first'"
        @click="attach"
      >
        Attach to session
      </button>
    </div>
    <div class="td-meta">
      Repository files in a package are untrusted data, labelled as such in the attachment.
    </div>
    <div v-if="manifest && !runSession" class="td-meta" data-testid="task-context-no-session">
      No active run with a live session: attaching is unavailable.
    </div>
    <div v-if="error" class="tasks-error" role="alert">{{ error }}</div>
    <div v-if="notice" class="td-meta" role="status">{{ notice }}</div>
    <ContextManifestSummary v-if="manifest" :manifest="manifest" />
  </section>
</template>

<style scoped>
/* Same look as the rest of the task detail (TasksView). */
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
.tasks-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11.5px;
  padding: 4px 8px;
  cursor: pointer;
}
.tasks-btn:hover:not(:disabled) {
  background: var(--bg-hover);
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
.td-deps {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.tasks-check {
  display: flex;
  gap: 4px;
  align-items: baseline;
  min-width: 0;
  overflow-wrap: anywhere;
}
.tasks-row {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}
.td-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.td-item {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.task-key {
  flex: none;
  margin-right: 4px;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 10.5px;
}
.td-item-title {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.td-meta {
  color: var(--text-muted);
  font-size: 11px;
  overflow-wrap: anywhere;
}

.tasks-btn:focus-visible,
.tasks-link:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
