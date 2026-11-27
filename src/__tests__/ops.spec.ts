import { describe, expect, it } from 'vitest';
import type { GitHubPullRequest, GitHubWorkflowRun, LinuxMetricsSnapshot } from '../ipc/types';
import {
  buildPullReviewPrompt,
  ciHealth,
  memoryPct,
  pullState,
  searchPulls,
  serverHealth,
  truncateMiddle,
} from '../utils/ops';

function pr(over: Partial<GitHubPullRequest> = {}): GitHubPullRequest {
  return {
    number: 23,
    title: 'Agent statuses and worktree isolation',
    state: 'open',
    draft: false,
    author: 'rockyru',
    headRef: 'feat/agents-ux-status-telemetry-usage',
    baseRef: 'main',
    htmlUrl: 'https://github.com/rockyru/nostd/pull/23',
    createdAt: '2026-11-27T00:00:00Z',
    updatedAt: '2026-11-27T01:00:00Z',
    mergedAt: null,
    ...over,
  };
}

function run(over: Partial<GitHubWorkflowRun>): GitHubWorkflowRun {
  return {
    id: 1,
    name: 'CI',
    displayTitle: null,
    status: 'completed',
    conclusion: 'success',
    event: 'pull_request',
    headBranch: 'main',
    headSha: 'abcdef1234',
    runNumber: 1,
    htmlUrl: '',
    createdAt: '2026-11-27T00:00:00Z',
    updatedAt: '2026-11-27T00:00:00Z',
    ...over,
  };
}

describe('pullState', () => {
  it('distinguishes open, draft, merged and closed', () => {
    expect(pullState(pr())).toBe('open');
    expect(pullState(pr({ draft: true }))).toBe('draft');
    expect(pullState(pr({ state: 'closed', mergedAt: '2026-11-27T02:00:00Z' }))).toBe('merged');
    expect(pullState(pr({ state: 'closed' }))).toBe('closed');
  });
});

describe('searchPulls and truncateMiddle', () => {
  it('matches title, #number, branch and author', () => {
    const list = [pr(), pr({ number: 10, title: 'Bump rusqlite', headRef: 'dependabot/cargo/rusqlite', author: 'dependabot' })];
    expect(searchPulls(list, '#10').map((p) => p.number)).toEqual([10]);
    expect(searchPulls(list, 'worktree').map((p) => p.number)).toEqual([23]);
    expect(searchPulls(list, 'dependabot/').map((p) => p.number)).toEqual([10]);
    expect(searchPulls(list, '  ')).toHaveLength(2);
  });

  it('keeps short text and shortens long branch names in the middle', () => {
    expect(truncateMiddle('main')).toBe('main');
    const out = truncateMiddle('feat/agents-ux-status-telemetry-usage', 20);
    expect(out).toHaveLength(20);
    expect(out.startsWith('feat/')).toBe(true);
    expect(out.endsWith('usage')).toBe(true);
    expect(out).toContain('…');
  });
});

describe('ciHealth', () => {
  it('scores completed runs in the last 24h and ignores cancelled and old runs', () => {
    const now = Date.parse('2026-11-27T12:00:00Z');
    const h = ciHealth(
      [
        run({ id: 1, conclusion: 'success' }),
        run({ id: 2, conclusion: 'failure' }),
        run({ id: 3, conclusion: 'cancelled' }),
        run({ id: 4, status: 'in_progress', conclusion: null }),
        run({ id: 5, conclusion: 'failure', updatedAt: '2026-11-20T00:00:00Z' }),
      ],
      now,
    );
    expect(h).toEqual({ pct: 50, completed: 2, failed: 1, running: 1 });
    expect(ciHealth([], now).pct).toBeNull();
  });
});

describe('server helpers', () => {
  const snap: LinuxMetricsSnapshot = {
    cpuPct: 24,
    memTotalBytes: 1000,
    memAvailableBytes: 380,
    memFreeBytes: 100,
    uptimeSecs: 10,
    disks: [],
    observedAtMs: 0,
    stale: false,
  };
  it('reports health and memory usage', () => {
    expect(serverHealth(undefined, true)).toBe('unknown');
    expect(serverHealth(snap, false)).toBe('online');
    expect(serverHealth(snap, true)).toBe('stale');
    expect(memoryPct(snap)).toBe(62);
    expect(memoryPct({ ...snap, memTotalBytes: 0 })).toBe(0);
  });
});

describe('buildPullReviewPrompt', () => {
  it('describes the PR, lists files and keeps the review read-only', () => {
    const prompt = buildPullReviewPrompt(pr(), 'rockyru/nostd', [
      { filename: 'src/a.ts', status: 'modified', additions: 4, deletions: 1 },
    ]);
    expect(prompt).toContain('#23 in rockyru/nostd');
    expect(prompt).toContain('nostd/pr-23');
    expect(prompt).toContain('- src/a.ts (modified, +4/-1)');
    expect(prompt).toContain('git diff origin/main...HEAD');
    expect(prompt).toContain('Do not push');
  });
});
