import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import * as ipc from '../ipc/client';
import type { AgentSessionSummary, ReviewReport } from '../ipc/types';
import { useAgentsStore } from '../stores/agents';
import { useReviewStore, type ReviewRun } from '../stores/review';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    agentParseReview: vi.fn(),
    agentReviewTreeId: vi.fn(),
    agentCancelPrompt: vi.fn(async () => ({})),
    onAgentPermissionRequest: vi.fn(async () => () => {}),
    onAgentStateChanged: vi.fn(async () => () => {}),
  };
});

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
    treeId: 'tree-1',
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
    vi.mocked(ipc.agentReviewTreeId).mockResolvedValue('tree-1');
    await review.refreshTreeId(review.runs[0], { force: true });
    expect(review.approvalBlocker(review.runs[0])).toBeNull();

    vi.mocked(ipc.agentReviewTreeId).mockResolvedValue('tree-2');
    await review.refreshTreeId(review.runs[0], { force: true });
    expect(review.currentTreeIdFor(review.runs[0])).toBe('tree-2');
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
    release('tree-1');
    await first;
    await review.refreshTreeId(review.runs[0]); // unforced within 5 s: skipped
    expect(ipc.agentReviewTreeId).toHaveBeenCalledTimes(1);
    vi.mocked(ipc.agentReviewTreeId).mockResolvedValue('tree-1');
    await review.refreshTreeId(review.runs[0], { force: true });
    expect(ipc.agentReviewTreeId).toHaveBeenCalledTimes(2);
  });

  it('shows old saved reports without unproven "Passed" categories', () => {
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
    localStorage.setItem('nostd.review.runs', JSON.stringify([legacy, current]));
    setActivePinia(createPinia());
    const review = useReviewStore();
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
