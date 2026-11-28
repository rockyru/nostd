import type { OrchestrationRepo, ReviewDiffStat, ReviewFileStat } from '../ipc/types';

/**
 * Combined review of a workspace task (W9): every repository's session
 * worktree change set, grouped by repository in dependency order.
 */

/** Where a repository's change set came from. */
export type RepoReviewState = 'ready' | 'noChanges' | 'noSession' | 'error';

/**
 * Per-repository validation in the aggregate. Commands declared in a
 * repository's nostd.yaml (SC-10) are listed by the review component itself
 * (read-only); nothing here runs or infers a check.
 */
export type RepoValidation = { kind: 'none' };

export interface RepoReviewRow {
  repoId: string;
  name: string;
  layer: number;
  sessionId: string | null;
  state: RepoReviewState;
  error: string | null;
  branch: string | null;
  files: ReviewFileStat[];
  additions: number;
  deletions: number;
  validation: RepoValidation;
}

export interface WorkspaceReview {
  rows: RepoReviewRow[];
  fileCount: number;
  additions: number;
  deletions: number;
}

/** Loaded change set per repository: a diffstat, an error message, or nothing (no live session). */
export type RepoStatInput = ReviewDiffStat | { error: string } | undefined;

export function aggregateWorkspaceReview(
  repos: readonly OrchestrationRepo[],
  order: readonly string[] | null,
  names: Readonly<Record<string, string>>,
  stats: Readonly<Record<string, RepoStatInput>>,
): WorkspaceReview {
  const pos = (id: string) => {
    const i = order?.indexOf(id) ?? -1;
    return i === -1 ? Number.MAX_SAFE_INTEGER : i;
  };
  const sorted = [...repos].sort((a, b) => a.layer - b.layer || pos(a.repoId) - pos(b.repoId));
  const rows = sorted.map((r): RepoReviewRow => {
    const stat = stats[r.repoId];
    const base = {
      repoId: r.repoId,
      name: names[r.repoId] ?? 'Removed repository',
      layer: r.layer,
      sessionId: r.sessionId,
      validation: { kind: 'none' } as RepoValidation,
    };
    if (!stat) {
      return { ...base, state: 'noSession', error: null, branch: null, files: [], additions: 0, deletions: 0 };
    }
    if ('error' in stat) {
      return { ...base, state: 'error', error: stat.error, branch: null, files: [], additions: 0, deletions: 0 };
    }
    const additions = stat.files.reduce((n, f) => n + f.additions, 0);
    const deletions = stat.files.reduce((n, f) => n + f.deletions, 0);
    return {
      ...base,
      state: stat.files.length ? 'ready' : 'noChanges',
      error: null,
      branch: stat.branch,
      files: stat.files,
      additions,
      deletions,
    };
  });
  return {
    rows,
    fileCount: rows.reduce((n, r) => n + r.files.length, 0),
    additions: rows.reduce((n, r) => n + r.additions, 0),
    deletions: rows.reduce((n, r) => n + r.deletions, 0),
  };
}

const MAX_PROMPT_FILES_PER_REPO = 200;

/** Prompt for the optional read-only integration review session. */
export function integrationReviewPrompt(task: string, review: WorkspaceReview): string {
  const out: string[] = [
    'READ-ONLY CROSS-REPOSITORY INTEGRATION REVIEW. Do not edit, create or delete files and do not run commands that change anything.',
    '',
    'One task was implemented by separate agents, one per repository, each in its own worktree.',
    'Review whether the changes are consistent across repositories: shared API contracts, types and',
    'schemas, renamed fields or endpoints, configuration keys, versioning and the order they must ship in.',
    'List each inconsistency with the repositories and files involved and a suggested fix.',
    '',
    'Shared task:',
    task.trim(),
    '',
    `Combined diffstat (dependencies first): ${review.fileCount} files, +${review.additions} -${review.deletions}`,
  ];
  for (const r of review.rows) {
    out.push('', `## ${r.name}${r.branch ? ` (branch ${r.branch})` : ''}`);
    if (r.state === 'noSession') out.push('(no live session; changes not available)');
    else if (r.state === 'error') out.push(`(changes unavailable: ${r.error})`);
    else if (r.state === 'noChanges') out.push('(no changes)');
    for (const f of r.files.slice(0, MAX_PROMPT_FILES_PER_REPO)) {
      out.push(`${f.path} +${f.additions} -${f.deletions}`);
    }
    if (r.files.length > MAX_PROMPT_FILES_PER_REPO) {
      out.push(`(${r.files.length - MAX_PROMPT_FILES_PER_REPO} more files)`);
    }
  }
  return out.join('\n');
}

/**
 * Output contract appended to a task-linked integration review (SC-12) so
 * its findings can be parsed and recorded against the task.
 */
export const INTEGRATION_REVIEW_FORMAT = [
  '',
  '## Output format',
  'Explain briefly, then end your reply with exactly one fenced block tagged `nostd-review` containing JSON:',
  '```nostd-review',
  '{"verdict": "approve" | "changes_requested", "summary": "one or two sentences",',
  ' "checked": ["requirements", "quality"],',
  ' "findings": [{"severity": "critical|high|medium|low|info", "category": "requirements|quality|security|performance|maintainability|tests",',
  '   "title": "short title", "file": "repository-name/path", "detail": "what is inconsistent and why", "suggestion": "how to fix it"}]}',
  '```',
  'List a category in `checked` only if you actually reviewed the changes for it.',
].join('\n');
