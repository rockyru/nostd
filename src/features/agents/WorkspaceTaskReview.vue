<script setup lang="ts">
import { computed, ref } from 'vue';
import { agentReviewDiffstat, formatIpcError, validationCommands } from '../../ipc/client';
import { formatArgv } from '../../utils/traceability';
import type { Orchestration } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useReviewStore } from '../../stores/review';
import { useWorkspaceStore } from '../../stores/workspace';
import { dependencyOrder } from '../../utils/repoDependencies';
import {
  INTEGRATION_REVIEW_FORMAT,
  aggregateWorkspaceReview,
  integrationReviewPrompt,
  type RepoStatInput,
} from '../../utils/workspaceReview';

const props = defineProps<{ orchestration: Orchestration }>();

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const reviews = useReviewStore();
/** Per-repository review in flight (one at a time, like "Review changes"). */
const reviewingRepo = ref<string | null>(null);

const open = ref(false);
const loading = ref(false);
const stats = ref<Record<string, RepoStatInput>>({});
/** SC-10: commands declared in each repository's nostd.yaml (read-only here). */
const declared = ref<Record<string, { id: string; argv: string }[]>>({});
const expanded = ref<Record<string, boolean>>({});
const integrationError = ref<string | null>(null);
const integrationSessionId = ref<string | null>(null);
const startingIntegration = ref(false);

const group = computed(() =>
  workspace.workspaceGroups.find((g) => g.id === props.orchestration.groupId),
);
const names = computed(() =>
  Object.fromEntries((group.value?.repos ?? []).map((r) => [r.workspaceId, r.name])),
);
const review = computed(() =>
  aggregateWorkspaceReview(
    props.orchestration.repos,
    dependencyOrder(group.value?.repos ?? [])?.order ?? null,
    names.value,
    stats.value,
  ),
);
const focusedName = computed(() =>
  workspace.focusedRepoId ? (names.value[workspace.focusedRepoId] ?? null) : null,
);

function isLive(sessionId: string | null): boolean {
  return !!sessionId && agents.sessions.some((s) => s.id === sessionId);
}

async function load(): Promise<void> {
  loading.value = true;
  const next: Record<string, RepoStatInput> = {};
  await Promise.all(
    props.orchestration.repos.map(async (r) => {
      if (!r.sessionId || !isLive(r.sessionId)) return;
      try {
        next[r.repoId] = await agentReviewDiffstat(r.sessionId);
      } catch (err) {
        next[r.repoId] = { error: formatIpcError(err) };
      }
    }),
  );
  stats.value = next;
  loading.value = false;
  const cmds: Record<string, { id: string; argv: string }[]> = {};
  await Promise.all(
    props.orchestration.repos.map(async (r) => {
      try {
        const v = await validationCommands(props.orchestration.groupId, r.repoId);
        cmds[r.repoId] = v.commands.map((c) => ({ id: c.id, argv: formatArgv(c.run) }));
      } catch {
        // Repository gone or unreadable: shown as no check configured.
      }
    }),
  );
  declared.value = cmds;
}

function toggle(): void {
  open.value = !open.value;
  if (open.value) void load();
}

function openSession(sessionId: string): void {
  agents.openSession(sessionId);
  agents.showDashboard = true;
}

/** The latest review of a repository's session (the existing review flow). */
function repoReview(sessionId: string | null) {
  return sessionId ? reviews.latestFor(sessionId) : null;
}

/**
 * Per-repository "Review": the existing read-only review of that session's
 * changes. For a task-linked workspace task the backend links it to the
 * repository's task run (and the approved spec). Commit / publish stay in
 * the repository's own session with its own approval.
 */
async function reviewRepo(repoId: string, sessionId: string, name: string): Promise<void> {
  if (reviewingRepo.value) return;
  reviewingRepo.value = repoId;
  try {
    const run = await reviews.startReview({
      sourceSessionId: sessionId,
      strategyKey: 'manual',
      depth: 'standard',
      scope: 'workingTree',
      requirements: props.orchestration.task,
      validationSummary: null,
      sourceTitle: `${name}: ${props.orchestration.task.split('\n')[0].slice(0, 50)}`,
    });
    if (!run) integrationError.value = reviews.error ?? 'Could not start the review.';
  } finally {
    reviewingRepo.value = null;
  }
}

/** One more read-only session in the focused repository; approvals stay "ask". */
async function startIntegrationReview(): Promise<void> {
  if (startingIntegration.value || !workspace.focusedRepoId) return;
  startingIntegration.value = true;
  integrationError.value = null;
  if (props.orchestration.taskId) {
    // Task-linked (SC-12): structured findings, recorded against the task.
    try {
      const run = await reviews.startIntegrationReview({
        taskId: props.orchestration.taskId,
        provider: props.orchestration.provider,
        profileId: props.orchestration.profileId,
        repoId: workspace.focusedRepoId,
        prompt: integrationReviewPrompt(props.orchestration.task, review.value) + INTEGRATION_REVIEW_FORMAT,
        title: props.orchestration.task.split('\n')[0].slice(0, 50),
      });
      if (run) integrationSessionId.value = run.reviewSessionId;
      else integrationError.value = reviews.error ?? 'Could not start the integration review.';
    } finally {
      startingIntegration.value = false;
    }
    return;
  }
  try {
    const summary = await agents.startAcpSession(props.orchestration.provider, {
      repoId: workspace.focusedRepoId,
      isolate: false,
      forceAsk: true,
      profileId: props.orchestration.profileId,
      focus: false,
    });
    if (!summary) {
      integrationError.value = agents.error ?? 'Could not start the integration review.';
      return;
    }
    agents.renameSession(summary.id, `Integration review: ${props.orchestration.task.split('\n')[0].slice(0, 50)}`);
    integrationSessionId.value = summary.id;
    void agents.sendPromptToSession(summary.id, integrationReviewPrompt(props.orchestration.task, review.value));
  } catch (err) {
    integrationError.value = formatIpcError(err);
  } finally {
    startingIntegration.value = false;
  }
}
</script>

<template>
  <div class="wr">
    <button type="button" class="wr-btn" data-testid="workspace-review-toggle" @click="toggle">
      {{ open ? 'Hide review' : 'Review changes' }}
    </button>
    <div v-if="open" class="wr-body" data-testid="workspace-review">
      <div class="wr-row">
        <span class="wr-total" data-testid="workspace-review-total">
          {{ review.fileCount }} files · +{{ review.additions }} −{{ review.deletions }}
        </span>
        <button type="button" class="wr-link" :disabled="loading" @click="load">
          {{ loading ? 'Loading…' : 'Refresh' }}
        </button>
      </div>
      <div
        v-for="r in review.rows"
        :key="r.repoId"
        class="wr-repo"
        data-testid="workspace-review-repo"
        :data-state="r.state"
      >
        <div class="wr-row">
          <span class="wr-step">{{ r.layer + 1 }}</span>
          <button
            type="button"
            class="wr-name"
            :disabled="r.files.length === 0"
            @click="expanded[r.repoId] = !expanded[r.repoId]"
          >
            {{ r.name }}
          </button>
          <span v-if="r.state === 'ready'" class="wr-stat" data-testid="workspace-review-stat">
            {{ r.files.length }} {{ r.files.length === 1 ? 'file' : 'files' }} · +{{ r.additions }} −{{ r.deletions }}
          </span>
          <span v-else-if="r.state === 'noChanges'" class="wr-stat">No changes</span>
          <span v-else-if="r.state === 'noSession'" class="wr-stat">No live session</span>
          <span v-else class="wr-stat wr-err" :title="r.error ?? ''">Unavailable</span>
          <button
            v-if="isLive(r.sessionId) && r.state === 'ready' && repoReview(r.sessionId)?.status !== 'running'"
            type="button"
            class="wr-link"
            data-testid="workspace-review-repo-review"
            :disabled="!!reviewingRepo || reviews.starting"
            :title="`Read-only review of ${r.name}'s changes; approve and commit it from its session`"
            @click="reviewRepo(r.repoId, r.sessionId!, r.name)"
          >
            {{ reviewingRepo === r.repoId ? 'Starting…' : repoReview(r.sessionId)?.report ? 'Review again' : 'Review' }}
          </button>
          <button
            v-if="isLive(r.sessionId)"
            type="button"
            class="wr-link"
            title="Open the session to review, commit and publish this repository"
            @click="openSession(r.sessionId!)"
          >
            Open
          </button>
        </div>
        <div class="wr-valid" data-testid="workspace-review-validation">
          <template v-if="declared[r.repoId]?.length">
            Checks declared (run them from a spec's Evidence tab):
            <span v-for="c in declared[r.repoId]" :key="c.id" class="wr-check">
              {{ c.id }} <code>{{ c.argv }}</code>
            </span>
          </template>
          <template v-else-if="r.validation.kind === 'none'">Checks: no check configured</template>
        </div>
        <ul v-if="expanded[r.repoId]" class="wr-files">
          <li v-for="f in r.files" :key="f.path">
            <span class="wr-path">{{ f.path }}</span>
            <span class="wr-add">+{{ f.additions }}</span>
            <span class="wr-del">−{{ f.deletions }}</span>
          </li>
        </ul>
      </div>
      <p class="wr-hint">
        Commit and publish each repository from its session ("Open"); every repository needs its
        own approval.<template v-if="orchestration.taskId">
          The integration review's findings are recorded against the task.</template>
      </p>
      <button
        type="button"
        class="wr-btn"
        data-testid="workspace-review-integration"
        :disabled="!focusedName || startingIntegration || loading"
        :title="focusedName ? `Starts a read-only review session in ${focusedName}` : 'Focus a repository first'"
        @click="startIntegrationReview"
      >
        Integration review{{ focusedName ? ` in ${focusedName}` : '' }}
      </button>
      <button
        v-if="integrationSessionId && isLive(integrationSessionId)"
        type="button"
        class="wr-link"
        @click="openSession(integrationSessionId)"
      >
        Open integration review
      </button>
      <p v-if="integrationError" class="wr-hint wr-err">{{ integrationError }}</p>
    </div>
  </div>
</template>

<style scoped>
.wr,
.wr-body {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.wr-btn {
  padding: 4px 8px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}
.wr-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.wr-row {
  display: flex;
  gap: 6px;
  align-items: center;
}
.wr-total {
  flex: 1;
  font-weight: 500;
}
.wr-repo {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 4px 0;
  border-top: 1px solid var(--border-subtle);
}
.wr-step {
  min-width: 14px;
  color: var(--text-secondary);
  font-size: 11px;
}
.wr-name {
  flex: 1;
  text-align: left;
  background: none;
  border: none;
  padding: 0;
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
  overflow: hidden;
  text-overflow: ellipsis;
}
.wr-name:disabled {
  cursor: default;
}
.wr-stat,
.wr-valid,
.wr-hint {
  color: var(--text-secondary);
  font-size: 11px;
}
.wr-valid {
  padding-left: 20px;
}
.wr-hint {
  margin: 0;
}
.wr-err {
  color: var(--danger, #e5484d);
}
.wr-link {
  background: none;
  border: none;
  color: var(--text-secondary);
  cursor: pointer;
  padding: 0 2px;
  font-size: 11px;
  text-decoration: underline;
}
.wr-files {
  list-style: none;
  margin: 0;
  padding: 0 0 0 20px;
  font-size: 11px;
}
.wr-files li {
  display: flex;
  gap: 6px;
}
.wr-path {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.wr-add {
  color: var(--success, #30a46c);
}
.wr-del {
  color: var(--danger, #e5484d);
}
</style>
