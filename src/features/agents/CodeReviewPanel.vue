<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { AgentProviderId, ReviewDepth, ReviewDiffScope, ReviewFinding } from '../../ipc/types';
import type { ReviewRun } from '../../stores/review';
import { REVIEW_DEPTH_LABELS, type ReviewerChoice } from '../../utils/codeReview';
import {
  coverageRows,
  formatDuration,
  groupFindings,
  lifecycleMeta,
  openSeverityCounts,
  primaryReviewAction,
  reviewLifecycle,
  sourceSessionNotice,
  type ReviewActionId,
} from '../../utils/reviewLifecycle';

const props = defineProps<{
  run: ReviewRun | null;
  /** The previous round of the same review chain (for resolved findings). */
  previousRun: ReviewRun | null;
  /** Fingerprint of the reviewed session's change set now; null when unknown. */
  currentTreeId: string | null;
  /** The open chat is the session whose changes were (or would be) reviewed. */
  viewingSource: boolean;
  /** The reviewed session is still open. */
  sourceOpen: boolean;
  /** The workspace folder is a Git repository (reviews diff with Git). */
  gitAvailable: boolean;
  defaultDepth: ReviewDepth;
  strategyLabel: string;
  /** Resolved reviewer, e.g. "Claude · opus". */
  providerLabel: string;
  reviewerChoice: ReviewerChoice;
  reviewerOptions: { id: AgentProviderId; label: string }[];
  /** "uses your plan's quota" etc. for the resolved reviewer. */
  reviewerBillingNote: string;
  canStart: boolean;
  starting: boolean;
  error: string | null;
  /** True while the reviewer session's turn is still streaming. */
  reviewerBusy: boolean;
  /** Active session is billed as metered API, so the auto-fix loop may run. */
  autoFixEligible: boolean;
  autoFixEnabled: boolean;
  autoFixRounds: number;
  maxAutoFixRounds: number;
  loopActive: boolean;
  /** Why approval is unavailable; null when the user may approve and commit. */
  approvalBlocker: string | null;
  defaultCommitMessage: string;
  committing: boolean;
  defaultPullBase: string;
  defaultPullBody: string;
  publishing: boolean;
}>();

const emit = defineEmits<{
  start: [scope: ReviewDiffScope, depth: ReviewDepth];
  cancel: [reviewSessionId: string];
  openSession: [sessionId: string];
  openFile: [file: string, line: number | null];
  dismiss: [findingIds: string[], reason: string];
  resolve: [findingId: string];
  /** SC-14: propose the finding as a convention (pending until approved). */
  remember: [finding: ReviewFinding];
  fix: [];
  setAutoFix: [enabled: boolean, rounds: number];
  stopLoop: [chainId: string];
  approve: [message: string];
  setReviewer: [choice: ReviewerChoice];
  publish: [opts: { base: string; title: string; body: string; draft: boolean }];
  openUrl: [url: string];
}>();

// --- Derived state -----------------------------------------------------------

const groups = computed(() => groupFindings(props.run, props.previousRun));
const state = computed(() =>
  reviewLifecycle({ run: props.run, openCount: groups.value.open.length, currentTreeId: props.currentTreeId }),
);
const meta = computed(() => lifecycleMeta(state.value, props.run));
const actionCtx = computed(() => ({
  isPull: !!props.run?.pull,
  viewingSource: props.viewingSource,
  sourceOpen: props.sourceOpen,
  pullUrl: props.run?.approval?.pullUrl ?? null,
}));
const primary = computed(() =>
  state.value === 'notReviewed' && !props.gitAvailable ? null : primaryReviewAction(state.value, actionCtx.value),
);
const sourceNotice = computed(() => (props.run ? sourceSessionNotice(state.value, actionCtx.value) : null));
const counts = computed(() => openSeverityCounts(groups.value.open));
const report = computed(() => props.run?.report ?? null);
const coverage = computed(() =>
  report.value && !report.value.parseError
    ? coverageRows(report.value.categories, report.value.findings, groups.value.open)
    : [],
);
const elapsed = computed(() => {
  const r = props.run;
  return r?.finishedAt ? formatDuration(r.finishedAt - r.startedAt) : '';
});
const subline = computed(() => {
  const r = props.run;
  if (!r) return '';
  const depth = `${REVIEW_DEPTH_LABELS[r.depth].label} review`;
  return r.pull ? `${depth} · Pull request #${r.pull.number}` : `${depth} · Round ${r.round}`;
});
const hasReport = computed(() => !!report.value && !report.value.parseError);
const showApproval = computed(
  () => hasReport.value && !props.run?.pull && state.value !== 'changesRequested',
);
/** Commit message is editable only where "Approve & commit" is the action. */
const showCommitForm = computed(() => primary.value?.id === 'approve');
const primaryDisabled = computed(() => {
  const id = primary.value?.id;
  if (id === 'approve') return !!props.approvalBlocker || props.committing || !commitMessage.value.trim();
  if (id === 'run' || id === 'rerun' || id === 'retry') return !props.canStart || props.starting;
  return false;
});
const primaryLabel = computed(() => {
  const p = primary.value;
  if (!p) return '';
  if (p.id === 'approve' && props.committing) return 'Committing…';
  if ((p.id === 'run' || p.id === 'rerun' || p.id === 'retry') && props.starting) return 'Preparing review…';
  return p.label;
});
const showReviewAgain = computed(
  () =>
    !!props.run &&
    !props.run.pull &&
    props.viewingSource &&
    state.value !== 'reviewing' &&
    primary.value?.id !== 'rerun' &&
    primary.value?.id !== 'retry',
);

// --- Local form state --------------------------------------------------------

const scope = ref<ReviewDiffScope>('workingTree');
const depth = ref<ReviewDepth>(props.defaultDepth);
watch(
  () => props.defaultDepth,
  (d) => (depth.value = d),
);

const reviewerModel = ref(props.reviewerChoice.model === 'default' ? '' : props.reviewerChoice.model);
watch(
  () => props.reviewerChoice,
  (c) => (reviewerModel.value = c.model === 'default' ? '' : c.model),
);
function setReviewerProvider(provider: string): void {
  emit('setReviewer', {
    provider: provider as ReviewerChoice['provider'],
    model: provider === 'same' ? 'default' : reviewerModel.value || 'default',
  });
}
function commitReviewerModel(): void {
  if (props.reviewerChoice.provider === 'same') return;
  emit('setReviewer', { provider: props.reviewerChoice.provider, model: reviewerModel.value || 'default' });
}

const commitMessage = ref(props.defaultCommitMessage);
watch(
  () => [props.run?.reviewSessionId, props.defaultCommitMessage] as const,
  ([, msg]) => (commitMessage.value = msg),
);

const pullBase = ref(props.defaultPullBase);
const pullTitle = ref('');
const pullBody = ref(props.defaultPullBody);
const pullDraft = ref(false);
watch(
  () => [props.run?.reviewSessionId, props.run?.approval?.sha, props.defaultPullBase, props.defaultPullBody] as const,
  () => {
    pullBase.value = props.defaultPullBase;
    pullBody.value = props.defaultPullBody;
    pullTitle.value = (props.run?.approval?.message ?? '').split('\n')[0].slice(0, 256);
  },
  { immediate: true },
);

const expanded = ref<string | null>(null);
const dismissingId = ref<string | null>(null);
const DISMISS_REASONS = ['False positive', "Won't fix", 'Out of scope'] as const;

function toggleFinding(id: string): void {
  expanded.value = expanded.value === id ? null : id;
  dismissingId.value = null;
}

function dismissOne(id: string, reason: string): void {
  dismissingId.value = null;
  emit('dismiss', [id], reason);
}

function start(): void {
  emit('start', scope.value, depth.value);
}

/** Retry or re-review the same change set the same way it was reviewed. */
function startAgain(): void {
  const r = props.run;
  if (r && r.scope !== 'branch') emit('start', r.scope, r.depth);
  else start();
}

function runPrimary(id: ReviewActionId): void {
  const r = props.run;
  switch (id) {
    case 'run':
      start();
      break;
    case 'rerun':
    case 'retry':
      startAgain();
      break;
    case 'cancel':
      if (r) emit('cancel', r.reviewSessionId);
      break;
    case 'fix':
      emit('fix');
      break;
    case 'approve':
      emit('approve', commitMessage.value);
      break;
    case 'openSource':
      if (r) emit('openSession', r.sourceSessionId);
      break;
    case 'openReview':
      if (r) emit('openSession', r.reviewSessionId);
      break;
    case 'openPull':
      if (r?.approval?.pullUrl) emit('openUrl', r.approval.pullUrl);
      break;
  }
}
</script>

<template>
  <section class="rv" role="region" aria-label="Code review" :data-state="state">
    <!-- Status -->
    <header class="rv-status" :class="`tone-${meta.tone}`">
      <span class="rv-status-icon" aria-hidden="true">
        <svg v-if="state === 'reviewing'" viewBox="0 0 16 16" width="14" height="14">
          <path
            d="M8 1.5v2.5M8 12v2.5M1.5 8H4M12 8h2.5M3.4 3.4l1.8 1.8M10.8 10.8l1.8 1.8M3.4 12.6l1.8-1.8M10.8 5.2l1.8-1.8"
            fill="none"
            stroke="currentColor"
            stroke-width="1.4"
            stroke-linecap="round"
          />
        </svg>
        <svg v-else-if="state === 'changesRequested'" viewBox="0 0 16 16" width="14" height="14">
          <path d="M8 2.2l6 10.6H2z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
          <path d="M8 6.5v3M8 11.2v.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
        </svg>
        <svg v-else-if="state === 'readyForApproval'" viewBox="0 0 16 16" width="14" height="14">
          <path d="M8 1.8l5 2v4c0 3.1-2.1 5.3-5 6.4-2.9-1.1-5-3.3-5-6.4v-4z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
          <path d="M5.7 8.1l1.6 1.6 3-3.2" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <svg v-else-if="state === 'outdated'" viewBox="0 0 16 16" width="14" height="14">
          <path d="M13 6.2A5.2 5.2 0 0 0 3.4 5M3 9.8A5.2 5.2 0 0 0 12.6 11M3.2 2.6V5h2.4M12.8 13.4V11h-2.4" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <svg v-else-if="state === 'committed'" viewBox="0 0 16 16" width="14" height="14">
          <circle cx="8" cy="8" r="2.4" fill="none" stroke="currentColor" stroke-width="1.4" />
          <path d="M1.5 8h4.1M10.4 8h4.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
        </svg>
        <svg v-else-if="state === 'failed'" viewBox="0 0 16 16" width="14" height="14">
          <circle cx="8" cy="8" r="6.3" fill="none" stroke="currentColor" stroke-width="1.3" />
          <path d="M8 4.8v3.8M8 11v.1" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
        </svg>
        <svg v-else viewBox="0 0 16 16" width="14" height="14">
          <circle cx="8" cy="8" r="5.5" fill="currentColor" />
        </svg>
      </span>
      <div class="rv-status-text">
        <div class="rv-status-line">
          <span class="rv-status-title">{{ meta.title }}</span>
          <span v-if="elapsed" class="rv-time mono">{{ elapsed }}</span>
        </div>
        <div class="rv-status-sub">{{ run ? subline : 'Independent code review' }}</div>
        <p class="rv-status-desc" :class="{ 'is-error': state === 'failed' && run?.outcome !== 'cancelled' }">
          {{ meta.description }}
        </p>
      </div>
    </header>

    <p v-if="run?.policy && hasReport" class="rv-muted" data-testid="review-policy">
      Repo policy:
      <template v-if="run.policy.minSeverity">{{ run.policy.minSeverity }} and above</template>
      <template v-else>all severities</template>
      <template v-if="run.policy.exclude.length">
        · {{ run.policy.exclude.length }} excluded path{{ run.policy.exclude.length === 1 ? '' : 's' }}</template>
      <template v-if="run.policy.requireHumanApproval"> · human approval required</template>
    </p>

    <div v-if="run && run.autoFixRounds > 0" class="rv-loop">
      <span>
        Auto-fix · review {{ run.round }} of {{ run.autoFixRounds + 1 }}
        <template v-if="run.loopEnded"> · {{ run.loopEnded }}</template>
      </span>
      <button v-if="loopActive" type="button" class="rv-link" @click="emit('stopLoop', run.chainId)">
        Stop
      </button>
    </div>

    <!-- Not reviewed: set up a review -->
    <section v-if="state === 'notReviewed'" class="rv-section" aria-label="Review setup">
      <p v-if="!gitAvailable" class="rv-info" data-testid="review-no-git">
        Reviews compare your changes with Git, and this folder isn't a Git repository.
      </p>
      <template v-else>
        <p class="rv-text">
          Starts a separate, read-only {{ providerLabel }} session that reviews this session's changes
          against your original request, project instructions and test results. The reviewer
          {{ reviewerBillingNote }}<template v-if="!autoFixEligible"> and only runs when you click</template>.
        </p>
        <div class="rv-fields">
          <label class="rv-field">
            <span>Reviewer</span>
            <select
              :value="reviewerChoice.provider"
              aria-label="Reviewer provider"
              @change="setReviewerProvider(($event.target as HTMLSelectElement).value)"
            >
              <option value="same">Same as this session</option>
              <option v-for="o in reviewerOptions" :key="o.id" :value="o.id">{{ o.label }}</option>
            </select>
          </label>
          <label v-if="reviewerChoice.provider !== 'same'" class="rv-field">
            <span>Model</span>
            <input
              v-model="reviewerModel"
              type="text"
              placeholder="Provider default"
              aria-label="Reviewer model"
              spellcheck="false"
              @change="commitReviewerModel"
            />
          </label>
          <label class="rv-field">
            <span>Changes</span>
            <select v-model="scope" aria-label="Changes to review">
              <option value="workingTree">All uncommitted</option>
              <option value="staged">Staged only</option>
            </select>
          </label>
          <label class="rv-field">
            <span>Depth</span>
            <select v-model="depth" aria-label="Review depth">
              <option v-for="(m, key) in REVIEW_DEPTH_LABELS" :key="key" :value="key">
                {{ m.label }} — {{ m.hint }}
              </option>
            </select>
          </label>
        </div>
        <p class="rv-muted">Reviewer and default depth are saved for the {{ strategyLabel }} strategy.</p>
        <div v-if="autoFixEligible" class="rv-auto">
          <label class="rv-check">
            <input
              type="checkbox"
              :checked="autoFixEnabled"
              aria-label="Auto-fix and re-review"
              @change="emit('setAutoFix', ($event.target as HTMLInputElement).checked, autoFixRounds)"
            />
            Auto-fix and re-review
          </label>
          <select
            :value="autoFixRounds"
            :disabled="!autoFixEnabled"
            aria-label="Maximum fix rounds"
            @change="emit('setAutoFix', autoFixEnabled, Number(($event.target as HTMLSelectElement).value))"
          >
            <option v-for="n in maxAutoFixRounds" :key="n" :value="n">
              up to {{ n }} round{{ n === 1 ? '' : 's' }}
            </option>
          </select>
          <p class="rv-muted">
            Metered API: each round sends the findings back for a fix, then reviews again. Every round
            costs tokens; it stops when the review is clean or the cap is reached.
          </p>
        </div>
        <p v-else class="rv-muted">
          Fixes are sent one round per click. The automatic loop is available only for metered API
          providers.
        </p>
        <p v-if="!canStart && viewingSource" class="rv-muted">Open an agent session with changes to review.</p>
      </template>
    </section>

    <!-- Reviewing -->
    <p v-else-if="state === 'reviewing' && run" class="rv-text">
      Reviewing {{ run.files.length }} file{{ run.files.length === 1 ? '' : 's' }}
      <template v-if="run.branch"> on <code>{{ run.branch }}</code></template>.
      Any action the reviewer tries will ask for your approval.
      <template v-if="!reviewerBusy"> Open the review session to collect its result.</template>
    </p>

    <!-- Findings and coverage (any finished review with a readable report) -->
    <template v-if="hasReport && report && run">
      <section class="rv-section" aria-label="Findings">
        <div class="rv-section-head">
          <span class="rv-section-title">Open findings</span>
          <span class="rv-muted">
            <template v-if="groups.resolved.length">{{ groups.resolved.length }} resolved · </template>{{ groups.dismissed.length }} dismissed
          </span>
        </div>
        <div class="rv-counts" aria-label="Open findings by severity">
          <div
            v-for="sev in ['critical', 'high', 'medium', 'low'] as const"
            :key="sev"
            class="rv-count"
            :class="[`sev-${sev}`, { zero: counts[sev] === 0 }]"
          >
            <span class="rv-count-n">{{ counts[sev] }}</span>
            <span class="rv-count-l">{{ sev[0].toUpperCase() + sev.slice(1) }}</span>
          </div>
        </div>
        <p v-if="!groups.open.length" class="rv-ok">
          No open findings
          <span class="rv-muted"> · no findings does not guarantee the absence of defects</span>
        </p>
        <p v-if="groups.belowThreshold.length" class="rv-muted">
          {{ groups.belowThreshold.length }} finding{{ groups.belowThreshold.length === 1 ? '' : 's' }}
          below the repo's minimum severity not counted.
        </p>

        <ul v-if="groups.open.length" class="rv-findings">
          <li v-for="f in groups.open" :key="f.id" class="rv-finding">
            <button
              type="button"
              class="rv-finding-head"
              :aria-expanded="expanded === f.id"
              @click="toggleFinding(f.id)"
            >
              <span class="rv-sev-dot" :class="`sev-${f.severity}`" aria-hidden="true" />
              <span class="rv-finding-title">{{ f.title }}</span>
              <span
                v-for="rid in f.requirementIds ?? []"
                :key="rid"
                class="rv-req-chip"
                data-testid="review-finding-req"
                :title="`About requirement ${rid} of the approved spec`"
              >{{ rid }}</span>
              <span class="rv-finding-sev" :class="`sev-${f.severity}`">{{ f.severity }}</span>
            </button>
            <div v-if="expanded === f.id" class="rv-finding-body">
              <button
                v-if="f.file"
                type="button"
                class="rv-loc mono"
                title="Open in editor"
                @click="emit('openFile', f.file, f.line)"
              >
                {{ f.file }}{{ f.line ? `:${f.line}` : '' }}
              </button>
              <p v-if="f.detail" class="rv-text">{{ f.detail }}</p>
              <p v-if="f.suggestion" class="rv-text"><strong>Fix:</strong> {{ f.suggestion }}</p>
              <div v-if="dismissingId === f.id" class="rv-reasons" role="group" aria-label="Dismiss reason">
                <span class="rv-muted">Dismiss as</span>
                <button
                  v-for="reason in DISMISS_REASONS"
                  :key="reason"
                  type="button"
                  class="rv-chip"
                  @click="dismissOne(f.id, reason)"
                >
                  {{ reason }}
                </button>
              </div>
              <div v-else class="rv-finding-actions">
                <button
                  type="button"
                  class="rv-link"
                  data-testid="review-finding-resolve"
                  title="Mark this finding as fixed"
                  @click="emit('resolve', f.id)"
                >
                  Resolved
                </button>
                <button type="button" class="rv-link" @click="dismissingId = f.id">Dismiss</button>
                <button
                  type="button"
                  class="rv-link"
                  data-testid="review-finding-remember"
                  title="Propose as engineering memory; it is used only after you approve it"
                  @click="emit('remember', f)"
                >
                  Remember as convention
                </button>
              </div>
            </div>
          </li>
        </ul>
        <button
          v-if="groups.open.length > 1"
          type="button"
          class="rv-link"
          @click="emit('dismiss', groups.open.map((f) => f.id), 'Dismissed all at once')"
        >
          Dismiss all
        </button>
      </section>

      <section class="rv-section" aria-label="Review summary">
        <span class="rv-section-title">Review summary</span>
        <p v-if="report.summary" class="rv-text">{{ report.summary }}</p>
        <p v-if="run.taskLink" class="rv-muted" data-testid="review-task-link">
          Reviewed against the approved requirements {{ run.taskLink.requirementIds.join(', ') || '(none linked)' }}.
        </p>
        <p
          v-for="(d, i) in report.diagnostics ?? []"
          :key="i"
          class="rv-muted"
          data-testid="review-diagnostic"
        >
          {{ d }}
        </p>

        <details class="rv-disclosure">
          <summary class="rv-row-btn">
            <span class="rv-row-label">Review coverage</span>
            <span class="rv-muted">{{ coverage.filter((c) => c.status === 'passed').length }}/{{ coverage.length }} passed</span>
            <svg class="rv-chevron" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
              <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </summary>
          <ul class="rv-cats">
            <li v-for="c in coverage" :key="c.category" class="rv-cat" :class="`cov-${c.status}`">
              <span class="rv-cat-icon" aria-hidden="true">{{
                c.status === 'passed' ? '✓' : c.status === 'findings' ? '!' : '–'
              }}</span>
              <span class="rv-cat-name">{{ c.label }}</span>
              <span class="rv-cat-status">{{ c.detail }}</span>
            </li>
          </ul>
          <p class="rv-muted">Passed only where the reviewer said it checked the category.</p>
        </details>

        <details v-if="groups.resolved.length" class="rv-disclosure">
          <summary class="rv-row-btn">
            <span class="rv-row-label">Resolved findings</span>
            <span class="rv-muted">{{ groups.resolved.length }}</span>
            <svg class="rv-chevron" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
              <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </summary>
          <ul class="rv-plain-list">
            <li v-for="f in groups.resolved" :key="f.id">
              <span class="rv-sev-dot" :class="`sev-${f.severity}`" aria-hidden="true" />
              <span class="rv-plain-title">{{ f.title }}</span>
              <span v-if="run.resolvedIds?.includes(f.id)" class="rv-muted">Marked resolved</span>
              <span v-else class="rv-muted">No longer reported</span>
            </li>
          </ul>
        </details>

        <details v-if="groups.dismissed.length" class="rv-disclosure" data-testid="review-dismissed">
          <summary class="rv-row-btn">
            <span class="rv-row-label">Dismissed findings</span>
            <span class="rv-muted">{{ groups.dismissed.length }}</span>
            <svg class="rv-chevron" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
              <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
            </svg>
          </summary>
          <ul class="rv-plain-list">
            <li v-for="d in groups.dismissed" :key="d.finding.id">
              <span class="rv-sev-dot" :class="`sev-${d.finding.severity}`" aria-hidden="true" />
              <span class="rv-plain-title">{{ d.finding.title }}</span>
              <span class="rv-muted">{{ d.reason ?? 'No reason given' }}</span>
            </li>
          </ul>
        </details>
      </section>
    </template>

    <!-- Approval -->
    <section v-if="showApproval && run" class="rv-section" aria-label="Approval">
      <span class="rv-section-title">Approval</span>
      <dl class="rv-facts">
        <div>
          <dt>Reviewed entries</dt>
          <dd>{{ run.files.length }}</dd>
        </div>
        <div v-if="run.branch">
          <dt>Branch</dt>
          <dd class="mono">{{ run.branch }}</dd>
        </div>
        <div>
          <dt>Review round</dt>
          <dd>{{ run.round }}</dd>
        </div>
        <div v-if="run.treeId">
          <dt>Change set</dt>
          <dd class="mono" :title="run.treeId">{{ run.treeId.slice(0, 10) }}</dd>
        </div>
      </dl>

      <div v-if="run.approval" class="rv-approved" data-testid="review-approved">
        <strong>Approved and committed</strong>
        <span>
          <code>{{ run.approval.sha.slice(0, 8) }}</code>
          <template v-if="run.approval.branch"> on {{ run.approval.branch }}</template>
          · {{ new Date(run.approval.approvedAt).toLocaleString() }}
        </span>
        <span v-if="run.approval.pullUrl" class="rv-muted">
          <template v-if="run.approval.pullUrl.startsWith('https://')">
            Pull request opened: {{ run.approval.pullUrl }}
          </template>
          <template v-else>Pull request {{ run.approval.pullUrl }}.</template>
        </span>
        <div v-if="!run.approval.pullUrl" class="rv-publish" role="group" aria-label="Open pull request">
          <label class="rv-field">
            <span>Base branch</span>
            <input v-model="pullBase" type="text" aria-label="Base branch" spellcheck="false" />
          </label>
          <label class="rv-field">
            <span>Title</span>
            <input v-model="pullTitle" type="text" aria-label="Pull request title" maxlength="256" />
          </label>
          <label class="rv-field">
            <span>Description</span>
            <textarea v-model="pullBody" rows="5" aria-label="Pull request description" />
          </label>
          <label class="rv-check">
            <input v-model="pullDraft" type="checkbox" />
            Open as draft
          </label>
          <p class="rv-muted">
            Pushes {{ run.approval.branch ?? 'this branch' }} to origin (never forced) and opens a pull
            request on GitHub with your GitHub CLI login.
          </p>
          <button
            type="button"
            class="rv-btn primary"
            :disabled="publishing || !pullBase.trim() || !pullTitle.trim()"
            @click="emit('publish', { base: pullBase.trim(), title: pullTitle.trim(), body: pullBody, draft: pullDraft })"
          >
            {{ publishing ? 'Pushing…' : 'Push & open PR' }}
          </button>
        </div>
      </div>

      <p
        v-if="showCommitForm && run?.unreviewedFiles?.length"
        class="rv-muted"
        data-testid="review-unreviewed"
        :title="run.unreviewedFiles.join('\n')"
      >
        {{ run.unreviewedFiles.length }} changed file{{ run.unreviewedFiles.length === 1 ? ' was' : 's were' }}
        excluded from this review and will be committed too:
        <span class="mono">{{ run.unreviewedFiles.slice(0, 5).join(', ') }}</span
        ><template v-if="run.unreviewedFiles.length > 5"> and {{ run.unreviewedFiles.length - 5 }} more</template>.
      </p>
      <label v-if="showCommitForm" class="rv-field">
        <span>Commit message</span>
        <textarea v-model="commitMessage" rows="4" aria-label="Commit message" />
      </label>
      <p v-if="showCommitForm && approvalBlocker" class="rv-muted">{{ approvalBlocker }}</p>
    </section>

    <p v-if="run?.pull && hasReport" class="rv-muted">
      Pull request review: advisory only. Merge or comment on GitHub.
    </p>

    <div v-if="sourceNotice" class="rv-notice" role="status">
      <span class="rv-notice-title">{{ sourceNotice.title }}</span>
      <span>{{ sourceNotice.text }}</span>
    </div>

    <p v-if="error" class="rv-error" role="alert">{{ error }}</p>

    <!-- Actions -->
    <div class="rv-actions">
      <button
        v-if="primary"
        type="button"
        class="rv-btn primary"
        :class="{ quiet: primary.id === 'cancel' }"
        :disabled="primaryDisabled"
        data-testid="review-primary"
        @click="runPrimary(primary.id)"
      >
        {{ primaryLabel }}
      </button>
      <div v-if="run" class="rv-actions-row">
        <button
          v-if="primary?.id !== 'openReview'"
          type="button"
          class="rv-btn"
          @click="emit('openSession', run.reviewSessionId)"
        >
          Open review
        </button>
        <button
          v-if="showReviewAgain"
          type="button"
          class="rv-btn"
          :disabled="!canStart || starting"
          @click="startAgain"
        >
          Review again
        </button>
      </div>
      <p v-if="run && !run.pull && state !== 'reviewing'" class="rv-muted">
        Approval applies only to the reviewed change set. Later edits require another review.
      </p>
    </div>
  </section>
</template>

<style scoped>
.rv {
  display: flex;
  flex-direction: column;
  gap: 16px;
  font-size: 13px;
  color: var(--text-primary);
}

.rv-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding-top: 16px;
  border-top: 1px solid var(--border-subtle);
}

.rv-section-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.rv-section-title {
  font-size: 12px;
  font-weight: 500;
  color: var(--text-primary);
}

/* Status header */
.rv-status {
  display: flex;
  gap: 8px;
}

.rv-status-icon {
  flex: none;
  width: 14px;
  height: 14px;
  margin-top: 2px;
  color: var(--status-ready);
}

.tone-running .rv-status-icon,
.tone-running .rv-status-title {
  color: var(--status-running);
}

.tone-warn .rv-status-icon,
.tone-warn .rv-status-title {
  color: var(--status-awaiting);
}

.tone-ok .rv-status-icon,
.tone-ok .rv-status-title {
  color: var(--status-completed);
}

.tone-danger .rv-status-icon,
.tone-danger .rv-status-title {
  color: var(--status-failed);
}

.rv-status-text {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.rv-status-line {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.rv-status-title {
  font-weight: 600;
}

.rv-status-sub {
  font-size: 11.5px;
  color: var(--text-secondary);
}

.rv-status-desc {
  margin: 2px 0 0;
  font-size: 12px;
  color: var(--text-secondary);
}

.rv-status-desc.is-error {
  color: var(--status-failed);
}

.rv-time {
  flex: none;
  font-size: 11.5px;
  color: var(--text-muted);
}

.rv-loop {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 11.5px;
  color: var(--text-secondary);
}

/* Counters */
.rv-counts {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 6px;
}

.rv-count {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 6px 8px;
  border-radius: 6px;
  background: var(--bg-elevated);
}

.rv-count-n {
  font-size: 15px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.rv-count-l {
  font-size: 11px;
  color: var(--text-muted);
}

.rv-count.zero .rv-count-n {
  color: var(--text-muted);
}

.rv-count.sev-critical:not(.zero) .rv-count-n,
.rv-count.sev-high:not(.zero) .rv-count-n {
  color: var(--status-failed);
}

.rv-count.sev-medium:not(.zero) .rv-count-n {
  color: var(--status-awaiting);
}

.rv-ok {
  margin: 0;
  font-size: 12px;
  color: var(--status-completed);
}

/* Findings */
.rv-findings {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.rv-finding {
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
}

.rv-finding-head {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 30px;
  padding: 4px 8px;
  border: none;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
}

.rv-req-chip {
  flex: none;
  padding: 0 5px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  color: var(--text-secondary);
  font-size: 10px;
  font-family: var(--font-mono, monospace);
}

.rv-finding-actions {
  display: flex;
  gap: 10px;
}

.rv-finding-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rv-finding-sev {
  flex: none;
  font-size: 11px;
  text-transform: capitalize;
}

.rv-finding-body {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 0 8px 8px 23px;
}

.rv-sev-dot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: currentColor;
}

.sev-critical,
.sev-high {
  color: var(--status-failed);
}

.sev-medium {
  color: var(--status-awaiting);
}

.sev-low,
.sev-info {
  color: var(--text-muted);
}

.rv-loc {
  align-self: flex-start;
  padding: 0;
  border: none;
  background: transparent;
  font-size: 11.5px;
  color: var(--info);
  cursor: pointer;
}

.rv-reasons {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
}

.rv-chip {
  height: 24px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 11.5px;
  cursor: pointer;
}

.rv-chip:hover {
  border-color: var(--border-strong);
}

/* Disclosures */
.rv-disclosure {
  border-top: 1px solid var(--border-subtle);
}

.rv-row-btn {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 30px;
  list-style: none;
  cursor: pointer;
}

.rv-row-btn::-webkit-details-marker {
  display: none;
}

.rv-row-label {
  flex: 1;
}

.rv-chevron {
  color: var(--text-muted);
  transition: transform 0.12s ease;
}

.rv-disclosure[open] .rv-chevron {
  transform: rotate(180deg);
}

.rv-cats,
.rv-plain-list {
  list-style: none;
  margin: 0 0 6px;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
}

.rv-cat,
.rv-plain-list li {
  display: flex;
  align-items: center;
  gap: 8px;
}

.rv-cat-icon {
  flex: none;
  width: 14px;
  text-align: center;
  color: var(--text-muted);
}

.rv-cat-name,
.rv-plain-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rv-cat-status {
  flex: none;
  font-size: 11px;
  color: var(--text-muted);
}

.cov-passed .rv-cat-icon,
.cov-passed .rv-cat-status {
  color: var(--status-completed);
}

.cov-findings .rv-cat-icon,
.cov-findings .rv-cat-status {
  color: var(--status-awaiting);
}

/* Approval */
.rv-facts {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin: 0;
  font-size: 12px;
}

.rv-facts div {
  display: flex;
  justify-content: space-between;
  gap: 8px;
}

.rv-facts dt {
  color: var(--text-secondary);
}

.rv-facts dd {
  margin: 0;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rv-approved {
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 12px;
}

.rv-publish {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 4px;
}

.rv-notice {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 8px 10px;
  border-radius: 6px;
  background: var(--bg-elevated);
  font-size: 12px;
  color: var(--text-secondary);
}

.rv-notice-title {
  font-weight: 500;
  color: var(--status-awaiting);
}

/* Form */
.rv-fields {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.rv-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
  color: var(--text-secondary);
}

.rv-field select,
.rv-field input[type='text'],
.rv-field textarea {
  font: inherit;
  font-size: 12px;
  color: var(--text-primary);
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-input);
}

.rv-field select,
.rv-field input[type='text'] {
  height: 30px;
  padding: 0 8px;
}

.rv-field textarea {
  resize: vertical;
  padding: 6px 8px;
  font-family: var(--font-mono);
}

.rv-auto {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.rv-check {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
}

.rv-check input {
  accent-color: var(--accent);
}

/* Text */
.rv-text {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.5;
  color: var(--text-secondary);
}

.rv-muted {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--text-muted);
}

.rv-info {
  margin: 0;
  padding: 8px 10px;
  border-radius: 6px;
  background: var(--bg-elevated);
  font-size: 12px;
  color: var(--text-secondary);
}

.rv-error {
  margin: 0;
  font-size: 12px;
  color: var(--status-failed);
}

/* Buttons */
.rv-actions {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.rv-actions-row {
  display: flex;
  gap: 8px;
}

.rv-actions-row .rv-btn {
  flex: 1 1 0;
}

.rv-btn {
  height: 32px;
  padding: 0 12px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  font-size: 12.5px;
  font-weight: 500;
  white-space: nowrap;
  cursor: pointer;
}

.rv-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}

.rv-btn.primary {
  border-color: transparent;
  background: var(--accent);
  color: var(--on-accent);
}

.rv-btn.primary:hover:not(:disabled) {
  background: var(--accent);
  filter: brightness(1.05);
}

.rv-btn.primary.quiet {
  border-color: var(--border-strong);
  background: var(--bg-elevated);
  color: var(--text-primary);
}

.rv-btn:disabled {
  opacity: 0.5;
  cursor: default;
}

.rv-btn:focus-visible,
.rv-link:focus-visible,
.rv-chip:focus-visible,
.rv-row-btn:focus-visible,
.rv-finding-head:focus-visible {
  outline: 2px solid var(--accent-border);
  outline-offset: 1px;
}

.rv-link {
  align-self: flex-start;
  padding: 0;
  border: none;
  background: transparent;
  font: inherit;
  font-size: 11.5px;
  color: var(--text-muted);
  text-decoration: underline;
  cursor: pointer;
}

.mono {
  font-family: var(--font-mono);
}

code {
  font-family: var(--font-mono);
  font-size: 11.5px;
}
</style>
