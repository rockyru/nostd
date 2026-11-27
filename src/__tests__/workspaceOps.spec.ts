import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import type { GitHubPullRequest, GitHubWorkflowRun, ServerProfile, WorkspaceGroupRepo } from '../ipc/types';

const ipc = vi.hoisted(() => ({
  repoGithubSlug: vi.fn(),
  githubListPulls: vi.fn(),
  githubListWorkflowRuns: vi.fn(),
  githubGetRepo: vi.fn(),
  listServerProfiles: vi.fn(),
}));

vi.mock('../ipc/client', () => ({
  ...ipc,
  formatIpcError: (e: unknown) => (e instanceof Error ? e.message : String(e)),
}));

import {
  classifyGitHubError,
  mapLimited,
  serversForRepo,
  summarizeRepoGitHub,
} from '../utils/workspaceOps';
import { REPO_CONCURRENCY, useWorkspaceOpsStore } from '../stores/workspaceOps';

function pr(n: number, extra: Partial<GitHubPullRequest> = {}): GitHubPullRequest {
  return {
    number: n,
    title: `PR ${n}`,
    state: 'open',
    draft: false,
    author: 'a',
    headRef: 'h',
    baseRef: 'main',
    htmlUrl: `https://github.com/acme/x/pull/${n}`,
    createdAt: '2026-01-01T00:00:00Z',
    updatedAt: '2026-01-01T00:00:00Z',
    mergedAt: null,
    ...extra,
  };
}

function run(id: number, name: string, createdAt: string, conclusion: string | null, status = 'completed'): GitHubWorkflowRun {
  return {
    id,
    name,
    displayTitle: null,
    status,
    conclusion,
    event: 'push',
    headBranch: 'main',
    headSha: 'abc',
    runNumber: id,
    htmlUrl: `https://github.com/acme/x/actions/runs/${id}`,
    createdAt,
    updatedAt: createdAt,
  };
}

const repoSummary = {
  fullName: 'acme/x',
  description: null,
  private: false,
  defaultBranch: 'main',
  htmlUrl: 'https://github.com/acme/x',
  openIssuesCount: 5,
  stargazersCount: 0,
  forksCount: 0,
  updatedAt: '2026-01-01T00:00:00Z',
};

function repo(id: string): WorkspaceGroupRepo {
  return { workspaceId: id, name: id, canonicalPath: `/tmp/${id}`, role: null, defaultBranch: null, dependsOn: [] };
}

describe('summarizeRepoGitHub', () => {
  it('counts open PRs, subtracts them from issues and finds failing workflows', () => {
    const s = summarizeRepoGitHub({
      pulls: [pr(1), pr(2, { draft: true })],
      runs: [
        run(1, 'CI', '2026-01-01T00:00:00Z', 'failure'),
        run(2, 'CI', '2026-01-02T00:00:00Z', 'success'),
        run(3, 'Deploy', '2026-01-03T00:00:00Z', 'failure'),
        run(4, 'Lint', '2026-01-04T00:00:00Z', null, 'in_progress'),
      ],
      repo: repoSummary,
    });
    expect(s.openPulls).toBe(2);
    expect(s.openIssues).toBe(3);
    expect(s.pullsTruncated).toBe(false);
    // CI's latest run passed; only Deploy's latest failed.
    expect(s.failingWorkflows).toBe(1);
    expect(s.recentRuns.map((r) => r.id)).toEqual([4, 3, 2, 1]);
  });

  it('does not guess issues when the PR page was full or the repo is unknown', () => {
    const full = Array.from({ length: 100 }, (_, i) => pr(i));
    expect(summarizeRepoGitHub({ pulls: full, runs: [], repo: repoSummary }).openIssues).toBeNull();
    expect(summarizeRepoGitHub({ pulls: full, runs: [], repo: repoSummary }).pullsTruncated).toBe(true);
    expect(summarizeRepoGitHub({ pulls: [], runs: [], repo: null }).openIssues).toBeNull();
  });
});

describe('helpers', () => {
  it('keeps only server profiles bound to the repository folder', () => {
    const base = { host: 'h', port: 22, username: 'u', authMode: 'agent', identityFilePath: null, defaultRemotePath: '/', createdAtMs: 0, updatedAtMs: 0 };
    const profiles = [
      { ...base, id: 'a', workspaceId: 'w1', name: 'api-prod', environment: 'production' },
      { ...base, id: 'b', workspaceId: null, name: 'global', environment: 'staging' },
      { ...base, id: 'c', workspaceId: 'w2', name: 'web', environment: 'staging' },
    ] as ServerProfile[];
    expect(serversForRepo(profiles, 'w1')).toEqual([{ id: 'a', name: 'api-prod', environment: 'production' }]);
  });

  it('classifies auth errors', () => {
    expect(classifyGitHubError('[GITHUB_AUTH_REQUIRED] sign in')).toBe('auth-required');
    expect(classifyGitHubError('boom')).toBe('error');
  });

  it('mapLimited never exceeds the limit and preserves order', async () => {
    let inFlight = 0;
    let peak = 0;
    const out = await mapLimited([1, 2, 3, 4, 5], 2, async (n) => {
      inFlight += 1;
      peak = Math.max(peak, inFlight);
      await new Promise((r) => setTimeout(r, 5 - n));
      inFlight -= 1;
      return n * 10;
    });
    expect(out).toEqual([10, 20, 30, 40, 50]);
    expect(peak).toBe(2);
  });
});

describe('useWorkspaceOpsStore', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    Object.values(ipc).forEach((f) => f.mockReset());
  });

  it('aggregates per repository and degrades for no remote and missing auth', async () => {
    ipc.listServerProfiles.mockResolvedValue([]);
    ipc.repoGithubSlug.mockImplementation(async (id: string) => ({
      workspaceId: id,
      slug: id === 'web' ? null : { owner: 'acme', repo: id },
      source: id === 'web' ? null : 'remote',
    }));
    ipc.githubListPulls.mockImplementation(async (slug: string) => {
      if (slug === 'acme/locked') throw new Error('[GITHUB_AUTH_REQUIRED] run gh auth login');
      return { data: [pr(1)] };
    });
    ipc.githubListWorkflowRuns.mockResolvedValue({ data: [run(1, 'CI', '2026-01-01T00:00:00Z', 'success')] });
    ipc.githubGetRepo.mockResolvedValue({ data: repoSummary });

    const store = useWorkspaceOpsStore();
    await store.refresh('g1', [repo('api'), repo('web'), repo('locked')]);

    expect(store.rows.map((r) => [r.name, r.state])).toEqual([
      ['api', 'ok'],
      ['web', 'no-remote'],
      ['locked', 'auth-required'],
    ]);
    expect(store.rows[0]).toMatchObject({ slug: 'acme/api', openPulls: 1, openIssues: 4 });
    expect(ipc.listServerProfiles).toHaveBeenCalledTimes(1);
    // No GitHub calls for the repository without a remote.
    expect(ipc.githubListPulls).toHaveBeenCalledTimes(2);
    expect(store.loading).toBe(false);
    expect(REPO_CONCURRENCY).toBeLessThanOrEqual(3);
  });

  it('does not stack a second refresh of the same workspace while one runs', async () => {
    ipc.listServerProfiles.mockResolvedValue([]);
    ipc.repoGithubSlug.mockResolvedValue({ workspaceId: 'a', slug: null, source: null });
    const store = useWorkspaceOpsStore();
    const first = store.refresh('g1', [repo('a')]);
    await store.refresh('g1', [repo('a')]);
    await first;
    expect(ipc.repoGithubSlug).toHaveBeenCalledTimes(1);
  });
});
