import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import { agentBuildReview, agentParseReview, formatIpcError } from '../ipc/client';
import type {
  AgentProviderId,
  ReviewDepth,
  ReviewDiffScope,
  ReviewFinding,
  ReviewReport,
} from '../ipc/types';
import { buildFixPrompt } from '../utils/codeReview';
import { useAgentsStore } from './agents';

export interface ReviewRun {
  /** The reviewer session's id. */
  reviewSessionId: string;
  /** The session whose changes were reviewed. */
  sourceSessionId: string;
  provider: AgentProviderId;
  depth: ReviewDepth;
  scope: ReviewDiffScope;
  branch: string | null;
  files: string[];
  truncated: boolean;
  status: 'running' | 'done';
  startedAt: number;
  finishedAt: number | null;
  report: ReviewReport | null;
  dismissedIds: string[];
}

/**
 * User-triggered, read-only code review. Nothing here starts a review or a
 * fix round on its own: every reviewer session and every remediation prompt
 * comes from an explicit click (see docs/MASTER_PLAN.md agent rules).
 */
export const useReviewStore = defineStore('review', () => {
  const agents = useAgentsStore();
  const runs = ref<ReviewRun[]>([]);
  const starting = ref(false);
  const error = ref<string | null>(null);

  function latestFor(sessionId: string | null): ReviewRun | null {
    if (!sessionId) return null;
    for (let i = runs.value.length - 1; i >= 0; i -= 1) {
      const r = runs.value[i];
      if (r.sourceSessionId === sessionId || r.reviewSessionId === sessionId) return r;
    }
    return null;
  }

  function isReviewSession(sessionId: string | null): boolean {
    return !!sessionId && runs.value.some((r) => r.reviewSessionId === sessionId);
  }

  function openFindings(run: ReviewRun | null): ReviewFinding[] {
    if (!run?.report) return [];
    return run.report.findings.filter((f) => !run.dismissedIds.includes(f.id));
  }

  const runningCount = computed(() => runs.value.filter((r) => r.status === 'running').length);

  async function startReview(opts: {
    sourceSessionId: string;
    provider: AgentProviderId;
    depth: ReviewDepth;
    scope: ReviewDiffScope;
    requirements: string | null;
    validationSummary: string | null;
    sourceTitle: string;
  }): Promise<ReviewRun | null> {
    if (starting.value) return null;
    starting.value = true;
    error.value = null;
    try {
      const request = await agentBuildReview(opts.sourceSessionId, {
        scope: opts.scope,
        depth: opts.depth,
        requirements: opts.requirements,
        validationSummary: opts.validationSummary,
      });
      const source = agents.sessions.find((s) => s.id === opts.sourceSessionId);
      // Same working directory as the source so the reviewer can read the
      // changed files; always "ask" so nothing it tries is auto-approved.
      const summary = await agents.startAcpSession(opts.provider, {
        workdir: source?.workdir ?? null,
        forceAsk: true,
      });
      if (!summary) {
        error.value = agents.error ?? 'Could not start the review session.';
        return null;
      }
      agents.renameSession(summary.id, `Review: ${opts.sourceTitle}`);
      const run: ReviewRun = {
        reviewSessionId: summary.id,
        sourceSessionId: opts.sourceSessionId,
        provider: opts.provider,
        depth: opts.depth,
        scope: opts.scope,
        branch: request.branch,
        files: request.files,
        truncated: request.truncated,
        status: 'running',
        startedAt: Date.now(),
        finishedAt: null,
        report: null,
        dismissedIds: [],
      };
      runs.value = [...runs.value, run];
      void agents.sendPrompt(request.prompt);
      return run;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    } finally {
      starting.value = false;
    }
  }

  function patch(reviewSessionId: string, update: Partial<ReviewRun>): void {
    runs.value = runs.value.map((r) =>
      r.reviewSessionId === reviewSessionId ? { ...r, ...update } : r,
    );
  }

  async function completeReview(reviewSessionId: string, assistantText: string): Promise<void> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run || run.status !== 'running') return;
    patch(reviewSessionId, { status: 'done', finishedAt: Date.now() });
    try {
      const report = await agentParseReview(assistantText);
      patch(reviewSessionId, { report });
    } catch (err) {
      patch(reviewSessionId, {
        report: {
          verdict: 'unknown',
          summary: '',
          findings: [],
          categories: [],
          parseError: formatIpcError(err),
        },
      });
    }
  }

  function dismiss(reviewSessionId: string, findingIds: string[]): void {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run) return;
    patch(reviewSessionId, {
      dismissedIds: Array.from(new Set([...run.dismissedIds, ...findingIds])),
    });
  }

  /** Sends the open findings to the implementation session — one round per click. */
  async function fixFindings(reviewSessionId: string): Promise<boolean> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    const findings = openFindings(run ?? null);
    if (!run || !findings.length) return false;
    if (!agents.sessions.some((s) => s.id === run.sourceSessionId)) {
      error.value = 'The session that made these changes is closed.';
      return false;
    }
    agents.openSession(run.sourceSessionId);
    void agents.sendPrompt(buildFixPrompt(findings));
    return true;
  }

  function clearError(): void {
    error.value = null;
  }

  return {
    runs,
    starting,
    error,
    runningCount,
    latestFor,
    isReviewSession,
    openFindings,
    startReview,
    completeReview,
    dismiss,
    fixFindings,
    clearError,
  };
});
