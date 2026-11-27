<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { AgentProviderId, ReviewDepth, ReviewDiffScope, ReviewFinding } from '../../ipc/types';
import type { ReviewRun } from '../../stores/review';
import {
  REVIEW_DEPTH_LABELS,
  SEVERITY_ORDER,
  severityCounts,
  type ReviewerChoice,
} from '../../utils/codeReview';

const props = defineProps<{
  run: ReviewRun | null;
  openFindings: ReviewFinding[];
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
  belowThreshold: number;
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
  openSession: [sessionId: string];
  openFile: [file: string, line: number | null];
  dismiss: [findingIds: string[]];
  fix: [];
  setAutoFix: [enabled: boolean, rounds: number];
  stopLoop: [chainId: string];
  approve: [message: string];
  setReviewer: [choice: ReviewerChoice];
  publish: [opts: { base: string; title: string; body: string; draft: boolean }];
  openUrl: [url: string];
}>();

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

const scope = ref<ReviewDiffScope>('workingTree');
const depth = ref<ReviewDepth>(props.defaultDepth);
watch(
  () => props.defaultDepth,
  (d) => (depth.value = d),
);
const expanded = ref<string | null>(null);

const counts = computed(() => severityCounts(props.openFindings));
const report = computed(() => props.run?.report ?? null);
const elapsed = computed(() => {
  const r = props.run;
  if (!r?.finishedAt) return '';
  const s = Math.max(0, Math.round((r.finishedAt - r.startedAt) / 1000));
  return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
});

const CATEGORY_LABELS: Record<string, string> = {
  requirements: 'Requirements alignment',
  quality: 'Code quality',
  security: 'Security',
  performance: 'Performance',
  maintainability: 'Maintainability',
  tests: 'Test coverage',
};

function categoryStatusText(status: string, count: number): string {
  if (status === 'findings') return `${count} finding${count === 1 ? '' : 's'}`;
  if (status === 'notChecked') return 'Not checked';
  return 'Passed';
}

function worstSeverityIn(category: string): string {
  const fs = props.openFindings.filter((f) => f.category === category);
  for (const s of SEVERITY_ORDER) if (fs.some((f) => f.severity === s)) return s;
  return 'info';
}

function start(): void {
  emit('start', scope.value, depth.value);
}
</script>

<template>
  <section class="rv" role="region" aria-label="Code review">
    <!-- Idle / start -->
    <div v-if="!run" class="rv-card">
      <div class="rv-head">
        <span class="rv-title"><span class="rv-shield" aria-hidden="true">◈</span> Independent code review</span>
      </div>
      <p class="rv-text">
        Starts a separate, read-only {{ providerLabel }} session that reviews this session's changes
        against your original request, project instructions and test results.
        The reviewer {{ reviewerBillingNote }}<template v-if="!autoFixEligible"> and only runs when you click</template>.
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
            <option v-for="(meta, key) in REVIEW_DEPTH_LABELS" :key="key" :value="key">
              {{ meta.label }} — {{ meta.hint }}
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
      <p v-if="error" class="rv-error" role="alert">{{ error }}</p>
      <button
        type="button"
        class="rv-btn primary"
        :disabled="!canStart || starting"
        @click="start"
      >
        {{ starting ? 'Preparing review…' : 'Review changes' }}
      </button>
      <p v-if="!canStart" class="rv-muted">Open an agent session with changes to review.</p>
    </div>

    <!-- Running -->
    <div v-else-if="run.status === 'running'" class="rv-card">
      <div class="rv-head">
        <span class="rv-title"><span class="rv-dot running" aria-hidden="true" /> Review in progress</span>
      </div>
      <div v-if="run.autoFixRounds > 0" class="rv-loop">
        <span>
          Auto-fix · review {{ run.round }} of {{ run.autoFixRounds + 1 }}
          <template v-if="run.loopEnded"> · {{ run.loopEnded }}</template>
        </span>
        <button v-if="loopActive" type="button" class="rv-link" @click="emit('stopLoop', run.chainId)">
          Stop
        </button>
      </div>
      <p class="rv-text">
        Reviewing {{ run.files.length }} file{{ run.files.length === 1 ? '' : 's' }}
        <template v-if="run.branch"> on <code>{{ run.branch }}</code></template>
        ({{ REVIEW_DEPTH_LABELS[run.depth].label.toLowerCase() }}).
        Any action the reviewer tries will ask for your approval.
      </p>
      <p v-if="!reviewerBusy" class="rv-muted">
        Open the review session to collect its result.
      </p>
      <button type="button" class="rv-btn" @click="emit('openSession', run.reviewSessionId)">
        Open review session
      </button>
    </div>

    <!-- Done -->
    <div v-else class="rv-card">
      <div class="rv-head">
        <span class="rv-title">
          <span class="rv-shield" aria-hidden="true">◈</span> Code review completed
        </span>
        <span class="rv-time mono">{{ elapsed }}</span>
      </div>
      <div v-if="run.autoFixRounds > 0" class="rv-loop">
        <span>
          Auto-fix · review {{ run.round }} of {{ run.autoFixRounds + 1 }}
          <template v-if="run.loopEnded"> · {{ run.loopEnded }}</template>
        </span>
        <button v-if="loopActive" type="button" class="rv-link" @click="emit('stopLoop', run.chainId)">
          Stop
        </button>
      </div>
      <p v-if="run.policy" class="rv-muted">
        Repo policy:
        <template v-if="run.policy.minSeverity">{{ run.policy.minSeverity }} and above</template>
        <template v-else>all severities</template>
        <template v-if="run.policy.exclude.length"> · {{ run.policy.exclude.length }} excluded path{{ run.policy.exclude.length === 1 ? '' : 's' }}</template>
        <template v-if="run.policy.requireHumanApproval"> · human approval required</template>
      </p>

      <template v-if="report?.parseError">
        <p class="rv-error" role="alert">{{ report.parseError }}</p>
        <button type="button" class="rv-btn" @click="emit('openSession', run.reviewSessionId)">
          Open review session
        </button>
      </template>

      <template v-else-if="report">
        <div class="rv-counts">
          <div
            v-for="sev in ['critical', 'high', 'medium', 'low'] as const"
            :key="sev"
            class="rv-count"
            :class="`sev-${sev}`"
          >
            <span class="rv-count-n">{{ counts[sev] }}</span>
            <span class="rv-count-l">{{ sev[0].toUpperCase() + sev.slice(1) }}</span>
          </div>
        </div>

        <p v-if="report.summary" class="rv-text">{{ report.summary }}</p>

        <ul class="rv-cats">
          <li v-for="cat in report.categories" :key="cat.category" class="rv-cat">
            <span
              class="rv-cat-icon"
              :class="cat.status === 'findings' ? `sev-${worstSeverityIn(cat.category)}` : cat.status"
              aria-hidden="true"
            >{{ cat.status === 'findings' ? '!' : cat.status === 'passed' ? '✓' : '–' }}</span>
            <span class="rv-cat-name">{{ CATEGORY_LABELS[cat.category] ?? cat.category }}</span>
            <span
              class="rv-cat-status"
              :class="cat.status === 'findings' ? `sev-${worstSeverityIn(cat.category)}` : cat.status"
            >{{ categoryStatusText(cat.status, cat.count) }}</span>
          </li>
        </ul>

        <ul v-if="openFindings.length" class="rv-findings">
          <li v-for="f in openFindings" :key="f.id" class="rv-finding">
            <button
              type="button"
              class="rv-finding-head"
              :aria-expanded="expanded === f.id"
              @click="expanded = expanded === f.id ? null : f.id"
            >
              <span class="rv-sev-dot" :class="`sev-${f.severity}`" aria-hidden="true" />
              <span class="rv-finding-title">{{ f.title }}</span>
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
              <button type="button" class="rv-link" @click="emit('dismiss', [f.id])">Dismiss</button>
            </div>
          </li>
        </ul>
        <p v-else class="rv-muted">No open findings. No findings does not guarantee the absence of defects.</p>
        <p v-if="belowThreshold" class="rv-muted">
          {{ belowThreshold }} finding{{ belowThreshold === 1 ? '' : 's' }} below the repo's minimum severity hidden.
        </p>

        <div class="rv-verdict" :class="openFindings.length ? 'changes' : 'approved'">
          {{
            openFindings.length
              ? 'Changes requested'
              : run.policy?.requireHumanApproval
                ? 'Approved by reviewer — your approval is required before commit'
                : 'Approved by reviewer — ready for your approval'
          }}
        </div>

        <div v-if="run.approval" class="rv-approval done" data-testid="review-approved">
          <strong>Approved and committed</strong>
          <span>
            <code>{{ run.approval.sha.slice(0, 8) }}</code>
            <template v-if="run.approval.branch"> on {{ run.approval.branch }}</template>
            · {{ new Date(run.approval.approvedAt).toLocaleString() }}
          </span>
          <template v-if="run.approval.pullUrl">
            <button
              v-if="run.approval.pullUrl.startsWith('https://')"
              type="button"
              class="rv-link"
              @click="emit('openUrl', run.approval.pullUrl)"
            >
              Pull request opened: {{ run.approval.pullUrl }}
            </button>
            <span v-else class="rv-muted">Pull request {{ run.approval.pullUrl }}.</span>
          </template>
          <div v-else class="rv-publish" role="group" aria-label="Open pull request">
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
        <div v-else-if="run.pull" class="rv-muted">
          Pull request review: advisory only. Merge or comment on GitHub.
        </div>
        <div v-else-if="!openFindings.length && !report.parseError" class="rv-approval">
          <strong>Your approval</strong>
          <ul class="rv-approval-facts">
            <li>{{ run.files.length }} file{{ run.files.length === 1 ? '' : 's' }}{{ run.branch ? ` on ${run.branch}` : '' }}</li>
            <li>Review round {{ run.round }} · {{ run.dismissedIds.length }} dismissed</li>
            <li>Commits exactly the reviewed changes; any later edit needs a new review.</li>
          </ul>
          <label class="rv-field">
            <span>Commit message</span>
            <textarea v-model="commitMessage" rows="4" aria-label="Commit message" />
          </label>
          <p v-if="approvalBlocker" class="rv-muted">{{ approvalBlocker }}</p>
          <button
            type="button"
            class="rv-btn primary"
            :disabled="!!approvalBlocker || committing || !commitMessage.trim()"
            @click="emit('approve', commitMessage)"
          >
            {{ committing ? 'Committing…' : 'Approve & commit' }}
          </button>
        </div>

        <div class="rv-actions">
          <button type="button" class="rv-btn" @click="emit('openSession', run.reviewSessionId)">
            Open review
          </button>
          <button
            type="button"
            class="rv-btn"
            :disabled="!openFindings.length"
            @click="emit('dismiss', openFindings.map((f) => f.id))"
          >
            Dismiss all
          </button>
          <button
            v-if="!run.pull"
            type="button"
            class="rv-btn primary"
            :disabled="!openFindings.length"
            @click="emit('fix')"
          >
            Fix findings
          </button>
        </div>
      </template>

      <button type="button" class="rv-link" :disabled="!canStart || starting" @click="start">
        Run another review
      </button>
    </div>
  </section>
</template>

<style scoped>
.rv-approval {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px;
  border: 1px solid var(--border, rgba(127, 127, 127, 0.3));
  border-radius: 8px;
}

.rv-approval.done {
  gap: 6px;
}

.rv-publish {
  display: flex;
  flex-direction: column;
  gap: 8px;
  margin-top: 4px;
}

.rv-approval-facts {
  margin: 0;
  padding-left: 16px;
  font-size: 12px;
}

.rv-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
}

.rv-field input[type='text'] {
  font: inherit;
  font-size: 12px;
  padding: 4px 6px;
  border-radius: 6px;
  border: 1px solid var(--border, rgba(127, 127, 127, 0.3));
  background: transparent;
  color: inherit;
}

.rv-field textarea {
  resize: vertical;
  font: inherit;
  font-family: var(--font-mono, monospace);
  font-size: 12px;
  padding: 6px;
  border-radius: 6px;
  border: 1px solid var(--border, rgba(127, 127, 127, 0.3));
  background: transparent;
  color: inherit;
}

.rv {
  display: flex;
  flex-direction: column;
}

.rv-card {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px;
  border-radius: 10px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.rv-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.rv-title {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.rv-shield {
  color: var(--accent);
}

.rv-time {
  font-size: 11px;
  color: var(--text-muted);
}

.rv-text {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--text-secondary);
  overflow-wrap: anywhere;
}

.rv-text code {
  font-family: var(--font-mono);
  font-size: 10.5px;
}

.rv-muted {
  margin: 0;
  font-size: 10.5px;
  color: var(--text-muted);
}

.rv-error {
  margin: 0;
  font-size: 11px;
  color: var(--status-failed);
}

.rv-fields {
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.rv-field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 10.5px;
  color: var(--text-muted);
}

.rv-field select {
  padding: 5px 6px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  color: var(--text-primary);
  font-size: 11.5px;
}

.rv-btn {
  padding: 6px 10px;
  border-radius: 7px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
}

.rv-btn.primary {
  border-color: transparent;
  background: var(--accent);
  color: var(--on-accent);
}

.rv-btn:disabled {
  opacity: 0.5;
  cursor: default;
}

.rv-link {
  align-self: flex-start;
  padding: 0;
  border: none;
  background: transparent;
  font-size: 11px;
  color: var(--text-muted);
  cursor: pointer;
  text-decoration: underline;
}

.rv-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--status-running);
}

.rv-counts {
  display: grid;
  grid-template-columns: repeat(4, minmax(0, 1fr));
  gap: 6px;
}

.rv-count {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 7px 8px;
  border-radius: 7px;
  background: var(--bg-canvas);
}

.rv-count-n {
  font-size: 15px;
  font-weight: 600;
  color: var(--text-primary);
}

.rv-count-l {
  font-size: 10px;
  color: var(--text-muted);
}

.rv-count.sev-critical .rv-count-n,
.rv-count.sev-high .rv-count-n {
  color: var(--status-failed);
}

.rv-count.sev-medium .rv-count-n {
  color: var(--status-awaiting);
}

.rv-cats,
.rv-findings {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.rv-cat {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11.5px;
}

.rv-cat-icon {
  width: 14px;
  text-align: center;
  font-size: 11px;
  font-weight: 700;
}

.rv-cat-name {
  flex: 1;
  color: var(--text-primary);
}

.rv-cat-status {
  font-size: 11px;
}

.passed {
  color: var(--status-completed);
}

.notChecked {
  color: var(--text-muted);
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

.rv-finding {
  border-radius: 7px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
}

.rv-finding-head {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 7px 9px;
  border: none;
  background: transparent;
  text-align: left;
  cursor: pointer;
}

.rv-sev-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: currentColor;
  flex-shrink: 0;
}

.rv-finding-title {
  flex: 1;
  min-width: 0;
  font-size: 11.5px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.rv-finding-sev {
  font-size: 10.5px;
  text-transform: capitalize;
}

.rv-finding-body {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 0 9px 9px;
}

.rv-loc {
  align-self: flex-start;
  padding: 0;
  border: none;
  background: transparent;
  font-size: 10.5px;
  color: var(--text-muted);
  cursor: pointer;
  text-align: left;
  overflow-wrap: anywhere;
}

.rv-loc:hover {
  color: var(--text-primary);
  text-decoration: underline;
}

.rv-verdict {
  font-size: 11.5px;
  font-weight: 500;
}

.rv-verdict.changes {
  color: var(--status-awaiting);
}

.rv-verdict.approved {
  color: var(--status-completed);
}

.rv-auto {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px 10px;
  padding: 8px;
  border-radius: 7px;
  background: var(--bg-canvas);
}

.rv-auto select {
  padding: 3px 6px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11px;
}

.rv-check {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11.5px;
  color: var(--text-primary);
  cursor: pointer;
}

.rv-loop {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 8px;
  border-radius: 7px;
  background: var(--accent-muted);
  font-size: 11px;
  color: var(--text-secondary);
}

.rv-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.rv-actions .rv-btn {
  flex: 1 1 auto;
  white-space: nowrap;
}

.mono {
  font-family: var(--font-mono);
}
</style>
