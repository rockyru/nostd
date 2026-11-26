import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useGitHubStore } from '../stores/github';
import * as ipcClient from '../ipc/client';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    githubAuthStatus: vi.fn(),
    githubDetectWorkspaceRepo: vi.fn(),
    githubGetRepoBinding: vi.fn(),
    githubSetRepoBinding: vi.fn(),
    githubClearRepoBinding: vi.fn(),
    githubGetRepo: vi.fn(),
    githubListPulls: vi.fn(),
    githubListWorkflowRuns: vi.fn(),
    githubListRunJobs: vi.fn(),
    githubGetJobLogs: vi.fn(),
    githubCancelRequest: vi.fn(),
    githubListWorkflows: vi.fn(),
    githubListEnvironments: vi.fn(),
    githubListDeployments: vi.fn(),
    githubDispatchWorkflow: vi.fn(),
    githubRerunWorkflow: vi.fn(),
    cicdListDeploymentHistory: vi.fn(),
    cicdRecordRollback: vi.fn(),
  };
});

describe('github store', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.resetAllMocks();
  });

  it('auto-binds detected workspace repository and allows manual rebind/clear', async () => {
    vi.mocked(ipcClient.githubGetRepoBinding).mockResolvedValueOnce(null);
    vi.mocked(ipcClient.githubDetectWorkspaceRepo).mockResolvedValueOnce({
      owner: 'rockyru',
      repo: 'nostd-dev',
    });
    vi.mocked(ipcClient.githubSetRepoBinding).mockResolvedValueOnce({
      workspaceId: 'ws-1',
      owner: 'rockyru',
      repo: 'nostd-dev',
      source: 'detected',
      updatedAtMs: 1000,
    });

    const store = useGitHubStore();
    await store.loadWorkspaceBinding();

    expect(store.repoSlug).toBe('rockyru/nostd-dev');
    expect(store.binding?.source).toBe('detected');

    vi.mocked(ipcClient.githubSetRepoBinding).mockResolvedValueOnce({
      workspaceId: 'ws-1',
      owner: 'rockyru',
      repo: 'other-repo',
      source: 'manual',
      updatedAtMs: 2000,
    });
    vi.mocked(ipcClient.githubGetRepo).mockResolvedValueOnce({
      data: {
        fullName: 'rockyru/other-repo',
        description: null,
        private: true,
        defaultBranch: 'main',
        htmlUrl: 'https://github.com/rockyru/other-repo',
        openIssuesCount: 0,
        stargazersCount: 0,
        forksCount: 0,
        updatedAt: '2026-11-26T00:00:00Z',
      },
      etag: '"r1"',
      nextPage: null,
      rateLimit: { limit: 5000, remaining: 4999, resetEpoch: 1700000000 },
      notModified: false,
    });
    vi.mocked(ipcClient.githubListPulls).mockResolvedValueOnce({
      data: [],
      etag: '"p1"',
      nextPage: null,
      rateLimit: { limit: 5000, remaining: 4998, resetEpoch: 1700000000 },
      notModified: false,
    });
    vi.mocked(ipcClient.githubListWorkflowRuns).mockResolvedValueOnce({
      data: [],
      etag: '"w1"',
      nextPage: null,
      rateLimit: { limit: 5000, remaining: 4997, resetEpoch: 1700000000 },
      notModified: false,
    });

    const ok = await store.bindRepository('rockyru', 'other-repo');
    expect(ok).toBe(true);
    expect(store.repoSlug).toBe('rockyru/other-repo');

    vi.mocked(ipcClient.githubClearRepoBinding).mockResolvedValueOnce(undefined);
    await store.clearBinding();
    expect(store.binding).toBeNull();
    expect(store.repoSlug).toBeNull();
  });

  it('preserves cached pulls on 304 Not Modified and appends on pagination', async () => {
    vi.mocked(ipcClient.githubGetRepoBinding).mockResolvedValueOnce({
      workspaceId: 'ws-1',
      owner: 'rockyru',
      repo: 'nostd-dev',
      source: 'detected',
      updatedAtMs: 1000,
    });
    vi.mocked(ipcClient.githubDetectWorkspaceRepo).mockResolvedValueOnce(null);

    const store = useGitHubStore();
    await store.loadWorkspaceBinding();

    vi.mocked(ipcClient.githubListPulls).mockResolvedValueOnce({
      data: [
        {
          number: 7,
          title: 'Phase 2',
          state: 'closed',
          draft: false,
          author: 'rockyru',
          headRef: 'feat/p2',
          baseRef: 'main',
          htmlUrl: 'https://github.com/rockyru/nostd-dev/pull/7',
          createdAt: '2026-11-25T00:00:00Z',
          updatedAt: '2026-11-25T01:00:00Z',
        },
      ],
      etag: '"pulls-etag-1"',
      nextPage: 2,
      rateLimit: { limit: 5000, remaining: 4990, resetEpoch: 1700000000 },
      notModified: false,
    });

    await store.fetchPulls(1, false);
    expect(store.pulls).toHaveLength(1);
    expect(store.pullsNextPage).toBe(2);

    // 304 Not Modified on refresh keeps existing pulls
    vi.mocked(ipcClient.githubListPulls).mockResolvedValueOnce({
      data: null,
      etag: '"pulls-etag-1"',
      nextPage: null,
      rateLimit: { limit: 5000, remaining: 4989, resetEpoch: 1700000000 },
      notModified: true,
    });
    await store.fetchPulls(1, false);
    expect(store.pulls).toHaveLength(1);
    expect(store.rateLimit?.remaining).toBe(4989);

    // Load page 2 appends
    vi.mocked(ipcClient.githubListPulls).mockResolvedValueOnce({
      data: [
        {
          number: 6,
          title: 'Phase 1',
          state: 'closed',
          draft: false,
          author: 'rockyru',
          headRef: 'feat/p1',
          baseRef: 'main',
          htmlUrl: 'https://github.com/rockyru/nostd-dev/pull/6',
          createdAt: '2026-11-24T00:00:00Z',
          updatedAt: '2026-11-24T01:00:00Z',
        },
      ],
      etag: null,
      nextPage: null,
      rateLimit: { limit: 5000, remaining: 4988, resetEpoch: 1700000000 },
      notModified: false,
    });
    await store.fetchPulls(2, true);
    expect(store.pulls.map((p) => p.number)).toEqual([7, 6]);
  });

  it('handles auth required, rate limits, and request cancellation cleanly', async () => {
    vi.mocked(ipcClient.githubGetRepoBinding).mockResolvedValueOnce({
      workspaceId: 'ws-1',
      owner: 'rockyru',
      repo: 'nostd-dev',
      source: 'detected',
      updatedAtMs: 1000,
    });
    vi.mocked(ipcClient.githubDetectWorkspaceRepo).mockResolvedValueOnce(null);

    const store = useGitHubStore();
    await store.loadWorkspaceBinding();

    vi.mocked(ipcClient.githubListPulls).mockRejectedValueOnce({
      code: 'GITHUB_AUTH_REQUIRED',
      message: 'GitHub authentication required; run `gh auth login`',
    });
    await store.fetchPulls(1, false);
    expect(store.authRequired).toBe(true);
    expect(store.rateLimited).toBe(false);

    vi.mocked(ipcClient.githubListWorkflowRuns).mockRejectedValueOnce({
      code: 'GITHUB_RATE_LIMITED',
      message: 'GitHub rate limit exceeded (retry after 60s)',
    });
    await store.fetchWorkflowRuns(1, false);
    expect(store.rateLimited).toBe(true);

    // Cancellation while request is in flight
    let rejectInflight: (reason?: unknown) => void = () => {};
    vi.mocked(ipcClient.githubGetJobLogs).mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          rejectInflight = reject;
        }),
    );
    vi.mocked(ipcClient.githubCancelRequest).mockResolvedValueOnce(true);

    const logPromise = store.loadJobLogs(42);
    expect(store.loading).toBe(true);
    expect(store.activeRequestId).toBeTruthy();

    await store.cancelActiveRequest();
    expect(ipcClient.githubCancelRequest).toHaveBeenCalledTimes(1);
    expect(store.loading).toBe(false);

    rejectInflight({ code: 'CANCELED', message: 'Operation canceled' });
    await logPromise;
    expect(store.error).toBe('Request canceled.');
  });

  it('enforces explicit production approval for dispatch and rollback', async () => {
    vi.mocked(ipcClient.githubGetRepoBinding).mockResolvedValueOnce({
      workspaceId: 'ws-1',
      owner: 'rockyru',
      repo: 'nostd',
      source: 'detected',
      updatedAtMs: 1000,
    });
    vi.mocked(ipcClient.githubDetectWorkspaceRepo).mockResolvedValueOnce(null);

    const store = useGitHubStore();
    await store.loadWorkspaceBinding();

    const blockedDispatch = await store.dispatchWorkflow({
      workflowId: '1',
      gitRef: 'main',
      environment: 'production',
      approvedProduction: false,
    });
    expect(blockedDispatch).toBeNull();
    expect(store.error).toContain('Explicit production approval');
    expect(ipcClient.githubDispatchWorkflow).not.toHaveBeenCalled();

    const blockedRollback = await store.recordRollback({
      environment: 'production',
      targetRef: 'v1.0.0',
      approvedProduction: false,
    });
    expect(blockedRollback).toBeNull();
    expect(ipcClient.cicdRecordRollback).not.toHaveBeenCalled();

    vi.mocked(ipcClient.cicdRecordRollback).mockResolvedValueOnce({
      id: 'dep-1',
      workspaceId: 'ws-1',
      repoSlug: 'rockyru/nostd',
      environment: 'production',
      gitRef: 'v1.0.0',
      workflowId: null,
      action: 'rollback',
      status: 'rolled_back',
      approvedByUser: true,
      serverId: null,
      notes: 'verified rollback',
      createdAtMs: 3000,
    });

    const okRollback = await store.recordRollback({
      environment: 'production',
      targetRef: 'v1.0.0',
      approvedProduction: true,
      notes: 'verified rollback',
    });
    expect(okRollback?.approvedByUser).toBe(true);
    expect(store.deploymentHistory).toHaveLength(1);
  });
});
