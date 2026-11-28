<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import type { ClarificationStatus, SpecState } from '../../ipc/types';
import { driftGet, exportSpec, formatIpcError, getSpec, saveSpecFile, traceabilityGet } from '../../ipc/client';
import type { DriftItem, DriftRemediation, TraceabilityView } from '../../ipc/types';
import DriftBanner from './DriftBanner.vue';
import { formatCoverageSummary } from '../../utils/traceability';
import SpecEvidenceTab from './SpecEvidenceTab.vue';
import { useSpecsStore } from '../../stores/specs';
import { useWorkspaceStore } from '../../stores/workspace';
import { renderMarkdownHtml } from '../../utils/markdown';
import { handleExternalLinkClick } from '../../utils/externalLinks';
import {
  SPEC_STATE_LABEL,
  detectLineEnding,
  exportFileName,
  isArtifactConflict,
  primarySpecLabel,
  primarySpecTransition,
  requirementRows,
  shortHash,
  specRepoName,
  specSlug,
  specStateTone,
  specTransitionLabel,
  toEditorText,
} from '../../utils/specs';
import { specSourceLabel } from '../../utils/speckit';
import { PLAN_STATE_LABEL, approvalLabel, planTemplate } from '../../utils/workflow';
import SpeckitImportDialog from './SpeckitImportDialog.vue';
import SpeckitAgentCommand from './SpeckitAgentCommand.vue';

const workspace = useWorkspaceStore();
const store = useSpecsStore();

const repos = computed(() => workspace.activeGroup?.repos ?? []);
const detail = computed(() => store.detail);

onMounted(() => void store.load());
watch(
  () => workspace.activeGroupId,
  () => {
    composing.value = false;
    void store.load();
  },
);

let searchTimer: number | undefined;
watch([() => store.query, () => store.stateFilter], () => {
  window.clearTimeout(searchTimer);
  searchTimer = window.setTimeout(() => void store.load(), 200);
});

// New spec form.
const composing = ref(false);
const title = ref('');
const homeRepo = ref('');
const busy = ref(false);

// Spec Kit import (SC-05): read-only discovery, then index in place.
const importing = ref(false);
function openImport(): void {
  store.detail = null;
  composing.value = false;
  importing.value = true;
}
// SC-13: insert a `/speckit.<cmd>` into an agent session's composer.
const agentCmdDetail = ref(false);
const agentCmdList = ref(false);
function onImported(): void {
  void store.load();
}

const isSpeckit = computed(() => detail.value?.sourceKind === 'speckit');
async function openInEditor(): Promise<void> {
  const d = detail.value;
  if (!d) return;
  try {
    await workspace.openRepoFile(d.homeRepoId, `${d.relDir}/spec.md`);
    workspace.setMode('editor');
  } catch (err) {
    store.error = formatIpcError(err);
  }
}

function openComposer(): void {
  store.detail = null;
  importing.value = false;
  composing.value = true;
  title.value = '';
  homeRepo.value = workspace.focusedRepoId ?? repos.value[0]?.workspaceId ?? '';
}
/** Opens a tab of the selected spec (drift actions from the task view). */
function openTab(t: 'overview' | 'evidence'): void {
  tab.value = t;
}

defineExpose({ openComposer, openTab });

async function run(op: () => Promise<unknown>): Promise<void> {
  if (busy.value) return;
  busy.value = true;
  try {
    await op();
  } finally {
    busy.value = false;
  }
}

function submit(): void {
  if (!title.value.trim() || !homeRepo.value) return;
  void run(async () => {
    const d = await store.create(homeRepo.value, title.value);
    if (d) {
      composing.value = false;
      tab.value = 'overview';
    }
  });
}

// Detail.
type Tab = 'overview' | 'requirements' | 'spec' | 'plan' | 'evidence' | 'history';
const tab = ref<Tab>('overview');

// SC-10 coverage (computed in Rust against disk now).
const trace = ref<TraceabilityView | null>(null);
const traceError = ref<string | null>(null);
async function refreshTrace(): Promise<void> {
  const d = detail.value;
  const ws = workspace.activeGroupId;
  if (!d || !ws) {
    trace.value = null;
    return;
  }
  try {
    const t = await traceabilityGet(ws, d.id);
    if (detail.value?.id !== d.id) return;
    trace.value = t;
    traceError.value = null;
  } catch (err) {
    trace.value = null;
    traceError.value = formatIpcError(err);
  }
}
// SC-11 drift (hash comparison in Rust; nothing is rewritten here).
const drift = ref<DriftItem[]>([]);
async function refreshDrift(): Promise<void> {
  const d = detail.value;
  const ws = workspace.activeGroupId;
  if (!d || !ws) {
    drift.value = [];
    return;
  }
  try {
    const items = await driftGet(ws, { specId: d.id });
    if (detail.value?.id === d.id) drift.value = items;
  } catch {
    drift.value = [];
  }
}
const DRIFT_ACTIONS: DriftRemediation[] = ['re_approve', 're_run_validation'];
function onDriftAction(a: DriftRemediation): void {
  tab.value = a === 're_run_validation' ? 'evidence' : 'overview';
}
watch(
  () => [detail.value?.id, detail.value?.currentRevision, detail.value?.updatedMs],
  (now, before) => {
    if (now[0] !== before?.[0]) {
      trace.value = null;
      drift.value = [];
    }
    void refreshTrace();
    void refreshDrift();
  },
  { immediate: true },
);
const specFile = computed(() => detail.value?.files.find((f) => f.file === 'spec.md') ?? null);
const rows = computed(() => (detail.value ? requirementRows(detail.value) : []));
const openQuestions = computed(
  () => detail.value?.clarifications.filter((q) => q.status === 'open' || q.status === 'blocking') ?? [],
);
const primary = computed(() =>
  detail.value ? primarySpecTransition(detail.value.state, detail.value.allowedTransitions) : null,
);
const secondary = computed(
  () => detail.value?.allowedTransitions.filter((t) => t !== primary.value && t !== 'archived') ?? [],
);

function onTransition(to: SpecState): void {
  void run(() => (to === 'archived' ? store.archive() : detail.value?.state === 'archived' ? store.restore() : store.transition(to)));
}

// Editor (plain textarea + sanitized preview). The draft stays local.
const draft = ref('');
const baseHash = ref<string | null>(null);
const preview = ref(false);
const conflictHash = ref<string | null | undefined>(undefined);
const confirmOverwrite = ref(false);
const editorBase = computed(() => toEditorText(specFile.value?.content ?? ''));
const dirty = computed(() => specFile.value !== null && draft.value !== editorBase.value);
/** Non-UTF-8 files cannot be saved without changing bytes: read-only. */
const readOnly = computed(
  () => !!detail.value?.archived || specFile.value?.utf8 === false || detail.value?.sourceKind === 'speckit',
);
const previewHtml = computed(() => (preview.value ? renderMarkdownHtml(draft.value) : ''));

function resetDraft(): void {
  draft.value = toEditorText(specFile.value?.content ?? '');
  baseHash.value = specFile.value?.hash ?? null;
  conflictHash.value = undefined;
  confirmOverwrite.value = false;
}

watch(
  () => detail.value?.id,
  () => {
    resetDraft();
    preview.value = false;
  },
  { immediate: true },
);

async function save(expected: string | null): Promise<void> {
  const ws = store.workspaceId;
  const d = detail.value;
  if (!ws || !d) return;
  await run(async () => {
    try {
      const ending = detectLineEnding(specFile.value?.content ?? '');
      const next = await saveSpecFile(ws, d.id, 'spec.md', draft.value, expected, ending);
      store.put(next);
      draft.value = toEditorText(next.files.find((f) => f.file === 'spec.md')?.content ?? draft.value);
      baseHash.value = next.files.find((f) => f.file === 'spec.md')?.hash ?? null;
      conflictHash.value = undefined;
      confirmOverwrite.value = false;
      store.error = null;
    } catch (err) {
      if (isArtifactConflict(err)) conflictHash.value = err.currentHash ?? null;
      else store.error = formatIpcError(err);
    }
  });
}

async function reloadFromDisk(): Promise<void> {
  const ws = store.workspaceId;
  const d = detail.value;
  if (!ws || !d) return;
  await run(async () => {
    store.put(await getSpec(ws, d.id));
    resetDraft();
  });
}

// Approvals (SC-06): bound to the hash of the file as loaded here.
const canApproveSpec = computed(() => {
  const d = detail.value;
  if (!d || d.archived || !specFile.value) return false;
  return d.sourceKind === 'speckit'
    ? ['draft', 'clarifying', 'awaiting_approval'].includes(d.state)
    : d.state === 'awaiting_approval';
});
const planFile = computed(() => detail.value?.files.find((f) => f.file === 'plan.md') ?? null);
const plan = computed(() => detail.value?.plan ?? null);
const canApprovePlan = computed(
  () =>
    detail.value?.state === 'approved' &&
    !!planFile.value &&
    !!plan.value &&
    ['draft', 'analyzing', 'awaiting_approval'].includes(plan.value.state) &&
    plan.value.contentHash === planFile.value.hash,
);
const hasPlanTab = computed(() => !!planFile.value || !!plan.value);

function onApproveSpec(): void {
  const h = specFile.value?.hash;
  if (h) void run(() => store.approve(h, null));
}
function onApprovePlan(): void {
  const h = planFile.value?.hash;
  if (h) void run(() => store.approvePlanRevision(h, null));
}

// Plan editor (plan.md through the same save path as spec.md).
const planDraft = ref('');
const planBase = computed(() => toEditorText(planFile.value?.content ?? ''));
const planDirty = computed(() => !!planFile.value && planDraft.value !== planBase.value);
const planReadOnly = computed(
  () => !!detail.value?.archived || isSpeckit.value || planFile.value?.utf8 === false,
);
watch(
  () => [detail.value?.id, planFile.value?.hash],
  () => {
    planDraft.value = toEditorText(planFile.value?.content ?? '');
  },
  { immediate: true },
);

async function savePlan(content: string, expected: string | null): Promise<void> {
  const ws = store.workspaceId;
  const d = detail.value;
  if (!ws || !d) return;
  await run(async () => {
    try {
      const ending = detectLineEnding(planFile.value?.content ?? specFile.value?.content ?? '');
      store.put(await saveSpecFile(ws, d.id, 'plan.md', content, expected, ending));
      store.error = null;
    } catch (err) {
      if (isArtifactConflict(err)) {
        store.error = 'plan.md changed on disk since it was loaded; it has been reloaded.';
        store.put(await getSpec(ws, d.id));
      } else store.error = formatIpcError(err);
    }
  });
}

function createPlan(): void {
  const d = detail.value;
  if (!d) return;
  void savePlan(planTemplate(d.specKey, d.title, specFile.value?.hash ?? null), null).then(() => {
    if (planFile.value) tab.value = 'plan';
  });
}

// Clarifications (answers are stored in nostd, not written to spec.md).
const answers = ref<Record<string, string>>({});
function setQuestion(key: string, status: ClarificationStatus): void {
  const a = answers.value[key]?.trim() || null;
  void run(() => store.setClarification(key, a, status));
}

async function doExport(): Promise<void> {
  const ws = store.workspaceId;
  const d = detail.value;
  if (!ws || !d) return;
  try {
    const x = await exportSpec(ws, d.id);
    for (const f of x.files) {
      const blob = new Blob([f.content], {
        type: f.name.endsWith('.json') ? 'application/json' : 'text/markdown;charset=utf-8',
      });
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = exportFileName(x.dirName, f.name);
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(url);
    }
    store.error = null;
  } catch (err) {
    store.error = formatIpcError(err);
  }
}

function when(ms: number): string {
  return new Date(ms).toLocaleString();
}
</script>

<template>
  <div class="specs" data-testid="specs-view">
    <div v-if="!workspace.activeGroupId" class="sp-hint">Open a workspace to manage specifications.</div>

    <template v-else-if="detail">
      <div class="sd" data-testid="spec-detail">
        <button type="button" class="sp-link" @click="store.clearSelection()">‹ All specs</button>
        <div class="sd-head">
          <span class="sp-key">{{ detail.specKey }}</span>
          <span v-if="isSpeckit" class="sp-chip" data-testid="spec-detail-source">Spec Kit</span>
          <span class="sp-chip" :data-tone="specStateTone(detail.state)" data-testid="spec-detail-state">
            {{ SPEC_STATE_LABEL[detail.state] }}
          </span>
        </div>
        <div class="sd-title">{{ detail.title }}</div>
        <div class="sp-meta">
          Revision {{ detail.currentRevision }} · {{ detail.homeRepoName ?? specRepoName(detail, repos) }} ·
          {{ detail.relDir }}
        </div>
        <div v-if="detail.speckit?.changedOnDisk" class="sd-banner" role="alert" data-testid="spec-speckit-changed">
          <span>Changed on disk since the import. Re-import to refresh the index.</span>
          <div class="sp-row">
            <button type="button" class="sp-btn" @click="openImport">Re-import…</button>
          </div>
        </div>
        <p v-if="isSpeckit" class="sp-hint" role="note" data-testid="spec-speckit-note">
          Imported from Spec Kit and read-only here. The files in the repository stay the source of truth; edit them
          in the Editor.
        </p>
        <div v-if="isSpeckit" class="sp-row">
          <button
            v-if="!agentCmdDetail"
            type="button"
            class="sp-btn"
            data-testid="speckit-agent-open"
            @click="agentCmdDetail = true"
          >
            Use in agent session…
          </button>
          <SpeckitAgentCommand v-else @close="agentCmdDetail = false" />
        </div>

        <div v-if="detail.staleReason" class="sd-banner" role="alert" data-testid="spec-stale">
          <span>Approval superseded: {{ detail.staleReason }}. Review the spec and approve it again.</span>
        </div>
        <div
          v-if="plan && (plan.state === 'stale' || (plan.state === 'draft' && plan.stateReason))"
          class="sd-banner"
          role="alert"
          data-testid="plan-stale"
        >
          <span>Plan r{{ plan.revision }} is {{ PLAN_STATE_LABEL[plan.state].toLowerCase() }}: {{ plan.stateReason }}.</span>
        </div>

        <DriftBanner :items="drift" :available="DRIFT_ACTIONS" @action="onDriftAction" />

        <div class="sd-actions" role="group" aria-label="Specification state">
          <button
            v-if="canApproveSpec"
            type="button"
            class="sp-btn primary"
            :disabled="busy"
            data-testid="spec-approve"
            :title="`Approve spec.md ${shortHash(specFile?.hash ?? '')}`"
            @click="onApproveSpec"
          >
            Approve spec
          </button>
          <button
            v-if="canApprovePlan"
            type="button"
            class="sp-btn primary"
            :disabled="busy"
            data-testid="plan-approve"
            @click="onApprovePlan"
          >
            Approve plan
          </button>
          <button
            v-if="!hasPlanTab && !isSpeckit && !detail.archived"
            type="button"
            class="sp-btn"
            :disabled="busy"
            data-testid="plan-create"
            @click="createPlan"
          >
            Create plan
          </button>
          <button
            v-if="primary"
            type="button"
            class="sp-btn primary"
            :disabled="busy"
            :data-testid="`spec-transition-${primary}`"
            @click="onTransition(primary)"
          >
            {{ primarySpecLabel(detail.state, primary) }}
          </button>
          <button
            v-for="to in secondary"
            :key="to"
            type="button"
            class="sp-btn"
            :disabled="busy"
            :data-testid="`spec-transition-${to}`"
            @click="onTransition(to)"
          >
            {{ specTransitionLabel(to) }}
          </button>
          <button
            v-if="detail.allowedTransitions.includes('archived')"
            type="button"
            class="sp-btn"
            :disabled="busy"
            data-testid="spec-archive"
            @click="onTransition('archived')"
          >
            Archive
          </button>
          <button v-if="isSpeckit" type="button" class="sp-btn" data-testid="spec-open-editor" @click="openInEditor">
            Open file in editor
          </button>
          <button v-else type="button" class="sp-btn" :disabled="busy" data-testid="spec-export" @click="doExport">
            Export
          </button>
        </div>
        <p v-if="canApproveSpec" class="sp-hint">
          Approving binds to this exact spec.md revision. Any later edit supersedes the approval.
        </p>

        <div class="sd-tabs" role="tablist" aria-label="Specification">
          <button
            v-for="t in hasPlanTab
              ? (['overview', 'requirements', 'spec', 'plan', 'evidence', 'history'] as const)
              : (['overview', 'requirements', 'spec', 'evidence', 'history'] as const)"
            :key="t"
            type="button"
            role="tab"
            class="sd-tab"
            :class="{ active: tab === t }"
            :aria-selected="tab === t"
            :data-testid="`spec-tab-${t}`"
            @click="tab = t"
          >
            {{ t === 'spec' ? 'Spec' : t[0].toUpperCase() + t.slice(1) }}
          </button>
        </div>

        <section v-if="tab === 'overview'" class="sd-section" data-testid="spec-overview">
          <div class="sp-meta">
            {{ detail.requirements.length }} requirements · {{ detail.acceptanceCriteria.length }} acceptance
            criteria · {{ openQuestions.length }} open questions
          </div>
          <div v-if="detail.linkedTasks.length" class="sp-meta">
            Tasks: {{ detail.linkedTasks.map((t) => t.stableKey).join(', ') }}
          </div>
          <div class="sp-meta" data-testid="spec-coverage-summary">
            {{ trace ? formatCoverageSummary(trace.coverage.summary) : traceError ? 'Coverage unavailable' : 'Coverage: loading…' }}
          </div>
          <div class="sd-sub">Diagnostics</div>
          <ul v-if="detail.diagnostics.length" class="sp-list" data-testid="spec-diagnostics">
            <li v-for="(d, i) in detail.diagnostics" :key="i" class="sd-diag">
              <span class="sp-chip" :data-tone="d.severity === 'warning' ? 'attention' : 'neutral'">
                {{ d.severity === 'warning' ? 'Warning' : 'Info' }}
              </span>
              <span class="sd-diag-text">
                <template v-if="d.line">Line {{ d.line }}: </template>{{ d.message }}
              </span>
            </li>
          </ul>
          <div v-else class="sp-hint">No problems found.</div>
          <div class="sd-sub">Open questions</div>
          <ul v-if="detail.clarifications.length" class="sp-list">
            <li v-for="q in detail.clarifications" :key="q.key" class="sd-q">
              <div class="sd-item">
                <span class="sp-key">{{ q.key }}</span>
                <span class="sd-item-text">{{ q.question }}</span>
                <span class="sp-chip">{{ q.status }}</span>
              </div>
              <div v-if="q.answer" class="sp-meta">
                Answer ({{ q.answerSource === 'file' ? 'in spec.md' : 'recorded in nostd' }}): {{ q.answer }}
              </div>
              <div v-if="!detail.archived && !isSpeckit" class="sd-q-edit">
                <input
                  v-if="q.answerSource !== 'file'"
                  v-model="answers[q.key]"
                  class="sp-input"
                  type="text"
                  maxlength="2000"
                  :aria-label="`Answer to ${q.key}`"
                  placeholder="Answer"
                />
                <div class="sp-row">
                  <button v-if="q.answerSource !== 'file'" type="button" class="sp-btn" :disabled="busy" @click="setQuestion(q.key, 'answered')">
                    Answer
                  </button>
                  <button type="button" class="sp-btn" :disabled="busy" @click="setQuestion(q.key, 'assumed')">
                    Assume
                  </button>
                  <button
                    v-if="q.answerSource !== 'file'"
                    type="button"
                    class="sp-btn"
                    :disabled="busy"
                    @click="setQuestion(q.key, q.status === 'blocking' ? 'open' : 'blocking')"
                  >
                    {{ q.status === 'blocking' ? 'Not blocking' : 'Blocking' }}
                  </button>
                </div>
              </div>
            </li>
          </ul>
          <div v-else class="sp-hint">No questions. Add `- Q-001: …` under "Assumptions and open questions".</div>
        </section>

        <section v-else-if="tab === 'requirements'" class="sd-section" data-testid="spec-requirements">
          <div v-if="!rows.length" class="sp-hint">No requirements. Add `- REQ-001: …` items in the Spec tab.</div>
          <div v-for="r in rows" :key="r.key" class="sd-req" data-testid="spec-req-row">
            <div class="sd-item">
              <span class="sp-key">{{ r.key }}</span>
              <span class="sd-item-text">{{ r.requirement?.text ?? 'Criteria without a known requirement' }}</span>
            </div>
            <ul v-if="r.criteria.length" class="sp-list sd-acs">
              <li v-for="a in r.criteria" :key="a.key" class="sd-item">
                <span class="sp-key">{{ a.key }}</span>
                <span class="sd-item-text">{{ a.text }}</span>
              </li>
            </ul>
            <div v-else-if="r.requirement" class="sp-meta">No acceptance criteria.</div>
          </div>
        </section>

        <section v-else-if="tab === 'spec'" class="sd-section" data-testid="spec-editor">
          <div v-if="conflictHash !== undefined" class="sd-banner" role="alert" data-testid="spec-conflict">
            <span>spec.md changed on disk since it was loaded.</span>
            <div class="sp-row">
              <button type="button" class="sp-btn" :disabled="busy" @click="reloadFromDisk">Reload from disk</button>
              <button v-if="!confirmOverwrite" type="button" class="sp-btn" @click="confirmOverwrite = true">
                Keep mine (overwrite)
              </button>
              <template v-else>
                <span>Overwrite the file on disk with your version?</span>
                <button type="button" class="sp-btn danger" :disabled="busy" data-testid="spec-overwrite-confirm" @click="save(conflictHash ?? null)">
                  Overwrite
                </button>
                <button type="button" class="sp-btn" @click="confirmOverwrite = false">Cancel</button>
              </template>
            </div>
          </div>
          <div v-if="!specFile" class="sp-hint">spec.md is not available.</div>
          <template v-else>
            <p v-if="specFile.utf8 === false" class="sp-hint" role="note" data-testid="spec-readonly">
              spec.md is not valid UTF-8, so it is read-only here. Edit it outside nostd.
            </p>
            <div class="sp-row">
              <button type="button" class="sp-btn" :aria-pressed="!preview" @click="preview = false">
                {{ isSpeckit ? 'Raw' : 'Edit' }}
              </button>
              <button type="button" class="sp-btn" :aria-pressed="preview" @click="preview = true">Preview</button>
              <button
                v-if="!isSpeckit"
                type="button"
                class="sp-btn primary"
                :disabled="busy || !dirty || readOnly"
                data-testid="spec-save"
                @click="save(baseHash)"
              >
                Save
              </button>
              <span v-if="dirty" class="sp-meta">Unsaved changes</span>
            </div>
            <textarea
              v-if="!preview"
              v-model="draft"
              class="sp-input sd-editor"
              rows="22"
              spellcheck="false"
              aria-label="spec.md"
              data-testid="spec-textarea"
              :readonly="readOnly"
            />
            <!-- renderMarkdownHtml escapes all HTML; links open externally. -->
            <div v-else class="md-body sd-preview" @click="handleExternalLinkClick" v-html="previewHtml" />
          </template>
        </section>

        <section v-else-if="tab === 'plan'" class="sd-section" data-testid="spec-plan">
          <div class="sp-meta" data-testid="plan-state">
            <template v-if="plan">
              Plan r{{ plan.revision }} · {{ PLAN_STATE_LABEL[plan.state] }} · written against spec.md
              <code :title="plan.specRevisionHash">{{ shortHash(plan.specRevisionHash) }}</code>
            </template>
            <template v-else>plan.md is not indexed yet.</template>
          </div>
          <p v-if="plan && plan.state !== 'approved' && detail.state !== 'approved'" class="sp-hint">
            Approve the spec first; the plan is then approved against that exact spec revision.
          </p>
          <div v-if="!planFile" class="sp-hint">plan.md is not in the folder.</div>
          <template v-else>
            <div class="sp-row">
              <button
                v-if="!planReadOnly"
                type="button"
                class="sp-btn primary"
                :disabled="busy || !planDirty"
                data-testid="plan-save"
                @click="savePlan(planDraft, planFile.hash)"
              >
                Save
              </button>
              <span v-if="planDirty" class="sp-meta">Unsaved changes</span>
            </div>
            <textarea
              v-model="planDraft"
              class="sp-input sd-editor"
              rows="18"
              spellcheck="false"
              aria-label="plan.md"
              data-testid="plan-textarea"
              :readonly="planReadOnly"
            />
          </template>
        </section>

        <section v-else-if="tab === 'evidence'" class="sd-section">
          <SpecEvidenceTab :spec="detail" :trace="trace" :load-error="traceError" @refresh="refreshTrace" />
        </section>

        <section v-else class="sd-section" data-testid="spec-history">
          <div class="sd-sub">Approvals</div>
          <ul v-if="detail.approvals.length" class="sp-list" data-testid="spec-approvals">
            <li v-for="a in detail.approvals" :key="a.id" class="sd-rev">
              <div class="sd-item">
                <span class="sd-item-text">{{ approvalLabel(a) }}</span>
              </div>
              <div class="sp-meta">
                <code :title="a.fingerprint">{{ shortHash(a.fingerprint) }}</code> · {{ when(a.decidedMs) }}
                <template v-if="a.note"> · {{ a.note }}</template>
              </div>
              <div v-if="a.supersededMs" class="sp-meta">
                Superseded {{ when(a.supersededMs) }}<template v-if="a.supersededReason">: {{ a.supersededReason }}</template>
              </div>
            </li>
          </ul>
          <div v-else class="sp-hint">No approvals yet.</div>
          <div class="sd-sub">Revisions</div>
          <ul v-if="detail.revisions.length" class="sp-list">
            <li v-for="r in detail.revisions" :key="r.revision" class="sd-rev">
              <div class="sd-item">
                <span class="sp-key">r{{ r.revision }}</span>
                <span class="sd-item-text">{{ r.file }} · {{ r.note ?? '' }}</span>
              </div>
              <div class="sp-meta">
                <code :title="r.sha256">{{ shortHash(r.sha256) }}</code> · {{ when(r.createdMs) }}
              </div>
            </li>
          </ul>
          <div v-else class="sp-hint">No revisions yet.</div>
        </section>
      </div>
    </template>

    <template v-else>
      <div v-if="composing" class="sp-form" data-testid="spec-new-form">
        <input
          v-model="title"
          class="sp-input"
          type="text"
          maxlength="200"
          placeholder="Title"
          aria-label="Spec title"
          @keydown.enter.prevent="submit"
        />
        <select v-model="homeRepo" class="sp-input" aria-label="Home repository">
          <option v-for="r in repos" :key="r.workspaceId" :value="r.workspaceId">{{ r.name }}</option>
        </select>
        <div class="sp-meta">Folder: .nostd/specs/SPEC-NNN-{{ specSlug(title) }}</div>
        <div class="sp-row">
          <button
            type="button"
            class="sp-btn primary"
            :disabled="busy || !title.trim() || !homeRepo"
            data-testid="spec-create"
            @click="submit"
          >
            Create spec
          </button>
          <button type="button" class="sp-btn" @click="composing = false">Cancel</button>
        </div>
      </div>
      <SpeckitImportDialog
        v-else-if="importing"
        :workspace-id="workspace.activeGroupId ?? ''"
        @close="importing = false"
        @imported="onImported"
      />
      <div v-else class="sp-row">
        <button type="button" class="sp-new" data-testid="spec-new" @click="openComposer">+ New spec</button>
        <button type="button" class="sp-btn" data-testid="speckit-open" @click="openImport">Import from Spec Kit</button>
        <button
          v-if="store.specs.some((s) => s.sourceKind === 'speckit')"
          type="button"
          class="sp-btn"
          data-testid="speckit-agent-open-list"
          @click="agentCmdList = !agentCmdList"
        >
          Use in agent session…
        </button>
      </div>
      <SpeckitAgentCommand v-if="agentCmdList && !importing && !composing" @close="agentCmdList = false" />

      <div class="sp-row sp-filters">
        <input v-model="store.query" class="sp-input" type="search" placeholder="Search specs" aria-label="Search specs" />
        <select v-model="store.stateFilter" class="sp-input" aria-label="State filter">
          <option value="">All active</option>
          <option v-for="(label, s) in SPEC_STATE_LABEL" :key="s" :value="s">{{ label }}</option>
        </select>
      </div>

      <ul v-if="store.specs.length" class="sp-list" aria-label="Specifications">
        <li v-for="s in store.specs" :key="s.id">
          <button type="button" class="sp-rowbtn" data-testid="spec-row" @click="store.select(s.id); tab = 'overview'">
            <span class="sd-item">
              <span class="sp-key">{{ s.specKey }}</span>
              <span class="sd-item-text">{{ s.title }}</span>
              <span v-if="specSourceLabel(s)" class="sp-chip" data-testid="spec-source">{{ specSourceLabel(s) }}</span>
              <span class="sp-chip" :data-tone="specStateTone(s.state)" data-testid="spec-state">
                {{ SPEC_STATE_LABEL[s.state] }}
              </span>
            </span>
            <span class="sp-meta">
              {{ specRepoName(s, repos) }} · {{ s.requirementCount }} req · {{ s.openQuestionCount }} open
              <template v-if="s.missing"> · folder missing</template>
            </span>
          </button>
        </li>
      </ul>
      <div v-else-if="!store.loading && !composing && !importing" class="sp-hint">No specifications found.</div>
      <button v-if="store.nextOffset !== null" type="button" class="sp-link" @click="store.loadMore()">
        Show more ({{ store.total - store.specs.length }})
      </button>
    </template>

    <p v-if="store.error" class="sp-error" role="alert">{{ store.error }}</p>
  </div>
</template>

<style scoped>
.specs {
  display: flex;
  flex-direction: column;
  gap: 8px;
  font-size: 12px;
  color: var(--text-primary);
  min-width: 0;
}
.sp-hint {
  margin: 0;
  color: var(--text-secondary);
  font-size: 11.5px;
}
.sp-error {
  margin: 0;
  color: var(--danger);
  font-size: 11.5px;
}
.sp-new,
.sp-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11.5px;
  padding: 4px 8px;
  cursor: pointer;
}
.sp-new {
  text-align: left;
  color: var(--text-secondary);
}
.sp-new:hover,
.sp-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}
.sp-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.sp-btn[aria-pressed='true'] {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}
.sp-btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}
.sp-btn.danger {
  color: var(--danger);
  border-color: var(--danger);
}
.sp-link {
  align-self: flex-start;
  background: none;
  border: none;
  padding: 0;
  color: var(--text-secondary);
  font-size: 11.5px;
  cursor: pointer;
  text-decoration: underline;
}
.sp-form,
.sd-q-edit {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.sp-input {
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  padding: 4px 6px;
}
.sp-row {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
  align-items: center;
}
.sp-filters {
  flex-wrap: nowrap;
}
.sp-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.sp-rowbtn {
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
.sp-rowbtn:hover,
.sp-rowbtn:focus-visible {
  background: var(--bg-hover);
}
.sd-item,
.sd-head {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.sd-head {
  justify-content: space-between;
}
.sp-key {
  flex: none;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 10.5px;
}
.sd-item-text {
  flex: 1;
  min-width: 0;
  overflow-wrap: anywhere;
}
.sp-meta {
  color: var(--text-muted);
  font-size: 11px;
  overflow-wrap: anywhere;
}
.sp-chip {
  flex: none;
  padding: 0 6px;
  border-radius: 9px;
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  font-size: 10.5px;
  line-height: 16px;
  white-space: nowrap;
}
.sp-chip[data-tone='active'] {
  color: var(--status-running);
  border-color: color-mix(in srgb, var(--status-running) 40%, transparent);
}
.sp-chip[data-tone='attention'] {
  color: var(--status-awaiting);
  border-color: color-mix(in srgb, var(--status-awaiting) 40%, transparent);
}
.sp-chip[data-tone='done'] {
  color: var(--status-completed);
  border-color: color-mix(in srgb, var(--status-completed) 40%, transparent);
}
.sd {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}
.sd-title {
  font-weight: 600;
  overflow-wrap: anywhere;
}
.sd-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}
.sd-tabs {
  display: flex;
  gap: 10px;
  border-bottom: 1px solid var(--border-subtle);
}
.sd-tab {
  padding: 4px 0;
  border: none;
  background: none;
  color: var(--text-muted);
  font: inherit;
  cursor: pointer;
}
.sd-tab.active,
.sd-tab:hover {
  color: var(--text-primary);
}
.sd-tab.active {
  text-decoration: underline;
  text-underline-offset: 4px;
}
.sd-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
  min-width: 0;
}
.sd-sub {
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
  padding-top: 4px;
}
.sd-diag,
.sd-q,
.sd-rev,
.sd-req {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 3px 0;
}
.sd-diag {
  flex-direction: row;
  align-items: flex-start;
  gap: 6px;
}
.sd-diag-text {
  min-width: 0;
  overflow-wrap: anywhere;
}
.sd-acs {
  padding-left: 12px;
}
.sd-editor {
  font-family: var(--font-mono);
  font-size: 11.5px;
  resize: vertical;
}
.sd-preview {
  min-width: 0;
  overflow-wrap: anywhere;
}
.sd-banner {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 6px;
  border: 1px solid var(--warn);
  border-radius: 5px;
  background: color-mix(in srgb, var(--warn) 10%, transparent);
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
