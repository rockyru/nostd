import type {
  GitHubPullRequest,
  GitHubRepoSummary,
  GitHubWorkflowRun,
  ServerProfile,
} from '../ipc/types';

/** Why a repository row has no GitHub data (W10). */
export type RepoOpsState = 'ok' | 'no-remote' | 'auth-required' | 'error';

export interface RepoOpsRunSummary {
  id: number;
  name: string;
  status: string;
  conclusion: string | null;
  headBranch: string | null;
  htmlUrl: string;
  updatedAt: string;
}

/** One repository's row in the workspace Ops overview. */
export interface RepoOpsSummary {
  workspaceId: string;
  name: string;
  slug: string | null;
  slugSource: 'binding' | 'remote' | null;
  state: RepoOpsState;
  error: string | null;
  openPulls: number | null;
  /** True when the open-PR page was full, so the count is a lower bound. */
  pullsTruncated: boolean;
  /** Open issues without pull requests (GitHub counts PRs as issues). */
  openIssues: number | null;
  recentRuns: RepoOpsRunSummary[];
  /** Latest run per workflow name that failed. */
  failingWorkflows: number;
  servers: Pick<ServerProfile, 'id' | 'name' | 'environment'>[];
}

export const PULLS_PAGE = 100;
export const RECENT_RUNS = 5;

const FAILED = new Set(['failure', 'timed_out', 'startup_failure', 'action_required']);

/** Pure aggregation of what the GitHub API returned for one repository. */
export function summarizeRepoGitHub(input: {
  pulls: GitHubPullRequest[];
  runs: GitHubWorkflowRun[];
  repo: GitHubRepoSummary | null;
}): Pick<
  RepoOpsSummary,
  'openPulls' | 'pullsTruncated' | 'openIssues' | 'recentRuns' | 'failingWorkflows'
> {
  const open = input.pulls.filter((p) => p.state === 'open' && !p.mergedAt);
  const pullsTruncated = input.pulls.length >= PULLS_PAGE;
  const openIssues =
    input.repo === null || pullsTruncated
      ? null
      : Math.max(0, input.repo.openIssuesCount - open.length);
  const sorted = [...input.runs].sort((a, b) => b.createdAt.localeCompare(a.createdAt));
  const latestByWorkflow = new Map<string, GitHubWorkflowRun>();
  for (const r of sorted) {
    if (!latestByWorkflow.has(r.name)) latestByWorkflow.set(r.name, r);
  }
  const failingWorkflows = [...latestByWorkflow.values()].filter(
    (r) => r.status === 'completed' && r.conclusion !== null && FAILED.has(r.conclusion),
  ).length;
  return {
    openPulls: open.length,
    pullsTruncated,
    openIssues,
    recentRuns: sorted.slice(0, RECENT_RUNS).map((r) => ({
      id: r.id,
      name: r.name,
      status: r.status,
      conclusion: r.conclusion,
      headBranch: r.headBranch,
      htmlUrl: r.htmlUrl,
      updatedAt: r.updatedAt,
    })),
    failingWorkflows,
  };
}

/** Server profiles bound to one workspace folder (global profiles excluded). */
export function serversForRepo(
  profiles: ServerProfile[],
  workspaceId: string,
): RepoOpsSummary['servers'] {
  return profiles
    .filter((p) => p.workspaceId === workspaceId)
    .map((p) => ({ id: p.id, name: p.name, environment: p.environment }));
}

export function classifyGitHubError(message: string): RepoOpsState {
  return message.includes('[GITHUB_AUTH_REQUIRED]') ? 'auth-required' : 'error';
}

/** Maps `items` through `fn` with at most `limit` calls in flight, preserving order. */
export async function mapLimited<T, R>(
  items: readonly T[],
  limit: number,
  fn: (item: T, index: number) => Promise<R>,
): Promise<R[]> {
  const out: R[] = new Array(items.length);
  let next = 0;
  const worker = async (): Promise<void> => {
    while (next < items.length) {
      const i = next++;
      out[i] = await fn(items[i], i);
    }
  };
  const n = Math.max(1, Math.min(limit, items.length));
  await Promise.all(Array.from({ length: n }, worker));
  return out;
}

export function runTone(run: Pick<RepoOpsRunSummary, 'status' | 'conclusion'>): string {
  if (run.status !== 'completed') return 'running';
  if (run.conclusion === 'success') return 'success';
  if (run.conclusion && FAILED.has(run.conclusion)) return 'failed';
  return 'neutral';
}
