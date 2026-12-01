import { computed, ref, toRaw, watch } from 'vue';
import { defineStore } from 'pinia';
import {
  agentBuildReview,
  agentParseReview,
  agentReviewCommit,
  agentReviewPublish,
  agentReviewTreeId,
  formatIpcError,
  projectConfigLoad,
  reviewApprovalRecord,
  reviewImportLegacy,
  reviewRunList,
  reviewFindingSetStatus,
  reviewRunSave,
} from '../ipc/client';
import type {
  AgentBillingMode,
  AgentProviderId,
  RepoReviewPolicy,
  ReviewDepth,
  ReviewDiffScope,
  ReviewFinding,
  ReviewReport,
  ReviewTaskLink,
} from '../ipc/types';
import {
  MAX_AUTO_FIX_ROUNDS,
  atOrAboveSeverity,
  buildApprovalCommitMessage,
  buildApprovalPullBody,
  buildFixPrompt,
  clampAutoFixRounds,
  isAutoFixEligible,
  resolveReviewer,
  type ReviewerChoice,
} from '../utils/codeReview';
import { sameOpenFindings, type FindingDismissal } from '../utils/reviewLifecycle';
import { useAgentsStore } from './agents';

export interface ReviewRun {
  /** The reviewer session's id. */
  reviewSessionId: string;
  /** The session whose changes were reviewed. */
  sourceSessionId: string;
  /** Reviewer provider (may differ from the reviewed session's). */
  provider: AgentProviderId;
  /** Reviewer model, or null for the provider default. */
  model: string | null;
  /** Billing of the reviewed session; gates the auto-fix loop. */
  billingMode: AgentBillingMode;
  /** Billing of the reviewer session. */
  reviewerBillingMode: AgentBillingMode;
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
  /** Repo policy from nostd.yaml at the time of the review. */
  policy: RepoReviewPolicy | null;
  requirements: string | null;
  sourceTitle: string;
  /** Groups the reviews of one auto-fix loop; equals the first review's session id. */
  chainId: string;
  /** 1 for the first review, +1 per automatic re-review. */
  round: number;
  /** Max fix rounds for this chain; 0 when the loop is off. */
  autoFixRounds: number;
  /** Why the loop stopped, once it has. */
  loopEnded: string | null;
  /** Set for pull request reviews; those are advisory and never committed. */
  pull?: { number: number; title: string; baseRef: string; headRef: string } | null;
  /** Working directory of the reviewed session (null = workspace root). */
  workdir?: string | null;
  /** Changed files the reviewer was not shown (excluded paths); a commit still includes them. */
  unreviewedFiles?: string[];
  /** Fingerprint of the reviewed change set; a commit is refused if it changed. */
  treeId: string | null;
  /** Set once the user approved and the commit succeeded. */
  approval: ReviewApproval | null;
  /** Set when the user cancelled the reviewer. */
  outcome?: 'cancelled' | null;
  /** Why each finding was dismissed (ids in `dismissedIds`). */
  dismissals?: Record<string, FindingDismissal>;
  /**
   * 2 = categories marked "passed" only when the reviewer listed them as
   * checked. Reports saved before that rule have no value.
   */
  reportSchema?: 2;
  /** Set by the backend when content was dropped to fit the storage bound. */
  storageTruncated?: boolean;
  /**
   * Task-linked review (SC-11): the reviewer got the approved spec's
   * requirements; the approval binds these spec / plan revisions.
   */
  taskLink?: ReviewTaskLink | null;
  /** Findings marked resolved (stored as finding status, not in the document). */
  resolvedIds?: string[];
  /** Integration review of a workspace task (SC-12); findings recorded against the task. Advisory. */
  integrationTaskId?: string | null;
}

export interface ReviewApproval {
  approvedAt: number;
  sha: string;
  branch: string | null;
  message: string;
  /** Set once the user pushed and opened a pull request. */
  pullUrl?: string | null;
}

/**
 * Legacy localStorage key. Review runs now live in SQLite (SC-03); on first
 * load this key is imported once, then removed.
 */
export const LEGACY_RUNS_KEY = 'nostd.review.runs';
/** Legacy rows the import rejected, kept as a backup. */
export const LEGACY_REJECTED_KEY = 'nostd.review.runs.rejected';
/** Set after the legacy runs were imported (value: when). */
export const RUNS_MIGRATED_KEY = 'nostd.review.runsMigrated';
/** Runs loaded at startup (newest). */
const MAX_LOADED_RUNS = 100;
/** Most legacy rows sent to the import (the old store kept 40). */
const MAX_LEGACY_ROWS = 500;

/**
 * Reports parsed before the reviewer had to list what it checked treated
 * silence as "passed". Without that evidence, show those categories as not
 * checked.
 */
function withoutUnprovenPasses(report: ReviewReport): ReviewReport {
  return {
    ...report,
    categories: report.categories.map((c) =>
      c.status === 'passed' ? { ...c, status: 'notChecked' as const } : c,
    ),
  };
}

/**
 * Prepares a stored run for display. A review still running at shutdown
 * can't finish: its session is gone. Reports from before the "listed as
 * checked" rule never show categories as passed.
 */
function normalizeLoaded(r: ReviewRun): ReviewRun {
  return r.status === 'running'
    ? {
        ...r,
        status: 'done' as const,
        finishedAt: r.finishedAt ?? Date.now(),
        report: r.report ?? {
          verdict: 'unknown' as const,
          summary: '',
          findings: [],
          categories: [],
          parseError: 'The review was interrupted when nostd closed. Run it again.',
        },
        loopEnded: r.autoFixRounds > 0 && !r.loopEnded ? 'Interrupted when nostd closed.' : r.loopEnded,
      }
    : {
        ...r,
        report: r.report && !r.reportSchema ? withoutUnprovenPasses(r.report) : r.report,
        treeId: r.treeId ?? null,
        approval: r.approval ?? null,
        model: r.model ?? null,
        reviewerBillingMode: r.reviewerBillingMode ?? r.billingMode,
      };
}

const AUTO_FIX_KEY = 'nostd.review.autoFixApi';
const AUTO_FIX_ROUNDS_KEY = 'nostd.review.autoFixRounds';
const REVIEWERS_KEY = 'nostd.review.reviewers';

function loadReviewers(): Partial<Record<string, ReviewerChoice>> {
  try {
    const v = JSON.parse(localStorage.getItem(REVIEWERS_KEY) ?? '{}');
    return v && typeof v === 'object' && !Array.isArray(v) ? v : {};
  } catch {
    return {};
  }
}

/**
 * Read-only code review. Reviews start on a click. The only automatic
 * behaviour is the bounded fix → re-review loop, which the user must switch
 * on and which runs only for metered-API providers; subscription and local
 * providers stay one click per round (docs/MASTER_PLAN.md agent rules).
 */
export const useReviewStore = defineStore('review', () => {
  const agents = useAgentsStore();
  const runs = ref<ReviewRun[]>([]);

  // Persistence (SC-03): every changed run object is saved to SQLite. Runs
  // are replaced, never mutated, so a changed reference means a change.
  // Writes run one at a time, and only the latest version of a run is sent.
  const savedRefs = new Map<string, ReviewRun>();
  const pendingSaves = new Map<string, ReviewRun>();
  /** The last failed save per run, until a later save of it succeeds. */
  const saveErrors = new Map<string, unknown>();
  let writes: Promise<void> = Promise.resolve();

  function persist(list: ReviewRun[]): void {
    for (const item of list) {
      // Compare raw objects: reading the ref yields reactive proxies.
      const r = toRaw(item);
      const id = r.reviewSessionId;
      if (savedRefs.get(id) === r) continue;
      savedRefs.set(id, r);
      const queued = pendingSaves.has(id);
      pendingSaves.set(id, r);
      if (queued) continue;
      writes = writes.then(async () => {
        const latest = pendingSaves.get(id);
        pendingSaves.delete(id);
        if (!latest) return;
        try {
          await reviewRunSave(latest, latest.taskLink?.taskRunId ?? null);
          saveErrors.delete(id);
        } catch (err) {
          saveErrors.set(id, err);
          // Forget the failed version so the next change or flush retries it.
          if (savedRefs.get(id) === latest) savedRefs.delete(id);
          console.warn(`nostd: could not save review ${id}: ${formatIpcError(err)}`);
        }
      });
    }
  }
  watch(runs, (v) => persist(v), { deep: false });

  /**
   * Resolves once every change made so far is written (failed saves are
   * retried). With `runId`, rejects with that run's save error if it still
   * could not be saved.
   */
  async function flushSaves(runId?: string): Promise<void> {
    persist(runs.value);
    await writes;
    if (runId && saveErrors.has(runId)) throw saveErrors.get(runId);
  }

  /**
   * Moves the legacy localStorage runs into SQLite once. The key is removed
   * only after the import succeeded; on failure it stays for the next start.
   */
  async function migrateLegacy(): Promise<void> {
    const raw = localStorage.getItem(LEGACY_RUNS_KEY);
    if (raw === null) return;
    try {
      const parsed: unknown = JSON.parse(raw);
      if (!Array.isArray(parsed)) throw new Error('the saved reviews are not a list');
      const rows = parsed.slice(-MAX_LEGACY_ROWS);
      const counts = await reviewImportLegacy(rows);
      if (counts.rejected > 0) {
        // Keep what could not be imported rather than losing it.
        const rejected = new Set(counts.rejectedIndexes ?? []);
        const backup = rejected.size ? rows.filter((_, i) => rejected.has(i)) : rows;
        localStorage.setItem(LEGACY_REJECTED_KEY, JSON.stringify(backup));
        console.warn(`nostd: ${counts.rejected} saved review(s) could not be imported; kept in ${LEGACY_REJECTED_KEY}`);
      }
      localStorage.removeItem(LEGACY_RUNS_KEY);
      localStorage.setItem(RUNS_MIGRATED_KEY, String(Date.now()));
    } catch (err) {
      console.warn(`nostd: saved reviews were not moved to the database yet: ${formatIpcError(err)}`);
    }
  }

  async function hydrate(): Promise<void> {
    await migrateLegacy();
    try {
      const records = await reviewRunList<ReviewRun>({ limit: MAX_LOADED_RUNS });
      const inMemory = new Set(runs.value.map((r) => r.reviewSessionId));
      const loaded: ReviewRun[] = [];
      for (const rec of [...records].reverse()) {
        const id = rec.run.reviewSessionId;
        if (inMemory.has(id)) continue;
        const resolvedIds = (rec.findings ?? []).filter((x) => x.status === 'resolved').map((x) => x.findingId);
        const normalized = normalizeLoaded(rec.run);
        const run = resolvedIds.length ? { ...normalized, resolvedIds } : normalized;
        // Interrupted runs are saved back as finished; the rest are as stored.
        if (run.status === rec.run.status) savedRefs.set(id, run);
        loaded.push(run);
      }
      if (loaded.length) runs.value = [...loaded, ...runs.value];
    } catch (err) {
      console.warn(`nostd: could not load saved reviews: ${formatIpcError(err)}`);
    }
  }
  /** Settles once saved runs are loaded (or loading failed). */
  const ready: Promise<void> = hydrate();
  const starting = ref(false);
  const committing = ref(false);
  const publishing = ref(false);
  const error = ref<string | null>(null);
  const stoppedChains = ref<string[]>([]);
  /** Current change-set fingerprint per reviewed session; compared with a run's treeId. */
  const currentTreeIds = ref<Record<string, string | null>>({});

  const autoFixApi = ref(localStorage.getItem(AUTO_FIX_KEY) === '1');
  const autoFixRounds = ref(clampAutoFixRounds(Number(localStorage.getItem(AUTO_FIX_ROUNDS_KEY) ?? 2)));
  watch(autoFixApi, (v) => localStorage.setItem(AUTO_FIX_KEY, v ? '1' : '0'));
  watch(autoFixRounds, (v) => localStorage.setItem(AUTO_FIX_ROUNDS_KEY, String(v)));

  /** Reviewer per strategy key; missing = same provider as the session. */
  const reviewers = ref<Partial<Record<string, ReviewerChoice>>>(loadReviewers());
  watch(reviewers, (v) => localStorage.setItem(REVIEWERS_KEY, JSON.stringify(v)));

  function setReviewer(strategyKey: string, choice: ReviewerChoice): void {
    const next = { ...reviewers.value };
    if (choice.provider === 'same') delete next[strategyKey];
    else next[strategyKey] = { provider: choice.provider, model: choice.model.trim() || 'default' };
    reviewers.value = next;
  }

  function setAutoFix(enabled: boolean, rounds?: number): void {
    autoFixApi.value = enabled;
    if (rounds !== undefined) autoFixRounds.value = clampAutoFixRounds(rounds);
  }

  function latestFor(sessionId: string | null): ReviewRun | null {
    if (!sessionId) return null;
    for (let i = runs.value.length - 1; i >= 0; i -= 1) {
      const r = runs.value[i];
      if (r.sourceSessionId === sessionId || r.reviewSessionId === sessionId) return r;
    }
    return null;
  }

  function pullSourceId(number: number): string {
    return `pr:${number}`;
  }

  function latestForPull(number: number): ReviewRun | null {
    return latestFor(pullSourceId(number));
  }

  /**
   * Read-only review of a pull request checked out in its own worktree:
   * diffs the branch against its base. Advisory only: no fix loop, no commit.
   */
  async function startPullReview(opts: {
    provider: AgentProviderId;
    pull: { number: number; title: string; baseRef: string; headRef: string };
    workdir: string;
    depth: ReviewDepth;
  }): Promise<ReviewRun | null> {
    if (starting.value) return null;
    starting.value = true;
    error.value = null;
    try {
      const requirements = `Pull request #${opts.pull.number}: ${opts.pull.title}`;
      const [request, policy] = await Promise.all([
        agentBuildReview(
          null,
          { scope: 'branch', baseRef: opts.pull.baseRef, depth: opts.depth, requirements, validationSummary: null },
          opts.workdir,
        ),
        loadPolicy(),
      ]);
      const summary = await agents.startAcpSession(opts.provider, { workdir: opts.workdir, forceAsk: true });
      if (!summary) {
        error.value = agents.error ?? 'Could not start the review session.';
        return null;
      }
      agents.renameSession(summary.id, `Review PR #${opts.pull.number}`);
      const billing: AgentBillingMode = summary.billingMode ?? 'unknown';
      const run: ReviewRun = {
        reviewSessionId: summary.id,
        sourceSessionId: pullSourceId(opts.pull.number),
        provider: opts.provider,
        model: null,
        billingMode: billing,
        reviewerBillingMode: billing,
        depth: opts.depth,
        scope: 'branch',
        branch: request.branch,
        files: request.files,
        truncated: request.truncated,
        unreviewedFiles: request.unreviewedFiles ?? [],
        status: 'running',
        startedAt: Date.now(),
        finishedAt: null,
        report: null,
        dismissedIds: [],
        policy,
        requirements,
        sourceTitle: `PR #${opts.pull.number}: ${opts.pull.title}`,
        chainId: summary.id,
        round: 1,
        autoFixRounds: 0,
        loopEnded: null,
        treeId: null,
        approval: null,
        pull: opts.pull,
        workdir: opts.workdir,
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

  /**
   * Integration review of a task-linked workspace task (SC-12): a read-only
   * session whose structured findings are recorded against the task.
   * Advisory: never approved or committed; each repository keeps its own
   * review and approval.
   */
  async function startIntegrationReview(opts: {
    taskId: string;
    provider: AgentProviderId;
    profileId: string | null;
    repoId: string;
    prompt: string;
    title: string;
  }): Promise<ReviewRun | null> {
    if (starting.value) return null;
    starting.value = true;
    error.value = null;
    try {
      const summary = await agents.startAcpSession(opts.provider, {
        repoId: opts.repoId,
        isolate: false,
        forceAsk: true,
        profileId: opts.profileId,
        focus: false,
      });
      if (!summary) {
        error.value = agents.error ?? 'Could not start the integration review.';
        return null;
      }
      agents.renameSession(summary.id, `Integration review: ${opts.title}`);
      const billing: AgentBillingMode = summary.billingMode ?? 'unknown';
      const run: ReviewRun = {
        reviewSessionId: summary.id,
        sourceSessionId: `task:${opts.taskId}`,
        provider: opts.provider,
        model: null,
        billingMode: billing,
        reviewerBillingMode: billing,
        depth: 'standard',
        scope: 'workingTree',
        branch: null,
        files: [],
        truncated: false,
        status: 'running',
        startedAt: Date.now(),
        finishedAt: null,
        report: null,
        dismissedIds: [],
        policy: null,
        requirements: null,
        sourceTitle: `Integration: ${opts.title}`,
        chainId: summary.id,
        round: 1,
        autoFixRounds: 0,
        loopEnded: null,
        treeId: null,
        approval: null,
        integrationTaskId: opts.taskId,
      };
      runs.value = [...runs.value, run];
      void agents.sendPromptToSession(summary.id, opts.prompt);
      return run;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    } finally {
      starting.value = false;
    }
  }

  /** Integration reviews recorded against a task, oldest first. */
  function integrationRunsFor(taskId: string): ReviewRun[] {
    return runs.value.filter((r) => r.integrationTaskId === taskId);
  }

  function isReviewSession(sessionId: string | null): boolean {
    return !!sessionId && runs.value.some((r) => r.reviewSessionId === sessionId);
  }

  /** Findings not dismissed and at or above the repo's minimum severity. */
  function openFindings(run: ReviewRun | null): ReviewFinding[] {
    if (!run?.report) return [];
    const min = run.policy?.minSeverity ?? null;
    const resolved = run.resolvedIds ?? [];
    return run.report.findings.filter(
      (f) => !run.dismissedIds.includes(f.id) && !resolved.includes(f.id) && atOrAboveSeverity(f.severity, min),
    );
  }

  /** Findings hidden by the repo's minimum severity. */
  function belowThresholdCount(run: ReviewRun | null): number {
    if (!run?.report) return 0;
    const min = run.policy?.minSeverity ?? null;
    return run.report.findings.filter((f) => !atOrAboveSeverity(f.severity, min)).length;
  }

  /**
   * Open findings of the latest uncommitted review of each session, for the
   * Editor. Only reviews of the workspace root itself: paths in a linked
   * worktree would point at different files.
   */
  function editorFindings(workspaceRoot: string | null): ReviewFinding[] {
    const latest = new Map<string, ReviewRun>();
    for (const r of runs.value) latest.set(r.sourceSessionId, r);
    const norm = (p: string) => p.replace(/[\\/]+$/, '');
    const out: ReviewFinding[] = [];
    for (const r of latest.values()) {
      if (r.status !== 'done' || r.approval) continue;
      if (r.workdir && (!workspaceRoot || norm(r.workdir) !== norm(workspaceRoot))) continue;
      out.push(...openFindings(r));
    }
    return out;
  }

  function isLoopActive(run: ReviewRun | null): boolean {
    return !!run && run.autoFixRounds > 0 && !run.loopEnded && !stoppedChains.value.includes(run.chainId);
  }

  const runningCount = computed(() => runs.value.filter((r) => r.status === 'running').length);

  function patch(reviewSessionId: string, update: Partial<ReviewRun>): void {
    runs.value = runs.value.map((r) =>
      r.reviewSessionId === reviewSessionId ? { ...r, ...update } : r,
    );
  }

  async function loadPolicy(): Promise<RepoReviewPolicy | null> {
    try {
      return (await projectConfigLoad())?.reviewPolicy ?? null;
    } catch {
      // A malformed nostd.yaml should not block a review.
      return null;
    }
  }

  async function startReview(opts: {
    sourceSessionId: string;
    /** Reviewer provider/model; defaults to the strategy's reviewer setting. */
    provider?: AgentProviderId;
    model?: string | null;
    strategyKey?: string;
    depth: ReviewDepth;
    scope: ReviewDiffScope;
    requirements: string | null;
    validationSummary: string | null;
    sourceTitle: string;
    chain?: { id: string; round: number; autoFixRounds: number };
  }): Promise<ReviewRun | null> {
    if (starting.value) return null;
    starting.value = true;
    error.value = null;
    try {
      const source = agents.sessions.find((s) => s.id === opts.sourceSessionId);
      const billingMode: AgentBillingMode = source?.billingMode ?? 'unknown';
      if (!source) {
        error.value = 'The session to review is closed.';
        return null;
      }
      const resolved = opts.provider
        ? { provider: opts.provider, model: opts.model ?? null }
        : resolveReviewer(reviewers.value, opts.strategyKey ?? 'manual', source.provider);
      const [request, policy] = await Promise.all([
        agentBuildReview(opts.sourceSessionId, {
          scope: opts.scope,
          depth: opts.depth,
          requirements: opts.requirements,
          validationSummary: opts.validationSummary,
        }),
        loadPolicy(),
      ]);
      // Same working directory as the source so the reviewer can read the
      // changed files; always "ask" so nothing it tries is auto-approved.
      const summary = await agents.startAcpSession(resolved.provider, {
        workdir: source?.workdir ?? null,
        forceAsk: true,
      });
      if (!summary) {
        error.value = agents.error ?? 'Could not start the review session.';
        return null;
      }
      agents.setSessionModelOverride(summary.id, resolved.model);
      const reviewerBillingMode: AgentBillingMode =
        summary.billingMode ??
        agents.providers.find((p) => p.provider === resolved.provider)?.billingMode ??
        'unknown';
      const round = opts.chain?.round ?? 1;
      agents.renameSession(
        summary.id,
        round > 1 ? `Review ${round}: ${opts.sourceTitle}` : `Review: ${opts.sourceTitle}`,
      );
      const loopRounds =
        opts.chain?.autoFixRounds ??
        (autoFixApi.value && isAutoFixEligible(billingMode) && isAutoFixEligible(reviewerBillingMode)
          ? autoFixRounds.value
          : 0);
      const run: ReviewRun = {
        reviewSessionId: summary.id,
        sourceSessionId: opts.sourceSessionId,
        provider: resolved.provider,
        model: resolved.model,
        billingMode,
        reviewerBillingMode,
        depth: opts.depth,
        scope: opts.scope,
        branch: request.branch,
        files: request.files,
        truncated: request.truncated,
        unreviewedFiles: request.unreviewedFiles ?? [],
        status: 'running',
        startedAt: Date.now(),
        finishedAt: null,
        report: null,
        dismissedIds: [],
        policy,
        requirements: opts.requirements,
        sourceTitle: opts.sourceTitle,
        chainId: opts.chain?.id ?? summary.id,
        round,
        autoFixRounds: loopRounds,
        loopEnded: null,
        treeId: request.treeId ?? null,
        approval: null,
        workdir: source.workdir ?? null,
        taskLink: request.taskLink ?? null,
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

  async function completeReview(
    reviewSessionId: string,
    assistantText: string,
    /** The reviewer session's error (quota, auth, crash) when its turn failed. */
    failure: string | null = null,
  ): Promise<void> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run || run.status !== 'running') return;
    patch(reviewSessionId, { status: 'done', finishedAt: Date.now() });
    let report: ReviewReport;
    try {
      report = await agentParseReview(assistantText, run.taskLink?.requirementIds ?? null);
      if (report.parseError && failure?.trim()) {
        report = { ...report, parseError: `The reviewer stopped with an error: ${failure.trim()}` };
      }
    } catch (err) {
      report = {
        verdict: 'unknown',
        summary: '',
        findings: [],
        categories: [],
        parseError: formatIpcError(err),
      };
    }
    patch(reviewSessionId, { report, reportSchema: 2 });
    await continueLoop(reviewSessionId);
  }

  /**
   * Bounded auto-fix loop for metered-API sessions: send open findings to the
   * implementation session, wait for that turn, then re-review. Stops when the
   * review is clean, on a parse error, at the round cap, or when the user stops it.
   */
  async function continueLoop(reviewSessionId: string): Promise<void> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run || !isLoopActive(run)) return;
    // Re-check eligibility every round; never loop on subscription or local billing.
    // Both the fixing session and the reviewer run unattended, so both must be metered.
    if (!isAutoFixEligible(run.billingMode) || !isAutoFixEligible(run.reviewerBillingMode)) {
      patch(reviewSessionId, {
        loopEnded: 'Auto-fix runs only when both the session and the reviewer use metered API providers.',
      });
      return;
    }
    if (run.report?.parseError) {
      patch(reviewSessionId, { loopEnded: 'Stopped: the review result could not be read.' });
      return;
    }
    if (!openFindings(run).length) {
      patch(reviewSessionId, { loopEnded: 'Clean review. Ready for your approval.' });
      return;
    }
    // Task-linked reviews also stop when a fix round made no progress: the
    // same open findings two rounds in a row (SC-11).
    const prev = run.taskLink && run.round > 1 ? previousRound(run) : null;
    if (prev && prev.chainId === run.chainId && sameOpenFindings(openFindings(prev), openFindings(run))) {
      patch(reviewSessionId, {
        loopEnded: 'Stopped: no progress. The same findings stayed open two rounds in a row.',
      });
      return;
    }
    if (run.round > run.autoFixRounds) {
      patch(reviewSessionId, {
        loopEnded: `Stopped after ${run.autoFixRounds} fix round${run.autoFixRounds === 1 ? '' : 's'}. Remaining findings need you.`,
      });
      return;
    }

    const sent = await fixFindings(reviewSessionId, { awaitTurn: true });
    const after = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!sent || !after || !isLoopActive(after)) return;
    patch(reviewSessionId, { loopEnded: `Fix round ${run.round} sent; re-reviewing.` });

    await startReview({
      sourceSessionId: run.sourceSessionId,
      provider: run.provider,
      model: run.model,
      depth: run.depth,
      scope: run.scope,
      requirements: run.requirements,
      validationSummary: null,
      sourceTitle: run.sourceTitle,
      chain: { id: run.chainId, round: run.round + 1, autoFixRounds: run.autoFixRounds },
    });
  }

  /**
   * Stops a running review. The reviewer session stays open for inspection;
   * the run is marked cancelled so it can't be approved.
   */
  async function cancelReview(reviewSessionId: string): Promise<void> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run || run.status !== 'running') return;
    patch(reviewSessionId, {
      status: 'done',
      finishedAt: Date.now(),
      outcome: 'cancelled',
      report: {
        verdict: 'unknown',
        summary: '',
        findings: [],
        categories: [],
        parseError: 'Review cancelled.',
      },
      loopEnded: run.autoFixRounds > 0 && !run.loopEnded ? 'Stopped by you.' : run.loopEnded,
    });
    if (run.autoFixRounds > 0) stopLoop(run.chainId);
    if (agents.sessions.some((s) => s.id === reviewSessionId)) {
      await agents.stopPrompt(reviewSessionId);
    }
  }

  /**
   * The review before this one of the same change set: the previous round of
   * an auto-fix chain, or the last earlier finished review of the same session.
   */
  function previousRound(run: ReviewRun | null): ReviewRun | null {
    if (!run || run.pull) return null;
    if (run.round > 1) {
      const inChain = runs.value.find((r) => r.chainId === run.chainId && r.round === run.round - 1);
      if (inChain) return inChain;
    }
    let best: ReviewRun | null = null;
    for (const r of runs.value) {
      if (r === run || r.sourceSessionId !== run.sourceSessionId || r.pull) continue;
      if (r.status !== 'done' || !r.report || r.report.parseError || r.startedAt >= run.startedAt) continue;
      if (!best || r.startedAt > best.startedAt) best = r;
    }
    return best;
  }

  /**
   * Reads the reviewed session's current change-set fingerprint so a review
   * can show as outdated once files change. Unknown (null) when the session
   * is closed, for pull reviews, or when Git can't tell.
   */
  const treeChecksInFlight = new Set<string>();
  const lastTreeCheckAt = new Map<string, number>();
  /** Minimum gap between unforced checks (e.g. on window focus). */
  const TREE_CHECK_INTERVAL_MS = 5000;

  async function refreshTreeId(run: ReviewRun | null, opts: { force?: boolean } = {}): Promise<void> {
    if (!run || run.pull || run.scope === 'branch' || run.approval) return;
    const sid = run.sourceSessionId;
    if (!agents.sessions.some((s) => s.id === sid)) {
      currentTreeIds.value = { ...currentTreeIds.value, [sid]: null };
      return;
    }
    if (treeChecksInFlight.has(sid)) return;
    const last = lastTreeCheckAt.get(sid) ?? 0;
    if (!opts.force && Date.now() - last < TREE_CHECK_INTERVAL_MS) return;
    treeChecksInFlight.add(sid);
    lastTreeCheckAt.set(sid, Date.now());
    let tree: string | null = null;
    try {
      tree = await agentReviewTreeId(sid, run.scope);
    } catch {
      tree = null;
    } finally {
      treeChecksInFlight.delete(sid);
    }
    currentTreeIds.value = { ...currentTreeIds.value, [sid]: tree };
  }

  function currentTreeIdFor(run: ReviewRun | null): string | null {
    return run ? (currentTreeIds.value[run.sourceSessionId] ?? null) : null;
  }

  /** Reviews of one chain, oldest first. */
  function chainRuns(chainId: string): ReviewRun[] {
    return runs.value.filter((r) => r.chainId === chainId).sort((a, b) => a.round - b.round);
  }

  /** Why "Approve & commit" is unavailable for `run`, or null when it is allowed. */
  function approvalBlocker(run: ReviewRun | null): string | null {
    if (!run) return 'No review yet.';
    if (run.pull) return 'Pull request reviews are advisory; merge on GitHub.';
    if (run.integrationTaskId) return "Integration reviews are advisory; approve each repository's own review.";
    if (run.approval) return 'Already committed.';
    if (run.status !== 'done' || !run.report) return 'The review is still running.';
    if (run.report.parseError) return 'The review result could not be read. Run it again.';
    if (latestFor(run.sourceSessionId) !== run) return 'A newer review exists.';
    if (isLoopActive(run)) return 'The auto-fix loop is still running.';
    if (openFindings(run).length) return 'Fix or dismiss the open findings first.';
    if (!run.treeId) return 'This review has no change-set fingerprint. Run it again.';
    const current = currentTreeIdFor(run);
    if (current && current !== run.treeId) {
      return 'The files changed since this review. Run another review.';
    }
    if (!agents.sessions.some((s) => s.id === run.sourceSessionId)) {
      return 'Open the session that made these changes to commit them.';
    }
    return null;
  }

  function defaultCommitMessage(run: ReviewRun | null): string {
    return run ? buildApprovalCommitMessage(chainRuns(run.chainId)) : '';
  }

  /**
   * The human approval gate: commits only on the user's click, only the exact
   * change set that was reviewed (the backend checks the tree fingerprint).
   */
  async function approveAndCommit(reviewSessionId: string, message: string): Promise<boolean> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    const blocker = approvalBlocker(run ?? null);
    if (!run || blocker) {
      error.value = blocker;
      return false;
    }
    if (committing.value) return false;
    committing.value = true;
    error.value = null;
    try {
      // The backend only commits against a recorded, unused approval of the
      // stored review, so the run (with its dismissals) must be saved first.
      await flushSaves(run.reviewSessionId);
      await reviewApprovalRecord(run.reviewSessionId, run.treeId as string, 'approved');
      const res = await agentReviewCommit({
        sourceSessionId: run.sourceSessionId,
        scope: run.scope,
        approvedTree: run.treeId as string,
        message,
        reviewRunId: run.reviewSessionId,
      });
      patch(reviewSessionId, {
        approval: { approvedAt: Date.now(), sha: res.sha, branch: res.branch, message: message.trim() },
      });
      return true;
    } catch (err) {
      error.value = formatIpcError(err);
      return false;
    } finally {
      committing.value = false;
    }
  }

  function defaultPullBody(run: ReviewRun | null): string {
    return run ? buildApprovalPullBody(chainRuns(run.chainId)) : '';
  }

  /** Pushes the approved commit (never forced) and opens a PR; user click only. */
  async function publishApproved(
    reviewSessionId: string,
    opts: { base: string; title: string; body: string; draft: boolean },
  ): Promise<boolean> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run?.approval || run.approval.pullUrl || publishing.value) return false;
    publishing.value = true;
    error.value = null;
    try {
      const res = await agentReviewPublish({
        sourceSessionId: agents.sessions.some((s) => s.id === run.sourceSessionId) ? run.sourceSessionId : null,
        approvedSha: run.approval.sha,
        ...opts,
        reviewRunId: run.reviewSessionId,
      });
      patch(reviewSessionId, { approval: { ...run.approval, pullUrl: res.url || `opened from ${res.branch}` } });
      return true;
    } catch (err) {
      error.value = formatIpcError(err);
      return false;
    } finally {
      publishing.value = false;
    }
  }

  function stopLoop(chainId: string): void {
    if (!stoppedChains.value.includes(chainId)) stoppedChains.value = [...stoppedChains.value, chainId];
    runs.value = runs.value.map((r) =>
      r.chainId === chainId && !r.loopEnded ? { ...r, loopEnded: 'Stopped by you.' } : r,
    );
  }

  function dismiss(reviewSessionId: string, findingIds: string[], reason?: string): void {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run) return;
    const dismissals = { ...(run.dismissals ?? {}) };
    const clean = reason?.trim();
    if (clean) {
      for (const id of findingIds) dismissals[id] = { reason: clean, at: Date.now() };
    }
    patch(reviewSessionId, {
      dismissedIds: Array.from(new Set([...run.dismissedIds, ...findingIds])),
      dismissals,
    });
  }

  /** Sends the open findings to the implementation session — one round per call. */
  async function fixFindings(
    reviewSessionId: string,
    opts: { awaitTurn?: boolean } = {},
  ): Promise<boolean> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    const findings = openFindings(run ?? null);
    if (!run || !findings.length) return false;
    if (run.pull) {
      error.value = 'Check out the pull request as a worktree and ask an agent there to fix these.';
      return false;
    }
    if (!agents.sessions.some((s) => s.id === run.sourceSessionId)) {
      error.value = 'The session that made these changes is closed.';
      return false;
    }
    agents.openSession(run.sourceSessionId);
    const turn = agents.sendPrompt(buildFixPrompt(findings));
    if (opts.awaitTurn) await turn;
    else void turn;
    return true;
  }

  /**
   * Marks one finding resolved (SC-03 `review_finding_set_status`). Distinct
   * from dismissing: resolved means fixed, dismissed means not a problem.
   */
  async function resolveFinding(reviewSessionId: string, findingId: string): Promise<boolean> {
    const run = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
    if (!run?.report?.findings.some((f) => f.id === findingId)) return false;
    try {
      await flushSaves(reviewSessionId);
      await reviewFindingSetStatus(reviewSessionId, findingId, 'resolved');
      const latest = runs.value.find((r) => r.reviewSessionId === reviewSessionId);
      if (latest) {
        patch(reviewSessionId, {
          resolvedIds: Array.from(new Set([...(latest.resolvedIds ?? []), findingId])),
        });
      }
      return true;
    } catch (err) {
      error.value = formatIpcError(err);
      return false;
    }
  }

  function clearError(): void {
    error.value = null;
  }

  return {
    runs,
    ready,
    flushSaves,
    starting,
    committing,
    publishing,
    error,
    runningCount,
    autoFixApi,
    autoFixRounds,
    maxAutoFixRounds: MAX_AUTO_FIX_ROUNDS,
    setAutoFix,
    reviewers,
    setReviewer,
    latestFor,
    isReviewSession,
    openFindings,
    belowThresholdCount,
    editorFindings,
    latestForPull,
    startPullReview,
    startIntegrationReview,
    integrationRunsFor,
    isLoopActive,
    startReview,
    completeReview,
    cancelReview,
    previousRound,
    refreshTreeId,
    currentTreeIdFor,
    currentTreeIds,
    stopLoop,
    chainRuns,
    approvalBlocker,
    defaultCommitMessage,
    approveAndCommit,
    defaultPullBody,
    publishApproved,
    dismiss,
    resolveFinding,
    fixFindings,
    clearError,
  };
});
