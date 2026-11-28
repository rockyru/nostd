<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import type { AgentProviderId, GitHubPullRequest, GitWorktreeInfo, TaskLink } from '../../ipc/types';
import {
  formatIpcError,
  gitWorktreeForPull,
  openGithubUrl,
  taskLinkRecordCi,
  taskLinksForPulls,
} from '../../ipc/client';
import { useTasksStore } from '../../stores/tasks';
import { ciResultText, pullLinksByUrl, taskLinkChipLabel } from '../../utils/taskLinks';
import { useAgentsStore } from '../../stores/agents';
import { useGitHubStore } from '../../stores/github';
import { useOpsStore } from '../../stores/ops';
import { useReviewStore } from '../../stores/review';
import { useWorkspaceStore } from '../../stores/workspace';
import { pullQualityGate, type GateState } from '../../utils/codeReview';
import {
  PULL_STATE_LABEL,
  pullState,
  searchPulls,
  truncateMiddle,
  type PullState,
} from '../../utils/ops';
import AgentLaunchButton from './AgentLaunchButton.vue';
import OpsIcon from './OpsIcon.vue';

const github = useGitHubStore();
const ops = useOpsStore();
const agents = useAgentsStore();
const review = useReviewStore();
const workspace = useWorkspaceStore();

const pullReview = computed(() => (selected.value ? review.latestForPull(selected.value.number) : null));
const pullCi = computed(() => {
  const head = selected.value?.headRef;
  if (!head) return null;
  // Runs are newest first; the latest run on the head branch decides.
  return github.runs.find((r) => r.headBranch === head) ?? null;
});
const gate = computed(() =>
  selected.value
    ? pullQualityGate(
        pullReview.value
          ? { status: pullReview.value.status, report: pullReview.value.report, open: review.openFindings(pullReview.value) }
          : null,
        pullCi.value,
      )
    : null,
);
const GATE_LABEL: Record<GateState, string> = {
  pass: 'Passing',
  fail: 'Blocked',
  pending: 'In progress',
  none: 'Incomplete',
};

function openPullReview(): void {
  const run = pullReview.value;
  if (!run) return;
  agents.openSession(run.reviewSessionId);
  workspace.setMode('agents');
}

// SC-16: task links of the listed PRs (read-only chips).
const tasksStore = useTasksStore();
const pullLinks = ref<Map<string, TaskLink>>(new Map());
const ciBusy = ref(false);
const ciNote = ref<string | null>(null);
let linksSeq = 0;

async function loadPullLinks(): Promise<void> {
  const ws = workspace.activeGroup?.id;
  const urls = github.pulls.map((p) => p.htmlUrl).slice(0, 200);
  const seq = ++linksSeq;
  if (!ws || urls.length === 0) {
    pullLinks.value = new Map();
    return;
  }
  try {
    const links = await taskLinksForPulls(ws, urls);
    if (seq === linksSeq) pullLinks.value = pullLinksByUrl(links);
  } catch {
    // Chips are optional: the list works without them.
    if (seq === linksSeq) pullLinks.value = new Map();
  }
}

watch(
  () => [workspace.activeGroup?.id, github.pulls.map((p) => p.htmlUrl).join('\n')],
  () => void loadPullLinks(),
  { immediate: true },
);

const selectedLink = computed(() => (selected.value ? (pullLinks.value.get(selected.value.htmlUrl) ?? null) : null));

function openLinkedTask(link: TaskLink): void {
  tasksStore.focusInAgents('tasks', link.taskId);
  workspace.setMode('agents');
}

function openLinkedSpec(link: TaskLink): void {
  if (!link.specId) return;
  tasksStore.focusInAgents('specs', link.specId);
  workspace.setMode('agents');
}

async function onRecordCi(): Promise<void> {
  const link = selectedLink.value;
  const ws = workspace.activeGroup?.id;
  if (!link || !ws || ciBusy.value) return;
  ciBusy.value = true;
  ciNote.value = null;
  actionError.value = null;
  try {
    const res = await taskLinkRecordCi(ws, link.taskId, link.url);
    ciNote.value = ciResultText(res.result, res.runCount);
  } catch (err) {
    actionError.value = formatIpcError(err);
  } finally {
    ciBusy.value = false;
  }
}

const query = ref('');
const showFiles = ref(false);
const actionError = ref<string | null>(null);
const actionNote = ref<string | null>(null);
const checkoutBusy = ref(false);
const reviewBusy = ref(false);
const worktreeByPull = ref<Record<number, GitWorktreeInfo | undefined>>({});

const visiblePulls = computed(() => searchPulls(github.pulls, query.value));

const selected = computed<GitHubPullRequest | null>(
  () => github.pulls.find((pr) => pr.number === ops.selectedPullNumber) ?? null,
);

const selectedState = computed<PullState | null>(() =>
  selected.value ? pullState(selected.value) : null,
);

const selectedFiles = computed(() =>
  selected.value ? (ops.pullFiles[selected.value.number] ?? null) : null,
);

watch(
  () => ops.selectedPullNumber,
  () => {
    showFiles.value = false;
    actionError.value = null;
    actionNote.value = null;
    ciNote.value = null;
  },
);

function stateIcon(state: PullState): string {
  return `pr-${state}`;
}

function relativeTime(iso: string): string {
  const t = Date.parse(iso);
  if (!Number.isFinite(t)) return '';
  const mins = Math.round((Date.now() - t) / 60_000);
  if (mins < 1) return 'just now';
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.round(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.round(hours / 24);
  if (days < 30) return `${days}d ago`;
  return new Date(t).toLocaleDateString();
}

function toggleSelect(pr: GitHubPullRequest): void {
  ops.selectPull(ops.selectedPullNumber === pr.number ? null : pr.number);
}

async function onToggleFiles(): Promise<void> {
  if (!selected.value || !github.repoSlug) return;
  showFiles.value = !showFiles.value;
  if (showFiles.value) await ops.loadPullFiles(github.repoSlug, selected.value.number);
}

function onInspectChecks(): void {
  if (!selected.value) return;
  ops.showRunsForBranch(selected.value.headRef);
}

async function ensureWorktree(pr: GitHubPullRequest): Promise<GitWorktreeInfo> {
  const existing = worktreeByPull.value[pr.number];
  if (existing) return existing;
  const wt = await gitWorktreeForPull(pr.number);
  worktreeByPull.value = { ...worktreeByPull.value, [pr.number]: wt };
  return wt;
}

async function onCheckout(): Promise<void> {
  const pr = selected.value;
  if (!pr) return;
  checkoutBusy.value = true;
  actionError.value = null;
  actionNote.value = null;
  try {
    const wt = await ensureWorktree(pr);
    actionNote.value = `Checked out on ${wt.branch ?? `nostd/pr-${pr.number}`} at ${wt.path}`;
  } catch (err) {
    actionError.value = formatIpcError(err);
  } finally {
    checkoutBusy.value = false;
  }
}

async function onOpenOnGitHub(): Promise<void> {
  if (!selected.value) return;
  actionError.value = null;
  try {
    await openGithubUrl(selected.value.htmlUrl);
  } catch (err) {
    actionError.value = formatIpcError(err);
  }
}

async function onReview(provider: AgentProviderId): Promise<void> {
  const pr = selected.value;
  if (!pr) return;
  reviewBusy.value = true;
  actionError.value = null;
  try {
    const wt = await ensureWorktree(pr);
    const run = await review.startPullReview({
      provider,
      pull: { number: pr.number, title: pr.title, baseRef: pr.baseRef, headRef: pr.headRef },
      workdir: wt.path,
      depth: 'standard',
    });
    if (!run) actionError.value = review.error ?? 'Could not start the review.';
    // Watch it live in Agents → Review; the result also feeds the checks here.
    else workspace.setMode('agents');
  } catch (err) {
    actionError.value = formatIpcError(err);
  } finally {
    reviewBusy.value = false;
  }
}

// --- resizable inspector ---
let resizeCleanup: (() => void) | null = null;
function startResize(ev: MouseEvent): void {
  ev.preventDefault();
  const startX = ev.clientX;
  const startW = ops.inspectorWidth;
  const onMove = (e: MouseEvent) => ops.setInspectorWidth(startW + (startX - e.clientX));
  const onUp = () => {
    window.removeEventListener('mousemove', onMove);
    window.removeEventListener('mouseup', onUp);
    resizeCleanup = null;
  };
  window.addEventListener('mousemove', onMove);
  window.addEventListener('mouseup', onUp);
  resizeCleanup = onUp;
}
onBeforeUnmount(() => resizeCleanup?.());

function fileStatusLetter(status: string): string {
  if (status === 'added') return 'A';
  if (status === 'removed') return 'D';
  if (status === 'renamed') return 'R';
  return 'M';
}
</script>

<template>
  <div class="pr-view">
    <section class="pr-list-pane">
      <div class="list-head">
        <h3>Pull requests</h3>
        <div class="seg" role="group" aria-label="Pull request state">
          <button
            v-for="f in (['all', 'open', 'closed'] as const)"
            :key="f"
            type="button"
            class="seg-btn"
            :class="{ active: github.pullsState === f }"
            :aria-pressed="github.pullsState === f"
            @click="github.setPullsFilter(f)"
          >
            {{ f === 'all' ? 'All' : f === 'open' ? 'Open' : 'Closed' }}
          </button>
        </div>
      </div>
      <label class="search">
        <OpsIcon name="search" :size="13" />
        <input
          v-model="query"
          type="search"
          placeholder="Search pull requests…"
          aria-label="Search pull requests"
        />
      </label>

      <div v-if="!github.repoSlug" class="empty">
        No GitHub repository connected. Open <strong>GitHub</strong> under Connections to bind one.
      </div>
      <div v-else-if="visiblePulls.length === 0" class="empty">
        {{ github.loading ? 'Loading pull requests…' : 'No pull requests match.' }}
      </div>

      <ul v-else class="pr-rows" role="listbox" aria-label="Pull requests">
        <li
          v-for="pr in visiblePulls"
          :key="pr.number"
          class="pr-row"
          :class="{ selected: pr.number === ops.selectedPullNumber }"
          role="option"
          :aria-selected="pr.number === ops.selectedPullNumber"
          tabindex="0"
          @click="toggleSelect(pr)"
          @keydown.enter.prevent="toggleSelect(pr)"
        >
          <span
            class="pr-state"
            :class="pullState(pr)"
            role="img"
            :aria-label="PULL_STATE_LABEL[pullState(pr)]"
            :title="PULL_STATE_LABEL[pullState(pr)]"
          >
            <OpsIcon :name="stateIcon(pullState(pr))" :size="15" />
          </span>
          <span class="pr-main">
            <span class="pr-title">{{ pr.title }}</span>
            <span
              v-if="pullLinks.get(pr.htmlUrl)"
              class="task-chip"
              data-testid="pr-task-chip"
            >{{ taskLinkChipLabel(pullLinks.get(pr.htmlUrl)!) }}</span>
            <span class="pr-meta">
              #{{ pr.number }} ·
              <span class="mono" :title="pr.headRef">{{ truncateMiddle(pr.headRef) }}</span>
              · @{{ pr.author }} · {{ relativeTime(pr.updatedAt) }}
            </span>
          </span>
          <OpsIcon name="chevron" :size="13" class="row-chevron" />
        </li>
      </ul>

      <div v-if="github.pullsNextPage" class="pager">
        <button
          type="button"
          class="text-btn"
          :disabled="github.loading"
          @click="github.fetchPulls(github.pullsNextPage, true)"
        >
          Load more
        </button>
      </div>
    </section>

    <template v-if="selected && selectedState">
      <div class="inspector-resizer" title="Drag to resize" @mousedown="startResize" />
      <aside
        class="pr-inspector"
        :style="{ width: `${ops.inspectorWidth}px` }"
        aria-label="Pull request details"
      >
        <header class="insp-head">
          <span class="pr-state" :class="selectedState">
            <OpsIcon :name="stateIcon(selectedState)" :size="15" />
          </span>
          <span class="insp-kicker">Pull request #{{ selected.number }}</span>
          <button
            type="button"
            class="icon-btn"
            title="Close details"
            aria-label="Close details"
            @click="ops.selectPull(null)"
          >
            <OpsIcon name="close" :size="13" />
          </button>
        </header>

        <div class="insp-scroll">
          <h4 class="insp-title">{{ selected.title }}</h4>
          <span class="state-pill" :class="selectedState">
            <i aria-hidden="true" />{{ PULL_STATE_LABEL[selectedState] }}
          </span>

          <div v-if="selectedLink" class="link-chips" data-testid="pr-detail-links">
            <button
              type="button"
              class="task-chip"
              :aria-label="`Open task ${selectedLink.taskKey} in Agents`"
              @click="openLinkedTask(selectedLink)"
            >
              Task {{ selectedLink.taskKey }}
            </button>
            <button
              v-if="selectedLink.specKey && selectedLink.specId"
              type="button"
              class="task-chip"
              :aria-label="`Open spec ${selectedLink.specKey} in Agents`"
              @click="openLinkedSpec(selectedLink)"
            >
              {{ selectedLink.specKey }}
            </button>
          </div>

          <dl class="meta">
            <dt>Author</dt>
            <dd>@{{ selected.author }}</dd>
            <dt>Base branch</dt>
            <dd class="mono">{{ selected.baseRef }}</dd>
            <dt>Source branch</dt>
            <dd class="mono" :title="selected.headRef">{{ truncateMiddle(selected.headRef, 44) }}</dd>
            <dt>Repository</dt>
            <dd>{{ github.repoSlug }}</dd>
            <dt>Updated</dt>
            <dd>{{ relativeTime(selected.updatedAt) }}</dd>
          </dl>

          <template v-if="gate">
            <div class="section-label">QUALITY CHECKS</div>
            <div class="gate" :class="gate.state" role="group" aria-label="Quality checks">
              <div class="gate-head">
                <span class="gate-dot" aria-hidden="true" />
                <strong>{{ GATE_LABEL[gate.state] }}</strong>
                <span class="gate-hint">Advisory. Merging stays on GitHub.</span>
              </div>
              <ul>
                <li v-for="c in gate.checks" :key="c.label" :class="c.state">
                  <span class="gate-dot" aria-hidden="true" />
                  <span class="gate-label">{{ c.label }}</span>
                  <span class="gate-detail">{{ c.detail }}</span>
                </li>
              </ul>
              <button v-if="pullReview" type="button" class="gate-link" @click="openPullReview">
                Open review findings
              </button>
            </div>
          </template>

          <div class="section-label">ACTIONS</div>
          <button type="button" class="action-row" :aria-expanded="showFiles" @click="onToggleFiles">
            <OpsIcon name="files" />
            <span>Review changed files</span>
            <span v-if="selectedFiles" class="action-count">{{ selectedFiles.length }}</span>
            <OpsIcon name="chevron" :size="12" class="action-chevron" :class="{ open: showFiles }" />
          </button>
          <div v-if="showFiles" class="files">
            <div v-if="ops.pullFilesLoading === selected.number" class="muted">Loading files…</div>
            <div v-else-if="ops.pullFilesError" class="error">{{ ops.pullFilesError }}</div>
            <ul v-else-if="selectedFiles">
              <li v-for="f in selectedFiles" :key="f.filename" :title="f.filename">
                <span class="file-status" :class="f.status">{{ fileStatusLetter(f.status) }}</span>
                <span class="file-name mono">{{ truncateMiddle(f.filename, 48) }}</span>
                <span class="add">+{{ f.additions }}</span>
                <span class="del">−{{ f.deletions }}</span>
              </li>
            </ul>
          </div>
          <button type="button" class="action-row" @click="onInspectChecks">
            <OpsIcon name="actions" />
            <span>Inspect workflow checks</span>
            <OpsIcon name="chevron" :size="12" class="action-chevron" />
          </button>
          <button type="button" class="action-row" :disabled="checkoutBusy" @click="onCheckout">
            <OpsIcon name="worktree" />
            <span>{{ checkoutBusy ? 'Checking out…' : 'Checkout as worktree' }}</span>
            <OpsIcon name="chevron" :size="12" class="action-chevron" />
          </button>
          <button
            v-if="selectedLink"
            type="button"
            class="action-row"
            data-testid="pr-record-ci"
            :disabled="ciBusy"
            @click="onRecordCi"
          >
            <OpsIcon name="actions" />
            <span>{{ ciBusy ? 'Reading CI…' : 'Record CI result' }}</span>
            <OpsIcon name="chevron" :size="12" class="action-chevron" />
          </button>
          <p v-if="ciNote" class="note" role="status">{{ ciNote }}</p>
          <button type="button" class="action-row" @click="onOpenOnGitHub">
            <OpsIcon name="external" />
            <span>Open on GitHub</span>
            <OpsIcon name="chevron" :size="12" class="action-chevron" />
          </button>

          <p v-if="actionNote" class="note">{{ actionNote }}</p>
          <p v-if="actionError" class="error" role="alert">{{ actionError }}</p>
        </div>

        <footer class="insp-foot">
          <AgentLaunchButton label="Review with AI agent" :busy="reviewBusy" @launch="onReview" />
          <p class="foot-hint">
            Checks the PR out into its own worktree and runs a read-only review of its changes against
            the base branch, with structured findings.
          </p>
        </footer>
      </aside>
    </template>
  </div>
</template>

<style scoped>
.task-chip {
  align-self: flex-start;
  max-width: 100%;
  min-width: 0;
  padding: 0 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  background: var(--bg-surface);
  color: var(--text-secondary);
  font-size: 10px;
  line-height: 16px;
  overflow-wrap: anywhere;
}
button.task-chip {
  cursor: pointer;
}
button.task-chip:hover {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}
button.task-chip:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
.link-chips {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
  margin: 4px 0;
}
.gate {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 10px;
  border-radius: 8px;
  border: 1px solid var(--border, rgba(127, 127, 127, 0.3));
  font-size: 12px;
}
.gate ul {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.gate-head,
.gate li {
  display: flex;
  align-items: center;
  gap: 8px;
}
.gate-hint,
.gate-detail {
  color: var(--text-muted, #888);
}
.gate-detail {
  margin-left: auto;
  text-align: right;
}
.gate-label {
  min-width: 64px;
}
.gate-dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  flex: none;
  background: var(--text-muted, #888);
}
.pass > .gate-dot,
.pass > .gate-head > .gate-dot {
  background: var(--status-completed, #3fb950);
}
.fail > .gate-dot,
.fail > .gate-head > .gate-dot {
  background: var(--status-failed, #e5484d);
}
.pending > .gate-dot,
.pending > .gate-head > .gate-dot {
  background: var(--status-running, #f5a524);
}
.gate-link {
  align-self: flex-start;
  background: none;
  border: none;
  padding: 0;
  color: var(--accent, #3b82f6);
  cursor: pointer;
  font: inherit;
}

.pr-view {
  flex: 1;
  display: flex;
  min-height: 0;
  min-width: 0;
}

.pr-list-pane {
  flex: 1;
  min-width: 320px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 16px 20px;
  overflow-y: auto;
}

.list-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.list-head h3 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
}

.seg {
  display: inline-flex;
  gap: 2px;
  padding: 2px;
  border-radius: 7px;
  background: var(--bg-elevated);
}

.seg-btn {
  padding: 3px 10px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.seg-btn.active {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.search {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 10px;
  height: 30px;
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
  background: var(--bg-surface);
  color: var(--text-muted);
}

.search:focus-within {
  border-color: var(--border-strong);
}

.search input {
  flex: 1;
  min-width: 0;
  border: none;
  outline: none;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  font-size: 12.5px;
}

.pr-rows {
  list-style: none;
  margin: 0;
  padding: 0;
}

.pr-row {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 9px 8px;
  border-bottom: 1px solid var(--border-subtle);
  cursor: pointer;
}

.pr-row:hover {
  background: var(--bg-surface);
}

.pr-row.selected {
  background: var(--bg-elevated);
}

.pr-row:focus-visible {
  outline: 2px solid var(--accent);
  outline-offset: -2px;
  border-radius: 6px;
}

.pr-state {
  flex: none;
  display: inline-grid;
  place-items: center;
}

.pr-state.open {
  color: var(--status-completed);
}

.pr-state.draft {
  color: var(--status-ready);
}

.pr-state.merged {
  color: #a78bfa;
}

.pr-state.closed {
  color: var(--status-failed);
}

.pr-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.pr-title {
  font-size: 13px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.pr-meta {
  font-size: 11.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mono {
  font-family: var(--font-mono);
  font-size: 11px;
}

.row-chevron {
  color: var(--text-muted);
}

.empty,
.muted {
  padding: 16px 4px;
  font-size: 12.5px;
  color: var(--text-muted);
}

.pager {
  display: flex;
  justify-content: center;
}

.text-btn {
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.text-btn:hover {
  color: var(--text-primary);
}

.inspector-resizer {
  flex: none;
  width: 4px;
  cursor: col-resize;
  border-left: 1px solid var(--border-subtle);
}

.inspector-resizer:hover {
  background: var(--accent-muted);
}

.pr-inspector {
  flex: none;
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--bg-surface);
}

.insp-head {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 12px 14px 4px;
}

.insp-kicker {
  flex: 1;
  font-size: 12.5px;
  font-weight: 600;
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.icon-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.insp-scroll {
  flex: 1;
  overflow-y: auto;
  padding: 4px 14px 12px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.insp-title {
  margin: 4px 0 0;
  font-size: 15px;
  font-weight: 600;
  line-height: 1.35;
}

.state-pill {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
}

.state-pill i {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: currentColor;
}

.state-pill.open {
  color: var(--status-completed);
}

.state-pill.draft {
  color: var(--status-ready);
}

.state-pill.merged {
  color: #a78bfa;
}

.state-pill.closed {
  color: var(--status-failed);
}

.meta {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 6px 14px;
  margin: 6px 0 4px;
  padding: 10px 0;
  border-top: 1px solid var(--border-subtle);
  border-bottom: 1px solid var(--border-subtle);
  font-size: 12px;
}

.meta dt {
  color: var(--text-muted);
}

.meta dd {
  margin: 0;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.section-label {
  margin-top: 4px;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.06em;
  color: var(--text-muted);
}

.action-row {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 7px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
}

.action-row > span:first-of-type {
  flex: 1;
}

.action-row:hover:not(:disabled) {
  background: var(--bg-hover);
}

.action-row:disabled {
  opacity: 0.6;
  cursor: default;
}

.action-row > .ops-icon:first-child {
  color: var(--text-muted);
}

.action-count {
  font-size: 11px;
  color: var(--text-muted);
}

.action-chevron {
  color: var(--text-muted);
  transition: transform 0.15s ease;
}

.action-chevron.open {
  transform: rotate(90deg);
}

.files ul {
  list-style: none;
  margin: 0;
  padding: 0 0 4px 8px;
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.files li {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 11.5px;
}

.file-status {
  flex: none;
  width: 12px;
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--status-awaiting);
}

.file-status.added {
  color: var(--status-completed);
}

.file-status.removed {
  color: var(--status-failed);
}

.file-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-secondary);
}

.add {
  color: var(--status-completed);
  font-variant-numeric: tabular-nums;
}

.del {
  color: var(--status-failed);
  font-variant-numeric: tabular-nums;
}

.note {
  margin: 0;
  font-size: 11.5px;
  color: var(--status-completed);
  overflow-wrap: anywhere;
}

.error {
  margin: 0;
  font-size: 11.5px;
  color: var(--status-failed);
  overflow-wrap: anywhere;
}

.insp-foot {
  flex: none;
  padding: 10px 14px 14px;
  border-top: 1px solid var(--border-subtle);
}

.foot-hint {
  margin: 6px 0 0;
  font-size: 11px;
  color: var(--text-muted);
}
</style>
