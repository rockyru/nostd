import type {
  GitHubPullFile,
  GitHubPullRequest,
  GitHubWorkflowRun,
  LinuxMetricsSnapshot,
} from '../ipc/types';

export type PullState = 'open' | 'draft' | 'merged' | 'closed';

/** GitHub reports merged PRs as `closed`; `mergedAt` tells them apart. */
export function pullState(pr: Pick<GitHubPullRequest, 'state' | 'draft' | 'mergedAt'>): PullState {
  if (pr.mergedAt) return 'merged';
  if (pr.state === 'closed') return 'closed';
  if (pr.draft) return 'draft';
  return 'open';
}

export const PULL_STATE_LABEL: Record<PullState, string> = {
  open: 'Open',
  draft: 'Draft',
  merged: 'Merged',
  closed: 'Closed',
};

/** Client-side search over loaded PRs (title, number, branch, author). */
export function searchPulls(pulls: GitHubPullRequest[], query: string): GitHubPullRequest[] {
  const q = query.trim().toLowerCase().replace(/^#/, '');
  if (!q) return pulls;
  return pulls.filter(
    (pr) =>
      pr.title.toLowerCase().includes(q) ||
      String(pr.number) === q ||
      pr.headRef.toLowerCase().includes(q) ||
      pr.author.toLowerCase().includes(q),
  );
}

/** Shortens long branch names in the middle, keeping prefix and tail readable. */
export function truncateMiddle(text: string, max = 36): string {
  if (text.length <= max) return text;
  const keep = max - 1;
  const head = Math.ceil(keep * 0.55);
  const tail = keep - head;
  return `${text.slice(0, head)}…${text.slice(text.length - tail)}`;
}

export interface CiHealth {
  /** Success share of completed runs in the window, or null if none finished. */
  pct: number | null;
  completed: number;
  failed: number;
  running: number;
}

const FAILED_CONCLUSIONS = new Set(['failure', 'timed_out', 'startup_failure', 'action_required']);

/** Workflow-run health over the last `windowMs` (default 24h). Cancelled/skipped runs are ignored. */
export function ciHealth(runs: GitHubWorkflowRun[], nowMs: number, windowMs = 86_400_000): CiHealth {
  let completed = 0;
  let failed = 0;
  let running = 0;
  for (const run of runs) {
    const t = Date.parse(run.updatedAt || run.createdAt);
    if (!Number.isFinite(t) || nowMs - t > windowMs) continue;
    if (run.status !== 'completed') {
      running += 1;
      continue;
    }
    if (run.conclusion === 'success') completed += 1;
    else if (run.conclusion && FAILED_CONCLUSIONS.has(run.conclusion)) {
      completed += 1;
      failed += 1;
    }
  }
  return {
    pct: completed > 0 ? Math.round(((completed - failed) / completed) * 100) : null,
    completed,
    failed,
    running,
  };
}

export type ServerHealth = 'online' | 'stale' | 'unknown';

export function serverHealth(snap: LinuxMetricsSnapshot | undefined, stale: boolean): ServerHealth {
  if (!snap) return 'unknown';
  return stale ? 'stale' : 'online';
}

export function memoryPct(snap: LinuxMetricsSnapshot): number {
  if (snap.memTotalBytes <= 0) return 0;
  const used = snap.memTotalBytes - snap.memAvailableBytes;
  return Math.max(0, Math.min(100, Math.round((used / snap.memTotalBytes) * 100)));
}

/**
 * Prompt for an agent reviewing a PR checked out in its own worktree. Only
 * metadata the user can already see is included; the agent reads the diff
 * itself from the local checkout.
 */
export function buildPullReviewPrompt(
  pr: GitHubPullRequest,
  repoSlug: string,
  files: GitHubPullFile[] | null,
): string {
  const lines = [
    `Review pull request #${pr.number} in ${repoSlug}: "${pr.title}".`,
    `It is checked out in this working directory on branch nostd/pr-${pr.number} (source: ${pr.headRef}, base: ${pr.baseRef}).`,
    `Author: @${pr.author}. URL: ${pr.htmlUrl}`,
  ];
  if (files && files.length > 0) {
    lines.push('', `Changed files (${files.length}):`);
    for (const f of files.slice(0, 60)) {
      lines.push(`- ${f.filename} (${f.status}, +${f.additions}/-${f.deletions})`);
    }
    if (files.length > 60) lines.push(`- …and ${files.length - 60} more`);
  }
  lines.push(
    '',
    `Inspect the diff against the base (for example \`git fetch origin ${pr.baseRef}\` then \`git diff origin/${pr.baseRef}...HEAD\`).`,
    'Report correctness bugs, security issues and missing tests, most severe first, with file and line references.',
    'Do not push, comment on GitHub or modify the PR; this is a local, read-only review.',
  );
  return lines.join('\n');
}
