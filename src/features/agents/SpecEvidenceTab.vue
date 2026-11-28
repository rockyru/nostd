<script setup lang="ts">
/**
 * SC-10: Evidence tab of a spec. Requirement → AC tree with coverage
 * states, evidence rows, and three explicit actions: run a declared
 * validation command (argv shown first, one click per run), add manual
 * evidence (note required) and waive (reason required). Coverage is
 * computed in Rust; nothing here infers a pass.
 */
import { computed, ref, shallowRef, watch } from 'vue';
import {
  evidenceAddManual,
  evidenceLink,
  evidenceWaive,
  formatIpcError,
  validationCancel,
  validationCommands,
  validationRun,
} from '../../ipc/client';
import type {
  CriterionCoverage,
  EvidenceResult,
  EvidenceRow,
  RepoValidation,
  SpecDetail,
  TraceabilityView,
  ValidationCommand,
  ValidationRunResult,
  WaiverKind,
} from '../../ipc/types';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  COVERAGE_STATE_ICON,
  COVERAGE_STATE_LABEL,
  EVIDENCE_KIND_LABEL,
  EVIDENCE_RESULT_LABEL,
  coverageTone,
  formatArgv,
  formatCoverageSummary,
  shortFingerprint,
} from '../../utils/traceability';

const props = defineProps<{
  spec: SpecDetail;
  trace: TraceabilityView | null;
  loadError: string | null;
}>();
const emit = defineEmits<{ (e: 'refresh'): void }>();

const workspace = useWorkspaceStore();
const repos = computed(() => workspace.activeGroup?.repos ?? []);
const allCriteria = computed(() => props.spec.acceptanceCriteria);
const evidenceById = computed(() => {
  const m = new Map<string, EvidenceRow>();
  for (const e of props.trace?.evidence ?? []) m.set(e.id, e);
  return m;
});
const unlinked = computed(() => (props.trace?.evidence ?? []).filter((e) => !e.criterionKey));

function repoName(id: string): string {
  return repos.value.find((r) => r.workspaceId === id)?.name ?? id;
}
function when(ms: number): string {
  return new Date(ms).toLocaleString();
}
function rowsFor(c: CriterionCoverage): EvidenceRow[] {
  return c.evidenceIds.map((id) => evidenceById.value.get(id)).filter((e): e is EvidenceRow => !!e);
}

const panel = ref<'none' | 'run' | 'manual' | 'waive'>('none');
const busy = ref(false);
const error = ref<string | null>(null);
const notice = ref<string | null>(null);

function open(p: typeof panel.value): void {
  panel.value = panel.value === p ? 'none' : p;
  error.value = null;
  notice.value = null;
}

// Run validation.
const runRepo = ref('');
const declared = shallowRef<RepoValidation | null>(null);
const runCriteria = ref<string[]>([]);
const running = ref<string | null>(null);
const runResult = shallowRef<ValidationRunResult | null>(null);
const linkCriteria = ref<string[]>([]);
let runOp: string | null = null;

watch(
  () => [panel.value, repos.value.length] as const,
  () => {
    if (!runRepo.value) runRepo.value = props.spec.homeRepoId || (repos.value[0]?.workspaceId ?? '');
  },
  { immediate: true },
);

async function loadCommands(): Promise<void> {
  declared.value = null;
  runResult.value = null;
  const ws = workspace.activeGroupId;
  if (!ws || !runRepo.value) return;
  try {
    declared.value = await validationCommands(ws, runRepo.value);
  } catch (err) {
    error.value = formatIpcError(err);
  }
}
watch(
  () => [panel.value, runRepo.value] as const,
  ([p]) => {
    if (p === 'run') void loadCommands();
  },
);

async function runCommand(c: ValidationCommand): Promise<void> {
  const ws = workspace.activeGroupId;
  if (!ws || running.value) return;
  running.value = c.id;
  error.value = null;
  runResult.value = null;
  const opId = crypto.randomUUID();
  runOp = opId;
  try {
    runResult.value = await validationRun({
      workspaceId: ws,
      specId: props.spec.id,
      repoId: runRepo.value,
      commandId: c.id,
      expectedArgv: c.run,
      criterionKeys: runCriteria.value,
      opId,
    });
    linkCriteria.value = [];
    emit('refresh');
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    running.value = null;
    runOp = null;
  }
}

async function cancelRun(): Promise<void> {
  if (runOp) await validationCancel(runOp).catch(() => false);
}

const linkable = computed(() => {
  const r = runResult.value;
  return !!r && r.result === 'pass' && r.evidence.length === 1 && !r.evidence[0].criterionKey;
});

async function linkAfterPass(): Promise<void> {
  const ws = workspace.activeGroupId;
  const r = runResult.value;
  if (!ws || !r || !linkCriteria.value.length) return;
  busy.value = true;
  try {
    await evidenceLink(ws, props.spec.id, r.evidence[0].id, linkCriteria.value);
    runResult.value = { ...r, evidence: [{ ...r.evidence[0], criterionKey: linkCriteria.value[0] }] };
    notice.value = `Linked to ${linkCriteria.value.join(', ')}.`;
    emit('refresh');
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

// Manual evidence.
const manualRepo = ref('');
const manualCriteria = ref<string[]>([]);
const manualResult = ref<EvidenceResult>('pass');
const manualNote = ref('');
watch(
  () => panel.value,
  (p) => {
    if (p === 'manual' && !manualRepo.value) {
      manualRepo.value = props.spec.homeRepoId || (repos.value[0]?.workspaceId ?? '');
    }
  },
);
const canSaveManual = computed(
  () => !!manualRepo.value && manualCriteria.value.length > 0 && manualNote.value.trim().length > 0,
);

async function saveManual(): Promise<void> {
  const ws = workspace.activeGroupId;
  if (!ws || !canSaveManual.value) return;
  busy.value = true;
  error.value = null;
  try {
    await evidenceAddManual(
      ws,
      props.spec.id,
      manualRepo.value,
      manualCriteria.value,
      manualResult.value,
      manualNote.value,
    );
    manualNote.value = '';
    manualCriteria.value = [];
    panel.value = 'none';
    notice.value = 'Manual evidence recorded.';
    emit('refresh');
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

// Waivers.
const waiveTarget = ref('');
const waiveKind = ref<WaiverKind>('waived');
const waiveReason = ref('');
const waiveTargets = computed(() => [
  ...props.spec.requirements.map((r) => ({ key: r.key, text: r.text })),
  ...props.spec.acceptanceCriteria.map((a) => ({ key: a.key, text: a.text })),
]);

async function saveWaiver(): Promise<void> {
  const ws = workspace.activeGroupId;
  const key = waiveTarget.value;
  if (!ws || !key || !waiveReason.value.trim()) return;
  busy.value = true;
  error.value = null;
  try {
    await evidenceWaive(
      ws,
      props.spec.id,
      key.startsWith('REQ-') ? { requirementKey: key } : { criterionKey: key },
      waiveKind.value,
      waiveReason.value,
    );
    waiveReason.value = '';
    waiveTarget.value = '';
    panel.value = 'none';
    notice.value = 'Waiver recorded. It is shown separately and never counts as a pass.';
    emit('refresh');
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="ev" data-testid="spec-evidence">
    <div v-if="loadError" class="ev-error" role="alert">{{ loadError }}</div>
    <div v-else-if="!trace" class="ev-hint">Loading evidence…</div>
    <template v-else>
      <div class="ev-summary" data-testid="evidence-summary">{{ formatCoverageSummary(trace.coverage.summary) }}</div>
      <p class="ev-hint">
        Verified needs passing evidence for the current spec.md and the repository's current files. A
        generic test pass verifies nothing until it is linked to acceptance criteria.
      </p>

      <div class="ev-actions" role="group" aria-label="Evidence actions">
        <button type="button" class="ev-btn" :aria-expanded="panel === 'run'" data-testid="evidence-run-open" @click="open('run')">
          Run validation…
        </button>
        <button type="button" class="ev-btn" :aria-expanded="panel === 'manual'" data-testid="evidence-manual-open" @click="open('manual')">
          Add manual evidence
        </button>
        <button type="button" class="ev-btn" :aria-expanded="panel === 'waive'" data-testid="evidence-waive-open" @click="open('waive')">
          Waive…
        </button>
      </div>

      <div v-if="panel === 'run'" class="ev-panel" data-testid="evidence-run-panel">
        <label class="ev-label">
          Repository
          <select v-model="runRepo" aria-label="Validation repository">
            <option v-for="r in repos" :key="r.workspaceId" :value="r.workspaceId">{{ r.name }}</option>
          </select>
        </label>
        <fieldset v-if="allCriteria.length" class="ev-fieldset">
          <legend>Acceptance criteria this run evidences (optional now, or link after a pass)</legend>
          <label v-for="a in allCriteria" :key="a.key" class="ev-check">
            <input v-model="runCriteria" type="checkbox" :value="a.key" />
            <span><span class="ev-key">{{ a.key }}</span> {{ a.text }}</span>
          </label>
        </fieldset>
        <p class="ev-warn-text" data-testid="evidence-run-warning">
          Runs repository code with your user permissions. No sandbox; network and your home directory are
          accessible.
        </p>
        <div v-if="!declared" class="ev-hint">Reading nostd.yaml…</div>
        <template v-else>
          <div v-if="!declared.configFound" class="ev-hint">
            No nostd.yaml in this repository. Declare commands under <code>validation:</code>.
          </div>
          <div v-else-if="!declared.commands.length" class="ev-hint">No validation commands declared.</div>
          <ul v-else class="ev-list" data-testid="evidence-commands">
            <li v-for="c in declared.commands" :key="c.id" class="ev-cmd">
              <div class="ev-row">
                <span class="ev-key">{{ c.id }}</span>
                <code class="ev-argv" data-testid="evidence-argv">{{ formatArgv(c.run) }}</code>
              </div>
              <div class="ev-row">
                <span class="ev-meta">Timeout {{ c.timeoutS }} s · runs without a shell</span>
                <span v-if="!c.available" class="ev-meta">{{ c.run[0] }} not found</span>
                <button
                  type="button"
                  class="ev-btn primary"
                  :disabled="!!running || !c.available"
                  :data-testid="`evidence-run-${c.id}`"
                  @click="runCommand(c)"
                >
                  {{ running === c.id ? 'Running…' : 'Run' }}
                </button>
                <button v-if="running === c.id" type="button" class="ev-btn" @click="cancelRun">Cancel</button>
              </div>
            </li>
          </ul>
          <ul v-if="declared.rejected.length" class="ev-list ev-warn" aria-label="Rejected entries">
            <li v-for="(r, i) in declared.rejected" :key="i">Ignored: {{ r }}</li>
          </ul>
        </template>
        <div v-if="runResult" class="ev-result" data-testid="evidence-run-result">
          <div class="ev-row">
            <span class="ev-chip" :data-tone="runResult.result === 'pass' ? 'done' : 'danger'">
              {{ EVIDENCE_RESULT_LABEL[runResult.result] }}
            </span>
            <span class="ev-meta">
              <template v-if="runResult.timedOut">timed out</template>
              <template v-else-if="runResult.canceled">canceled</template>
              <template v-else>exit {{ runResult.exitCode }}</template>
              · {{ (runResult.durationMs / 1000).toFixed(1) }} s ·
              {{ runResult.location === 'repo_root' ? 'repository root' : 'run worktree' }}
            </span>
          </div>
          <pre class="ev-output" aria-label="Command output (redacted, last 64 KiB)">{{ runResult.output }}</pre>
          <template v-if="linkable">
            <div class="ev-hint">Not linked yet: pick the acceptance criteria this pass evidences.</div>
            <label v-for="a in allCriteria" :key="a.key" class="ev-check">
              <input v-model="linkCriteria" type="checkbox" :value="a.key" />
              <span><span class="ev-key">{{ a.key }}</span> {{ a.text }}</span>
            </label>
            <button
              type="button"
              class="ev-btn"
              :disabled="busy || !linkCriteria.length"
              data-testid="evidence-link"
              @click="linkAfterPass"
            >
              Link
            </button>
          </template>
        </div>
      </div>

      <div v-if="panel === 'manual'" class="ev-panel" data-testid="evidence-manual-panel">
        <label class="ev-label">
          Repository
          <select v-model="manualRepo" aria-label="Manual evidence repository">
            <option v-for="r in repos" :key="r.workspaceId" :value="r.workspaceId">{{ r.name }}</option>
          </select>
        </label>
        <fieldset class="ev-fieldset">
          <legend>Acceptance criteria</legend>
          <label v-for="a in allCriteria" :key="a.key" class="ev-check">
            <input v-model="manualCriteria" type="checkbox" :value="a.key" />
            <span><span class="ev-key">{{ a.key }}</span> {{ a.text }}</span>
          </label>
        </fieldset>
        <label class="ev-label">
          Result
          <select v-model="manualResult" aria-label="Manual result">
            <option value="pass">Pass</option>
            <option value="fail">Fail</option>
          </select>
        </label>
        <textarea
          v-model="manualNote"
          class="ev-input"
          rows="3"
          maxlength="2000"
          aria-label="What was checked (required)"
          placeholder="What was checked, and how (required)"
        />
        <button
          type="button"
          class="ev-btn primary"
          :disabled="busy || !canSaveManual"
          data-testid="evidence-manual-save"
          @click="saveManual"
        >
          Record manual evidence
        </button>
      </div>

      <div v-if="panel === 'waive'" class="ev-panel" data-testid="evidence-waive-panel">
        <select v-model="waiveTarget" aria-label="Waive target">
          <option value="">Choose a requirement or criterion</option>
          <option v-for="t in waiveTargets" :key="t.key" :value="t.key">{{ t.key }} {{ t.text }}</option>
        </select>
        <select v-model="waiveKind" aria-label="Waiver kind">
          <option value="waived">Waived (not verified, accepted)</option>
          <option value="not_applicable">Not applicable (left out of the total)</option>
        </select>
        <textarea
          v-model="waiveReason"
          class="ev-input"
          rows="2"
          maxlength="2000"
          aria-label="Reason (required)"
          placeholder="Reason (required)"
        />
        <button
          type="button"
          class="ev-btn primary"
          :disabled="busy || !waiveTarget || !waiveReason.trim()"
          data-testid="evidence-waive-save"
          @click="saveWaiver"
        >
          Record waiver
        </button>
      </div>

      <div v-if="error" class="ev-error" role="alert">{{ error }}</div>
      <div v-if="notice" class="ev-hint" role="status">{{ notice }}</div>

      <div v-if="!trace.coverage.requirements.length" class="ev-hint">No requirements in spec.md.</div>
      <ul class="ev-tree" aria-label="Requirements and acceptance criteria">
        <li v-for="r in trace.coverage.requirements" :key="r.key" class="ev-req" data-testid="evidence-req">
          <div class="ev-row">
            <span class="ev-key">{{ r.key }}</span>
            <span class="ev-text">{{ r.text }}</span>
            <span class="ev-chip" :data-tone="coverageTone(r.state)" :data-state="r.state" data-testid="evidence-req-state">
              <span aria-hidden="true">{{ COVERAGE_STATE_ICON[r.state] }}</span> {{ COVERAGE_STATE_LABEL[r.state] }}
            </span>
          </div>
          <ul class="ev-acs">
            <li v-for="c in r.criteria" :key="c.key" class="ev-ac">
              <div class="ev-row">
                <span class="ev-key">{{ c.key }}</span>
                <span class="ev-text">{{ c.text }}<template v-if="!c.mandatory"> (optional)</template></span>
                <span class="ev-chip" :data-tone="coverageTone(c.state)" :data-state="c.state">
                  <span aria-hidden="true">{{ COVERAGE_STATE_ICON[c.state] }}</span> {{ COVERAGE_STATE_LABEL[c.state] }}
                </span>
              </div>
              <div v-if="c.reason" class="ev-meta">{{ c.reason }}</div>
              <ul v-if="rowsFor(c).length" class="ev-rows">
                <li v-for="e in rowsFor(c)" :key="e.id" class="ev-meta" data-testid="evidence-row">
                  {{ EVIDENCE_KIND_LABEL[e.kind] }}{{ e.commandId ? ` ${e.commandId}` : "" }} ·
                  {{ EVIDENCE_RESULT_LABEL[e.result] }} · {{ repoName(e.repoId) }} · {{ when(e.observedMs) }} ·
                  <code :title="`tree ${e.treeId ?? 'none'}, spec ${e.specRevisionHash}`">{{ shortFingerprint(e.treeId, e.specRevisionHash) }}</code>
                  <template v-if="e.location"> · worktree</template>
                  <template v-if="e.note"> · {{ e.note }}</template>
                  <template v-if="e.unverifiedReason"> · {{ e.unverifiedReason }}</template>
                </li>
              </ul>
            </li>
            <li v-if="!r.criteria.length" class="ev-meta">No acceptance criteria; it cannot be verified.</li>
          </ul>
        </li>
      </ul>

      <template v-if="unlinked.length">
        <div class="ev-sub">Not linked to any acceptance criterion (verifies nothing)</div>
        <ul class="ev-rows">
          <li v-for="e in unlinked" :key="e.id" class="ev-meta">
            {{ EVIDENCE_KIND_LABEL[e.kind] }}{{ e.commandId ? ` ${e.commandId}` : "" }} ·
            {{ EVIDENCE_RESULT_LABEL[e.result] }} · {{ repoName(e.repoId) }} · {{ when(e.observedMs) }}
          </li>
        </ul>
      </template>

      <template v-if="trace.waivers.length">
        <div class="ev-sub">Waivers</div>
        <ul class="ev-rows" data-testid="evidence-waivers">
          <li v-for="w in trace.waivers" :key="w.id" class="ev-meta">
            {{ w.requirementKey ?? w.criterionKey }} ·
            {{ w.kind === 'waived' ? 'Waived' : 'Not applicable' }} · {{ w.reason }}
            <template v-if="w.specRevisionHash !== trace.specRevisionHash"> · for an older spec.md (not applied)</template>
          </li>
        </ul>
      </template>
    </template>
  </div>
</template>

<style scoped>
.ev {
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 12px;
  min-width: 0;
}
.ev-summary {
  font-weight: 600;
}
.ev-hint,
.ev-meta {
  margin: 0;
  color: var(--text-muted);
  font-size: 11px;
  overflow-wrap: anywhere;
}
.ev-error {
  color: var(--danger);
  font-size: 11.5px;
  white-space: pre-line;
}
.ev-actions,
.ev-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.ev-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11.5px;
  padding: 3px 8px;
  cursor: pointer;
}
.ev-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}
.ev-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.ev-btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}
.ev-panel {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-elevated);
}
.ev-label {
  display: flex;
  flex-direction: column;
  gap: 2px;
  color: var(--text-secondary);
  font-size: 11px;
}
.ev-fieldset {
  border: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}
.ev-fieldset legend {
  color: var(--text-secondary);
  font-size: 11px;
  margin-bottom: 2px;
}
.ev-check {
  display: flex;
  gap: 4px;
  align-items: baseline;
  overflow-wrap: anywhere;
}
.ev-input {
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
.ev-list,
.ev-tree,
.ev-acs,
.ev-rows {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 3px;
}
.ev-acs {
  padding-left: 14px;
}
.ev-rows {
  padding-left: 14px;
}
.ev-warn-text {
  margin: 0;
  color: var(--warn);
  font-size: 11px;
}
.ev-warn {
  color: var(--warn);
  font-size: 11px;
}
.ev-cmd,
.ev-req {
  padding: 3px 0;
}
.ev-key {
  flex: none;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 10.5px;
}
.ev-text {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.ev-argv {
  font-family: var(--font-mono);
  font-size: 11px;
  overflow-wrap: anywhere;
}
.ev-chip {
  flex: none;
  padding: 0 6px;
  border-radius: 9px;
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  font-size: 10.5px;
  line-height: 16px;
  white-space: nowrap;
}
.ev-chip[data-tone='done'] {
  color: var(--status-completed);
  border-color: color-mix(in srgb, var(--status-completed) 40%, transparent);
}
.ev-chip[data-tone='danger'] {
  color: var(--danger);
  border-color: color-mix(in srgb, var(--danger) 40%, transparent);
}
.ev-chip[data-tone='attention'] {
  color: var(--warn);
  border-color: color-mix(in srgb, var(--warn) 40%, transparent);
}
.ev-result {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.ev-output {
  margin: 0;
  max-height: 200px;
  overflow: auto;
  padding: 4px 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-input);
  font-family: var(--font-mono);
  font-size: 10.5px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
.ev-sub {
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
  margin-top: 4px;
}

.ev-btn:focus-visible,
.ev-input:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
