import { describe, expect, it } from 'vitest';
import type { ReviewFinding, ReviewReport } from '../ipc/types';
import {
  coverageRows,
  groupFindings,
  lifecycleMeta,
  openSeverityCounts,
  primaryReviewAction,
  reviewLifecycle,
  sourceSessionNotice,
  type ActionContext,
  type ReviewRunLike,
} from '../utils/reviewLifecycle';

function finding(id: string, over: Partial<ReviewFinding> = {}): ReviewFinding {
  return {
    id,
    severity: 'high',
    category: 'performance',
    title: `Finding ${id}`,
    file: 'src/a.ts',
    line: 1,
    detail: '',
    suggestion: null,
    ...over,
  };
}

function report(findings: ReviewFinding[], over: Partial<ReviewReport> = {}): ReviewReport {
  return {
    verdict: findings.length ? 'changesRequested' : 'approve',
    summary: '',
    findings,
    categories: [],
    parseError: null,
    ...over,
  };
}

function run(over: Partial<ReviewRunLike> = {}): ReviewRunLike {
  return {
    status: 'done',
    report: report([]),
    treeId: 'tree-1',
    approval: null,
    pull: null,
    outcome: null,
    dismissedIds: [],
    dismissals: {},
    policy: null,
    round: 1,
    ...over,
  };
}

const TREE = 'tree-1';

describe('review lifecycle', () => {
  it('moves through the states from the run and the current change set', () => {
    expect(reviewLifecycle({ run: null, openCount: 0, currentTreeId: null })).toBe('notReviewed');
    expect(reviewLifecycle({ run: run({ status: 'running', report: null }), openCount: 0, currentTreeId: TREE })).toBe(
      'reviewing',
    );
    expect(reviewLifecycle({ run: run(), openCount: 2, currentTreeId: TREE })).toBe('changesRequested');
    expect(reviewLifecycle({ run: run(), openCount: 0, currentTreeId: TREE })).toBe('readyForApproval');
    expect(reviewLifecycle({ run: run(), openCount: 0, currentTreeId: 'tree-2' })).toBe('outdated');
    expect(reviewLifecycle({ run: run(), openCount: 3, currentTreeId: 'tree-2' })).toBe('outdated');
    expect(
      reviewLifecycle({ run: run({ approval: { sha: 'abc' } }), openCount: 0, currentTreeId: 'tree-2' }),
    ).toBe('committed');
    expect(
      reviewLifecycle({ run: run({ report: report([], { parseError: 'quota' }) }), openCount: 0, currentTreeId: TREE }),
    ).toBe('failed');
  });

  it('never calls a review outdated without both fingerprints', () => {
    expect(reviewLifecycle({ run: run(), openCount: 0, currentTreeId: null })).toBe('readyForApproval');
    expect(reviewLifecycle({ run: run({ treeId: null }), openCount: 0, currentTreeId: 'x' })).toBe(
      'readyForApproval',
    );
    // Pull request reviews have no committable change set.
    expect(reviewLifecycle({ run: run({ pull: { number: 1 } }), openCount: 0, currentTreeId: 'x' })).toBe(
      'readyForApproval',
    );
  });

  it('tells a cancelled review apart from a failed one, and shows the failure reason', () => {
    const cancelled = run({ outcome: 'cancelled', report: report([], { parseError: 'Review cancelled.' }) });
    expect(lifecycleMeta('failed', cancelled).title).toBe('Review cancelled');
    const quota = run({ report: report([], { parseError: 'The reviewer stopped with an error: usage limit' }) });
    expect(lifecycleMeta('failed', quota)).toMatchObject({
      title: 'Review failed',
      description: 'The reviewer stopped with an error: usage limit',
      tone: 'danger',
    });
  });
});

describe('findings', () => {
  it('separates open, dismissed (with reasons) and below-threshold findings', () => {
    const r = run({
      report: report([
        finding('a'),
        finding('b', { severity: 'low' }),
        finding('c', { severity: 'info' }),
      ]),
      dismissedIds: ['b'],
      dismissals: { b: { reason: 'False positive', at: 1 } },
      policy: { minSeverity: 'medium' },
    });
    const g = groupFindings(r);
    expect(g.open.map((f) => f.id)).toEqual(['a']);
    expect(g.dismissed).toEqual([{ finding: expect.objectContaining({ id: 'b' }), reason: 'False positive' }]);
    expect(g.belowThreshold.map((f) => f.id)).toEqual(['c']);
    expect(g.resolved).toEqual([]);
  });

  it('counts severities for unresolved findings only', () => {
    const r = run({ report: report([finding('a'), finding('b', { severity: 'critical' })]), dismissedIds: ['b'] });
    expect(openSeverityCounts(groupFindings(r).open)).toEqual({ critical: 0, high: 1, medium: 0, low: 0 });
  });

  it('marks a finding resolved only when the previous round reported it and this round does not', () => {
    const prev = run({
      round: 1,
      report: report([finding('p1', { title: 'Unbounded queue' }), finding('p2', { title: 'Still here' })]),
    });
    const now = run({ round: 2, report: report([finding('n1', { title: 'Still here' })]) });
    const g = groupFindings(now, prev);
    expect(g.resolved.map((f) => f.title)).toEqual(['Unbounded queue']);
    expect(g.open.map((f) => f.title)).toEqual(['Still here']);
    // A failed round proves nothing about earlier findings.
    const failed = run({ round: 2, report: report([], { parseError: 'quota' }) });
    expect(groupFindings(failed, prev).resolved).toEqual([]);
  });
});

describe('coverage', () => {
  it('keeps the reviewer-reported status and never invents a pass', () => {
    const findings = [finding('a', { category: 'security' })];
    const rows = coverageRows(
      [
        { category: 'quality', status: 'passed', count: 0 },
        { category: 'security', status: 'findings', count: 1 },
        { category: 'performance', status: 'notApplicable', count: 0 },
        { category: 'tests', status: 'notChecked', count: 0 },
      ],
      findings,
      [],
    );
    expect(rows.map((r) => [r.category, r.status, r.detail])).toEqual([
      ['quality', 'passed', 'Passed'],
      ['security', 'findings', '1 reported · none open'],
      ['performance', 'notApplicable', 'Not applicable'],
      ['tests', 'notChecked', 'Not checked'],
    ]);
  });
});

describe('primary action and eligibility', () => {
  const ctx = (over: Partial<ActionContext> = {}): ActionContext => ({
    isPull: false,
    viewingSource: true,
    sourceOpen: true,
    pullUrl: null,
    ...over,
  });

  it('picks one action per state', () => {
    expect(primaryReviewAction('notReviewed', ctx())?.id).toBe('run');
    expect(primaryReviewAction('reviewing', ctx())?.id).toBe('cancel');
    expect(primaryReviewAction('changesRequested', ctx())?.id).toBe('fix');
    expect(primaryReviewAction('readyForApproval', ctx())?.id).toBe('approve');
    expect(primaryReviewAction('outdated', ctx())?.id).toBe('rerun');
    expect(primaryReviewAction('failed', ctx())?.id).toBe('retry');
    expect(primaryReviewAction('committed', ctx())).toBeNull();
    expect(primaryReviewAction('committed', ctx({ pullUrl: 'https://github.com/o/r/pull/1' }))?.id).toBe('openPull');
  });

  it('offers Fix findings only while findings are unresolved', () => {
    expect(primaryReviewAction('readyForApproval', ctx())?.id).not.toBe('fix');
    expect(primaryReviewAction('changesRequested', ctx({ sourceOpen: false }))).toBeNull();
  });

  it('sends you to the source session when this chat cannot commit', () => {
    const fromReviewer = ctx({ viewingSource: false });
    expect(primaryReviewAction('readyForApproval', fromReviewer)).toEqual({
      id: 'openSource',
      label: 'Open source session',
    });
    expect(sourceSessionNotice('readyForApproval', fromReviewer)?.title).toBe('Source session required');
    // Source closed: nothing to click, and the notice says so.
    const closed = ctx({ viewingSource: false, sourceOpen: false });
    expect(primaryReviewAction('readyForApproval', closed)).toBeNull();
    expect(sourceSessionNotice('readyForApproval', closed)?.title).toBe('Source session closed');
    expect(sourceSessionNotice('readyForApproval', ctx())).toBeNull();
  });

  it('explains a closed source session even when findings are open', () => {
    expect(sourceSessionNotice('changesRequested', ctx({ sourceOpen: false }))?.title).toBe('Source session closed');
    expect(sourceSessionNotice('changesRequested', ctx({ viewingSource: false }))).toBeNull();
    expect(sourceSessionNotice('reviewing', ctx({ viewingSource: false }))).toBeNull();
  });

  it('keeps pull request reviews advisory', () => {
    const pull = ctx({ isPull: true });
    expect(primaryReviewAction('readyForApproval', pull)?.id).toBe('openReview');
    expect(primaryReviewAction('changesRequested', pull)?.id).toBe('openReview');
    expect(sourceSessionNotice('readyForApproval', { ...pull, viewingSource: false })).toBeNull();
  });
});
