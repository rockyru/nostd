import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import * as ipc from '../ipc/client';
import type { AgentSessionSummary, ReviewReport } from '../ipc/types';
import { useAgentsStore } from '../stores/agents';
import { LEGACY_REJECTED_KEY, LEGACY_RUNS_KEY, RUNS_MIGRATED_KEY, useReviewStore, type ReviewRun } from '../stores/review';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    agentParseReview: vi.fn(),
    agentReviewTreeId: vi.fn(),
    agentCancelPrompt: vi.fn(async () => ({})),
    agentReviewCommit: vi.fn(),
    reviewRunSave: vi.fn(async (run: unknown) => ({ run, taskRunId: null, findings: [] })),
    reviewRunList: vi.fn(async () => []),
    reviewImportLegacy: vi.fn(async () => ({ imported: 0, skipped: 0, rejected: 0, rejectedIndexes: [] })),
    reviewApprovalRecord: vi.fn(),
    reviewFindingSetStatus: vi.fn(async () => ({})),
    onAgentPermissionRequest: vi.fn(async () => () => {}),
    onAgentStateChanged: vi.fn(async () => () => {}),
  };
});

/** Real-shaped git tree ids (the backend only accepts hex). */
const TREE_1 = 'a1b2c3d4'.repeat(5);
const TREE_2 = '0f9e8d7c'.repeat(5);

function session(id: string): AgentSessionSummary {
  return {
    id,
    provider: 'claude-terminal',
    billingMode: 'subscription',
    state: 'ready',
    remoteSessionId: null,
    authMethods: [],
    agentName: null,
    agentVersion: null,
    lastError: null,
  } as AgentSessionSummary;
}

const cleanReport: ReviewReport = {
  verdict: 'approve',
  summary: '',
  findings: [],
  categories: [],
  parseError: null,
};

function run(over: Partial<ReviewRun> = {}): ReviewRun {
  return {
    reviewSessionId: 'rev',
    sourceSessionId: 'src',
    provider: 'claude-terminal',
    model: null,
    billingMode: 'subscription',
    reviewerBillingMode: 'subscription',
    depth: 'standard',
    scope: 'workingTree',
    branch: 'main',
    files: ['a.ts'],
    truncated: false,
    status: 'done',
    startedAt: 0,
    finishedAt: 1000,
    report: cleanReport,
    dismissedIds: [],
    policy: null,
    requirements: null,
    sourceTitle: 'Task',
    chainId: 'rev',
    round: 1,
    autoFixRounds: 0,
    loopEnded: null,
    treeId: TREE_1,
    approval: null,
    ...over,
  };
}

describe('review store lifecycle actions', () => {
  beforeEach(() => {
    localStorage.clear();
    setActivePinia(createPinia());
    vi.mocked(ipc.agentParseReview).mockReset();
    vi.mocked(ipc.agentReviewTreeId).mockReset();
    vi.mocked(ipc.reviewRunSave).mockClear();
    vi.mocked(ipc.reviewRunList).mockReset().mockResolvedValue([]);
    vi.mocked(ipc.reviewImportLegacy).mockReset().mockResolvedValue({ imported: 0, skipped: 0, rejected: 0, rejectedIndexes: [] });
  });

  it('cancels a running review so it cannot be approved', async () => {
    const agents = useAgentsStore();
    agents.sessions = [session('src'), session('rev')];
    const review = useReviewStore();
    review.runs = [run({ status: 'running', report: null, finishedAt: null })];
    await review.cancelReview('rev');
    const r = review.runs[0];
    expect(r.status).toBe('done');
    expect(r.outcome).toBe('cancelled');
    expect(r.report?.parseError).toBe('Review cancelled.');
    expect(review.approvalBlocker(r)).toBe('The review result could not be read. Run it again.');
  });

  it('records why a finding was dismissed', () => {
    const review = useReviewStore();
    review.runs = [run()];
    review.dismiss('rev', ['f1', 'f2'], 'False positive');
    expect(review.runs[0].dismissedIds).toEqual(['f1', 'f2']);
    expect(review.runs[0].dismissals?.f1.reason).toBe('False positive');
  });

  it("shows the reviewer's own error when its turn failed (e.g. out of quota)", async () => {
    vi.mocked(ipc.agentParseReview).mockResolvedValue({
      ...cleanReport,
      verdict: 'unknown',
      parseError: 'The reviewer did not return a nostd-review block.',
    });
    const review = useReviewStore();
    review.runs = [run({ status: 'running', report: null, finishedAt: null })];
    await review.completeReview('rev', '', "You've hit your usage limit");
    expect(review.runs[0].report?.parseError).toBe(
      "The reviewer stopped with an error: You've hit your usage limit",
    );
  });

  it('blocks approval once the files changed after the review', async () => {
    const agents = useAgentsStore();
    agents.sessions = [session('src')];
    const review = useReviewStore();
    review.runs = [run()];
    vi.mocked(ipc.agentReviewTreeId).mockResolvedValue(TREE_1);
    await review.refreshTreeId(review.runs[0], { force: true });
    expect(review.approvalBlocker(review.runs[0])).toBeNull();

    vi.mocked(ipc.agentReviewTreeId).mockResolvedValue(TREE_2);
    await review.refreshTreeId(review.runs[0], { force: true });
    expect(review.currentTreeIdFor(review.runs[0])).toBe(TREE_2);
    expect(review.approvalBlocker(review.runs[0])).toBe(
      'The files changed since this review. Run another review.',
    );
  });

  it('does not read a fingerprint for closed sessions or pull reviews', async () => {
    const review = useReviewStore();
    review.runs = [run()];
    await review.refreshTreeId(review.runs[0]);
    expect(review.currentTreeIdFor(review.runs[0])).toBeNull();
    await review.refreshTreeId(run({ pull: { number: 1, title: 't', baseRef: 'main', headRef: 'x' } }));
    expect(ipc.agentReviewTreeId).not.toHaveBeenCalled();
  });

  it('throttles unforced fingerprint checks and never runs two at once', async () => {
    const agents = useAgentsStore();
    agents.sessions = [session('src')];
    const review = useReviewStore();
    review.runs = [run()];
    let release: (v: string) => void = () => {};
    vi.mocked(ipc.agentReviewTreeId).mockImplementation(
      () => new Promise<string>((resolve) => (release = resolve)),
    );
    const first = review.refreshTreeId(review.runs[0], { force: true });
    await review.refreshTreeId(review.runs[0], { force: true }); // in flight: skipped
    expect(ipc.agentReviewTreeId).toHaveBeenCalledTimes(1);
    release(TREE_1);
    await first;
    await review.refreshTreeId(review.runs[0]); // unforced within 5 s: skipped
    expect(ipc.agentReviewTreeId).toHaveBeenCalledTimes(1);
    vi.mocked(ipc.agentReviewTreeId).mockResolvedValue(TREE_1);
    await review.refreshTreeId(review.runs[0], { force: true });
    expect(ipc.agentReviewTreeId).toHaveBeenCalledTimes(2);
  });

  it('shows old saved reports without unproven "Passed" categories', async () => {
    const legacy = run({
      report: {
        ...cleanReport,
        categories: [
          { category: 'security', status: 'passed', count: 0 },
          { category: 'quality', status: 'findings', count: 1 },
        ],
      },
    });
    const current = run({
      reviewSessionId: 'new',
      reportSchema: 2,
      report: { ...cleanReport, categories: [{ category: 'security', status: 'passed', count: 0 }] },
    });
    // Newest first, as the backend lists them.
    vi.mocked(ipc.reviewRunList).mockResolvedValue([
      { run: current, taskRunId: null, findings: [] },
      { run: legacy, taskRunId: null, findings: [] },
    ]);
    setActivePinia(createPinia());
    const review = useReviewStore();
    await review.ready;
    expect(review.runs[0].report?.categories.map((c) => c.status)).toEqual(['notChecked', 'findings']);
    expect(review.runs[1].report?.categories[0].status).toBe('passed');
  });

  it('compares a manual re-review with the last finished review of the same session', () => {
    const review = useReviewStore();
    const older = run({ reviewSessionId: 'r1', chainId: 'r1', startedAt: 1 });
    const failed = run({
      reviewSessionId: 'r2',
      chainId: 'r2',
      startedAt: 2,
      report: { ...cleanReport, parseError: 'quota' },
    });
    const latest = run({ reviewSessionId: 'r3', chainId: 'r3', startedAt: 3 });
    const otherSession = run({ reviewSessionId: 'x', chainId: 'x', sourceSessionId: 'other', startedAt: 2 });
    review.runs = [older, failed, otherSession, latest];
    expect(review.previousRound(review.runs[3])?.reviewSessionId).toBe('r1');
    expect(review.previousRound(review.runs[0])).toBeNull();
  });

  it('finds the previous round of a chain', () => {
    const review = useReviewStore();
    const first = run({ reviewSessionId: 'r1', chainId: 'r1', round: 1 });
    const second = run({ reviewSessionId: 'r2', chainId: 'r1', round: 2 });
    review.runs = [first, second];
    expect(review.previousRound(review.runs[1])?.reviewSessionId).toBe('r1');
    expect(review.previousRound(review.runs[0])).toBeNull();
  });
});

describe('review store persistence (SC-03)', () => {
  beforeEach(() => {
    localStorage.clear();
    vi.mocked(ipc.reviewRunSave).mockClear();
    vi.mocked(ipc.reviewRunList).mockReset().mockResolvedValue([]);
    vi.mocked(ipc.reviewImportLegacy).mockReset().mockResolvedValue({ imported: 1, skipped: 0, rejected: 0, rejectedIndexes: [] });
    vi.mocked(ipc.reviewApprovalRecord).mockReset();
    vi.mocked(ipc.agentReviewCommit).mockReset();
    setActivePinia(createPinia());
  });

  it('imports the legacy runs once and only then removes the key', async () => {
    const legacy = [run()];
    localStorage.setItem(LEGACY_RUNS_KEY, JSON.stringify(legacy));
    const review = useReviewStore();
    await review.ready;
    expect(ipc.reviewImportLegacy).toHaveBeenCalledWith(legacy);
    expect(localStorage.getItem(LEGACY_RUNS_KEY)).toBeNull();
    expect(localStorage.getItem(RUNS_MIGRATED_KEY)).not.toBeNull();
    expect(ipc.reviewRunList).toHaveBeenCalled();
  });

  it('keeps the legacy key when the import fails, with only a console warning', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    vi.mocked(ipc.reviewImportLegacy).mockRejectedValue({ code: 'STORAGE_ERROR', message: 'disk full' });
    localStorage.setItem(LEGACY_RUNS_KEY, JSON.stringify([run()]));
    const review = useReviewStore();
    await review.ready;
    expect(localStorage.getItem(LEGACY_RUNS_KEY)).not.toBeNull();
    expect(localStorage.getItem(RUNS_MIGRATED_KEY)).toBeNull();
    expect(warn).toHaveBeenCalledWith(expect.stringContaining('disk full'));
    expect(review.error).toBeNull();
    warn.mockRestore();
  });

  it('does not import or remove anything without a legacy key', async () => {
    const review = useReviewStore();
    await review.ready;
    expect(ipc.reviewImportLegacy).not.toHaveBeenCalled();
    expect(localStorage.getItem(RUNS_MIGRATED_KEY)).toBeNull();
  });

  it('saves dismissals with the run so they become dismissed findings', async () => {
    const review = useReviewStore();
    await review.ready;
    review.runs = [run()];
    review.dismiss('rev', ['f1'], 'False positive');
    await review.flushSaves();
    const saved = vi.mocked(ipc.reviewRunSave).mock.calls.map((c) => c[0] as ReviewRun);
    const last = saved.at(-1);
    expect(last?.dismissedIds).toEqual(['f1']);
    expect(last?.dismissals?.f1.reason).toBe('False positive');
    // Only changed runs are written, and only their latest version.
    const before = saved.length;
    await review.flushSaves();
    expect(vi.mocked(ipc.reviewRunSave).mock.calls.length).toBe(before);
  });

  it('loads dismissed findings from the stored run and saves interrupted runs back as finished', async () => {
    vi.mocked(ipc.reviewRunList).mockResolvedValue([
      { run: run({ reviewSessionId: 'live', status: 'running', report: null, finishedAt: null }), taskRunId: null, findings: [] },
      { run: run({ dismissedIds: ['f1'] }), taskRunId: null, findings: [] },
    ]);
    const review = useReviewStore();
    await review.ready;
    await review.flushSaves();
    expect(review.runs.map((r) => r.reviewSessionId)).toEqual(['rev', 'live']);
    expect(review.runs[0].dismissedIds).toEqual(['f1']);
    expect(review.runs[1].status).toBe('done');
    const saved = vi.mocked(ipc.reviewRunSave).mock.calls.map((c) => (c[0] as ReviewRun).reviewSessionId);
    expect(saved).toEqual(['live']);
  });

  it('records the approval of the saved run before committing against it', async () => {
    const agents = useAgentsStore();
    agents.sessions = [session('src')];
    const review = useReviewStore();
    await review.ready;
    review.runs = [run()];
    const order: string[] = [];
    vi.mocked(ipc.reviewRunSave).mockImplementation(async (r) => {
      order.push('save');
      return { run: r, taskRunId: null, findings: [] };
    });
    vi.mocked(ipc.reviewApprovalRecord).mockImplementation(async () => {
      order.push('approve');
      return { id: 'a1', runId: 'rev', treeId: TREE_1, decision: 'approved', decidedMs: 1, consumedMs: null, targetRef: null };
    });
    vi.mocked(ipc.agentReviewCommit).mockImplementation(async () => {
      order.push('commit');
      return { sha: 'c0ffee', branch: 'main' };
    });
    expect(await review.approveAndCommit('rev', 'Ship it')).toBe(true);
    expect(order.slice(0, 3)).toEqual(['save', 'approve', 'commit']);
    expect(ipc.reviewApprovalRecord).toHaveBeenCalledWith('rev', TREE_1, 'approved');
    expect(vi.mocked(ipc.agentReviewCommit).mock.calls[0][0]).toMatchObject({ reviewRunId: 'rev', approvedTree: TREE_1 });
    expect(review.runs[0].approval?.sha).toBe('c0ffee');
  });

  it('keeps the rows the legacy import rejected under a backup key', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const good = run();
    const bad = { ...run({ reviewSessionId: 'bad' }), depth: 'extreme' };
    localStorage.setItem(LEGACY_RUNS_KEY, JSON.stringify([good, bad]));
    vi.mocked(ipc.reviewImportLegacy).mockResolvedValue({ imported: 1, skipped: 0, rejected: 1, rejectedIndexes: [1] });
    const review = useReviewStore();
    await review.ready;
    expect(localStorage.getItem(LEGACY_RUNS_KEY)).toBeNull();
    expect(JSON.parse(localStorage.getItem(LEGACY_REJECTED_KEY) ?? '[]')).toEqual([bad]);
    expect(localStorage.getItem(RUNS_MIGRATED_KEY)).not.toBeNull();
    warn.mockRestore();
  });

  it('does not write a backup when nothing was rejected', async () => {
    localStorage.setItem(LEGACY_RUNS_KEY, JSON.stringify([run()]));
    const review = useReviewStore();
    await review.ready;
    expect(localStorage.getItem(LEGACY_REJECTED_KEY)).toBeNull();
  });

  it('shows the real save error instead of committing, and retries the save', async () => {
    const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
    const agents = useAgentsStore();
    agents.sessions = [session('src')];
    const review = useReviewStore();
    await review.ready;
    vi.mocked(ipc.reviewRunSave).mockRejectedValue({ code: 'INVALID_INPUT', message: 'Invalid tree id' });
    review.runs = [run()];
    expect(await review.approveAndCommit('rev', 'Ship it')).toBe(false);
    expect(review.error).toBe('[INVALID_INPUT] Invalid tree id');
    expect(ipc.reviewApprovalRecord).not.toHaveBeenCalled();
    expect(ipc.agentReviewCommit).not.toHaveBeenCalled();
    // The failed version is retried on the next flush, and then succeeds.
    const calls = vi.mocked(ipc.reviewRunSave).mock.calls.length;
    vi.mocked(ipc.reviewRunSave).mockImplementation(async (r) => ({ run: r, taskRunId: null, findings: [] }));
    await review.flushSaves('rev');
    expect(vi.mocked(ipc.reviewRunSave).mock.calls.length).toBe(calls + 1);
    warn.mockRestore();
  });
});

describe('review store: task-linked reviews (SC-11)', () => {
  const link = {
    taskId: 't1',
    taskRunId: 'tr1',
    specId: 's1',
    specRevisionHash: 'a'.repeat(64),
    planRevisionHash: null,
    requirementIds: ['REQ-001'],
    packageId: null,
  };
  const finding = (id: string, title: string) => ({
    id,
    severity: 'high' as const,
    category: 'quality' as const,
    title,
    file: 'a.ts',
    line: 1,
    detail: '',
    suggestion: null,
  });

  beforeEach(() => {
    localStorage.clear();
    setActivePinia(createPinia());
    vi.mocked(ipc.agentParseReview).mockReset();
    vi.mocked(ipc.reviewRunSave).mockClear();
    vi.mocked(ipc.reviewFindingSetStatus).mockClear();
    vi.mocked(ipc.reviewRunList).mockReset().mockResolvedValue([]);
  });

  it('parses with the reviewed requirement ids and saves against the task run', async () => {
    vi.mocked(ipc.agentParseReview).mockResolvedValue(cleanReport);
    const review = useReviewStore();
    await review.ready;
    review.runs = [run({ status: 'running', report: null, finishedAt: null, taskLink: link })];
    await review.completeReview('rev', 'text');
    expect(ipc.agentParseReview).toHaveBeenCalledWith('text', ['REQ-001']);
    await review.flushSaves();
    const saved = vi.mocked(ipc.reviewRunSave).mock.calls.at(-1);
    expect(saved?.[1]).toBe('tr1');

    vi.mocked(ipc.agentParseReview).mockClear();
    review.runs = [run({ reviewSessionId: 'plain', status: 'running', report: null, finishedAt: null })];
    await review.completeReview('plain', 'text');
    expect(ipc.agentParseReview).toHaveBeenCalledWith('text', null);
  });

  it('stops the fix loop when the same findings stay open two rounds in a row', async () => {
    const agents = useAgentsStore();
    agents.sessions = [{ ...session('src'), billingMode: 'api-metered' }];
    const review = useReviewStore();
    await review.ready;
    const report = { ...cleanReport, verdict: 'changesRequested' as const, findings: [finding('a1', 'Unbounded queue')] };
    const loop = { billingMode: 'api-metered' as const, reviewerBillingMode: 'api-metered' as const, autoFixRounds: 3 };
    review.runs = [
      run({ ...loop, reviewSessionId: 'r1', chainId: 'r1', round: 1, startedAt: 1, report, taskLink: link }),
      run({
        ...loop,
        reviewSessionId: 'r2',
        chainId: 'r1',
        round: 2,
        startedAt: 2,
        status: 'running',
        report: null,
        finishedAt: null,
        taskLink: link,
      }),
    ];
    // Same finding (new id) in round 2: no progress.
    vi.mocked(ipc.agentParseReview).mockResolvedValue({ ...report, findings: [finding('b7', 'Unbounded  queue')] });
    await review.completeReview('r2', 'text');
    expect(review.runs[1].loopEnded).toBe('Stopped: no progress. The same findings stayed open two rounds in a row.');
  });

  it('does not apply the no-progress stop to reviews without a task', async () => {
    const agents = useAgentsStore();
    agents.sessions = [{ ...session('src'), billingMode: 'api-metered' }];
    const review = useReviewStore();
    await review.ready;
    const report = { ...cleanReport, verdict: 'changesRequested' as const, findings: [finding('a1', 'Same')] };
    const loop = { billingMode: 'api-metered' as const, reviewerBillingMode: 'api-metered' as const, autoFixRounds: 1 };
    review.runs = [
      run({ ...loop, reviewSessionId: 'r1', chainId: 'r1', round: 1, startedAt: 1, report }),
      run({ ...loop, reviewSessionId: 'r2', chainId: 'r1', round: 2, startedAt: 2, status: 'running', report: null, finishedAt: null }),
    ];
    vi.mocked(ipc.agentParseReview).mockResolvedValue(report);
    await review.completeReview('r2', 'text');
    expect(review.runs[1].loopEnded).toBe('Stopped after 1 fix round. Remaining findings need you.');
  });

  it('marks a finding resolved through the finding status, distinct from dismissed', async () => {
    const review = useReviewStore();
    await review.ready;
    review.runs = [run({ report: { ...cleanReport, findings: [finding('f1', 'A'), finding('f2', 'B')] } })];
    expect(await review.resolveFinding('rev', 'f1')).toBe(true);
    expect(ipc.reviewFindingSetStatus).toHaveBeenCalledWith('rev', 'f1', 'resolved');
    expect(review.runs[0].resolvedIds).toEqual(['f1']);
    expect(review.runs[0].dismissedIds).toEqual([]);
    expect(review.openFindings(review.runs[0]).map((f) => f.id)).toEqual(['f2']);
    expect(await review.resolveFinding('rev', 'nope')).toBe(false);
  });

  it('restores resolved findings from the stored finding status', async () => {
    vi.mocked(ipc.reviewRunList).mockResolvedValue([
      {
        run: run({ report: { ...cleanReport, findings: [finding('f1', 'A')] } }),
        taskRunId: null,
        findings: [
          {
            runId: 'rev',
            findingId: 'f1',
            severity: 'high',
            category: 'quality',
            file: null,
            line: null,
            title: 'A',
            status: 'resolved',
            dismissalReason: null,
            updatedMs: 1,
          },
        ],
      },
    ]);
    const review = useReviewStore();
    await review.ready;
    expect(review.runs[0].resolvedIds).toEqual(['f1']);
    expect(review.openFindings(review.runs[0])).toEqual([]);
  });
});
