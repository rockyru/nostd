import { ref } from 'vue';
import { defineStore } from 'pinia';
import {
  formatIpcError,
  githubGetRepo,
  githubListPulls,
  githubListWorkflowRuns,
  listServerProfiles,
  repoGithubSlug,
} from '../ipc/client';
import type { ServerProfile, WorkspaceGroupRepo } from '../ipc/types';
import {
  PULLS_PAGE,
  RECENT_RUNS,
  classifyGitHubError,
  mapLimited,
  serversForRepo,
  summarizeRepoGitHub,
  type RepoOpsSummary,
} from '../utils/workspaceOps';

/** At most this many repositories are queried at once (each does three sequential calls). */
export const REPO_CONCURRENCY = 2;

function emptyRow(repo: WorkspaceGroupRepo, servers: ServerProfile[]): RepoOpsSummary {
  return {
    workspaceId: repo.workspaceId,
    name: repo.name,
    slug: null,
    slugSource: null,
    state: 'no-remote',
    error: null,
    openPulls: null,
    pullsTruncated: false,
    openIssues: null,
    recentRuns: [],
    failingWorkflows: 0,
    servers: serversForRepo(servers, repo.workspaceId),
  };
}

/** Loads one repository's GitHub overview; never throws. */
export async function loadRepoOps(
  repo: WorkspaceGroupRepo,
  servers: ServerProfile[],
): Promise<RepoOpsSummary> {
  const row = emptyRow(repo, servers);
  try {
    const resolved = await repoGithubSlug(repo.workspaceId);
    if (!resolved.slug) return row;
    row.slug = `${resolved.slug.owner}/${resolved.slug.repo}`;
    row.slugSource = resolved.source;
    // Sequential per repository to stay gentle on the rate limit.
    const pulls = await githubListPulls(row.slug, 'open', 1, PULLS_PAGE);
    const runs = await githubListWorkflowRuns(row.slug, 1, Math.max(RECENT_RUNS, 20));
    const summary = await githubGetRepo(row.slug);
    Object.assign(
      row,
      summarizeRepoGitHub({
        pulls: pulls.data ?? [],
        runs: runs.data ?? [],
        repo: summary.data ?? null,
      }),
    );
    row.state = 'ok';
  } catch (err) {
    const msg = formatIpcError(err);
    row.state = row.slug ? classifyGitHubError(msg) : 'error';
    row.error = msg;
  }
  return row;
}

/** Workspace-level Ops overview (W10): read-only aggregation per repository. */
export const useWorkspaceOpsStore = defineStore('workspaceOps', () => {
  const rows = ref<RepoOpsSummary[]>([]);
  const loading = ref(false);
  const loadedKey = ref<string | null>(null);
  const refreshedAtMs = ref<number | null>(null);
  let generation = 0;

  /** `id` identifies what is loaded (workspace id plus its repository ids). */
  async function refresh(id: string, repos: WorkspaceGroupRepo[]): Promise<void> {
    // A refresh already running for this workspace is reused, never stacked.
    if (loading.value && loadedKey.value === id) return;
    const gen = ++generation;
    loadedKey.value = id;
    loading.value = true;
    rows.value = repos.map((r) => emptyRow(r, []));
    try {
      let servers: ServerProfile[] = [];
      try {
        servers = await listServerProfiles(null);
      } catch {
        servers = [];
      }
      const result = await mapLimited(repos, REPO_CONCURRENCY, (r) => loadRepoOps(r, servers));
      if (gen === generation) {
        rows.value = result;
        refreshedAtMs.value = Date.now();
      }
    } finally {
      if (gen === generation) loading.value = false;
    }
  }

  function reset(): void {
    generation += 1;
    rows.value = [];
    loadedKey.value = null;
    loading.value = false;
    refreshedAtMs.value = null;
  }

  return { rows, loading, loadedKey, refreshedAtMs, refresh, reset };
});
