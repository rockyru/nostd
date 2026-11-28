import type {
  ReviewCategory,
  ReviewCategorySummary,
  ReviewFinding,
  ReviewReport,
  ReviewSeverity,
} from '../ipc/types';
import { atOrAboveSeverity } from './codeReview';

/**
 * The review lifecycle the Review tab is built around. Derived only from what
 * the review run recorded and the current change-set fingerprint; nothing is
 * assumed when evidence is missing.
 */
export type ReviewLifecycle =
  | 'notReviewed'
  | 'reviewing'
  | 'changesRequested'
  | 'readyForApproval'
  | 'outdated'
  | 'committed'
  | 'failed';

export type LifecycleTone = 'muted' | 'running' | 'warn' | 'ok' | 'danger';

/** The parts of a review run the lifecycle needs (a subset of `ReviewRun`). */
export interface ReviewRunLike {
  status: 'running' | 'done';
  report: ReviewReport | null;
  treeId: string | null;
  approval: { sha: string; pullUrl?: string | null } | null;
  pull?: unknown;
  /** Set when the user cancelled the reviewer. */
  outcome?: 'cancelled' | null;
  dismissedIds: string[];
  dismissals?: Record<string, FindingDismissal>;
  /** Findings the user marked resolved (`review_finding_set_status`, SC-11). */
  resolvedIds?: string[];
  policy: { minSeverity: ReviewSeverity | null } | null;
  round: number;
}

export interface FindingDismissal {
  reason: string;
  at: number;
}

export function reviewLifecycle(input: {
  run: ReviewRunLike | null;
  openCount: number;
  /** Fingerprint of the change set now; null when unknown (not compared). */
  currentTreeId: string | null;
}): ReviewLifecycle {
  const { run, openCount, currentTreeId } = input;
  if (!run) return 'notReviewed';
  if (run.status === 'running') return 'reviewing';
  if (run.approval) return 'committed';
  if (!run.report || run.report.parseError) return 'failed';
  // Only compared when both fingerprints are known; pull reviews have none.
  if (!run.pull && run.treeId && currentTreeId && currentTreeId !== run.treeId) return 'outdated';
  if (openCount > 0) return 'changesRequested';
  return 'readyForApproval';
}

export interface LifecycleMeta {
  title: string;
  description: string;
  tone: LifecycleTone;
}

export function lifecycleMeta(state: ReviewLifecycle, run: ReviewRunLike | null): LifecycleMeta {
  switch (state) {
    case 'notReviewed':
      return { title: 'Not reviewed', description: 'Changes available for review', tone: 'muted' };
    case 'reviewing':
      return {
        title: 'Reviewing',
        description: 'Independent reviewer is analyzing changes',
        tone: 'running',
      };
    case 'changesRequested':
      return {
        title: 'Changes requested',
        description: 'Unresolved findings require attention',
        tone: 'warn',
      };
    case 'readyForApproval':
      return { title: 'Ready for approval', description: 'No blocking findings remain', tone: 'ok' };
    case 'outdated':
      return {
        title: 'Review outdated',
        description: 'Changes modified since last review',
        tone: 'warn',
      };
    case 'committed':
      return { title: 'Committed', description: 'Reviewed change set committed', tone: 'ok' };
    case 'failed':
      if (run?.outcome === 'cancelled') {
        return { title: 'Review cancelled', description: 'You stopped the reviewer', tone: 'muted' };
      }
      return {
        title: 'Review failed',
        description: run?.report?.parseError?.trim() || 'Reviewer could not complete execution',
        tone: 'danger',
      };
  }
}

// --- Findings --------------------------------------------------------------

export interface FindingGroups {
  /** Not dismissed and at or above the repo's minimum severity. */
  open: ReviewFinding[];
  /**
   * Marked resolved by the user, or reported in the previous round of this
   * review chain and no longer reported now.
   */
  resolved: ReviewFinding[];
  /** Dismissed by the user, with the reason when one was given. */
  dismissed: { finding: ReviewFinding; reason: string | null }[];
  /** Below the repo's minimum severity (hidden from counts and approval). */
  belowThreshold: ReviewFinding[];
}

/** Identity of a finding across review rounds (ids are per report). */
export function findingKey(f: ReviewFinding): string {
  return [f.category, f.title.trim().toLowerCase().replace(/\s+/g, ' '), f.file ?? ''].join('|');
}

/**
 * No progress (SC-11 remediation bound): the same open findings, by
 * identity, in two rounds in a row. Never true when either round is clean.
 */
export function sameOpenFindings(previous: readonly ReviewFinding[], current: readonly ReviewFinding[]): boolean {
  if (!previous.length || !current.length) return false;
  const a = new Set(previous.map(findingKey));
  const b = new Set(current.map(findingKey));
  return a.size === b.size && [...a].every((k) => b.has(k));
}

/**
 * Splits a run's findings. "Resolved" needs evidence: a finding the previous
 * round of the same chain reported as open that this round no longer reports.
 * A first review has nothing resolved.
 */
export function groupFindings(
  run: ReviewRunLike | null,
  previousRound: ReviewRunLike | null = null,
): FindingGroups {
  const groups: FindingGroups = { open: [], resolved: [], dismissed: [], belowThreshold: [] };
  const findings = run?.report?.findings ?? [];
  if (!run) return groups;
  const min = run.policy?.minSeverity ?? null;
  const marked = new Set(run.resolvedIds ?? []);
  for (const f of findings) {
    if (marked.has(f.id) && !run.dismissedIds.includes(f.id)) {
      groups.resolved.push(f);
    } else if (run.dismissedIds.includes(f.id)) {
      groups.dismissed.push({ finding: f, reason: run.dismissals?.[f.id]?.reason ?? null });
    } else if (!atOrAboveSeverity(f.severity, min)) {
      groups.belowThreshold.push(f);
    } else {
      groups.open.push(f);
    }
  }
  if (previousRound?.report && !previousRound.report.parseError && run.report && !run.report.parseError) {
    const now = new Set(findings.map(findingKey));
    const prevGroups = groupFindings(previousRound);
    groups.resolved.push(...prevGroups.open.filter((f) => !now.has(findingKey(f))));
  }
  return groups;
}

/** Severity counters for unresolved (open) findings only. */
export function openSeverityCounts(open: readonly ReviewFinding[]): Record<'critical' | 'high' | 'medium' | 'low', number> {
  const counts = { critical: 0, high: 0, medium: 0, low: 0 };
  for (const f of open) {
    if (f.severity === 'critical' || f.severity === 'high' || f.severity === 'medium' || f.severity === 'low') {
      counts[f.severity] += 1;
    }
  }
  return counts;
}

// --- Coverage --------------------------------------------------------------

export type CoverageStatus = 'passed' | 'findings' | 'notChecked' | 'notApplicable';

export interface CoverageRow {
  category: ReviewCategory;
  label: string;
  status: CoverageStatus;
  /** "Passed", "2 open", "1 reported · dismissed", "Not checked", "Not applicable". */
  detail: string;
}

export const CATEGORY_LABELS: Record<ReviewCategory, string> = {
  requirements: 'Requirements alignment',
  quality: 'Code quality',
  security: 'Security',
  performance: 'Performance',
  maintainability: 'Maintainability',
  tests: 'Test coverage',
  requirementsAlignment: 'Approved requirements',
};

/**
 * One row per category, from the reviewer's own report. A category shows
 * "Passed" only when the report says so (the parser requires the reviewer to
 * list it as checked) and no finding was reported in it.
 */
export function coverageRows(
  categories: readonly ReviewCategorySummary[],
  findings: readonly ReviewFinding[],
  open: readonly ReviewFinding[],
): CoverageRow[] {
  return categories.map((c) => {
    const reported = findings.filter((f) => f.category === c.category).length;
    const openHere = open.filter((f) => f.category === c.category).length;
    let status: CoverageStatus =
      c.status === 'passed' || c.status === 'notApplicable' || c.status === 'findings'
        ? c.status
        : 'notChecked';
    if (reported > 0) status = 'findings';
    let detail: string;
    if (status === 'findings') {
      detail = openHere > 0 ? `${openHere} open` : `${reported} reported · none open`;
    } else if (status === 'passed') {
      detail = 'Passed';
    } else if (status === 'notApplicable') {
      detail = 'Not applicable';
    } else {
      detail = 'Not checked';
    }
    return { category: c.category, label: CATEGORY_LABELS[c.category] ?? c.category, status, detail };
  });
}

// --- Actions ---------------------------------------------------------------

export type ReviewActionId =
  | 'run'
  | 'cancel'
  | 'fix'
  | 'approve'
  | 'openSource'
  | 'rerun'
  | 'retry'
  | 'openReview'
  | 'openPull';

export interface ReviewAction {
  id: ReviewActionId;
  label: string;
}

export interface ActionContext {
  /** Pull request reviews are advisory: no fix, no commit. */
  isPull: boolean;
  /** The open chat is the session whose changes were reviewed. */
  viewingSource: boolean;
  /** That session is still open (it can commit or receive fixes). */
  sourceOpen: boolean;
  pullUrl: string | null;
}

/**
 * The one primary action for the state. Actions that run in the reviewed
 * session (start a review, approve and commit) first send you there when you
 * are looking at another chat, e.g. the reviewer's.
 */
export function primaryReviewAction(state: ReviewLifecycle, ctx: ActionContext): ReviewAction | null {
  const inSource = (action: ReviewAction): ReviewAction | null => {
    if (ctx.viewingSource) return action;
    return ctx.sourceOpen ? { id: 'openSource', label: 'Open source session' } : null;
  };
  switch (state) {
    case 'notReviewed':
      return inSource({ id: 'run', label: 'Run review' });
    case 'reviewing':
      return { id: 'cancel', label: 'Cancel review' };
    case 'changesRequested':
      if (ctx.isPull) return { id: 'openReview', label: 'Open review' };
      return ctx.sourceOpen ? { id: 'fix', label: 'Fix findings' } : null;
    case 'readyForApproval':
      if (ctx.isPull) return { id: 'openReview', label: 'Open review' };
      return inSource({ id: 'approve', label: 'Approve & commit' });
    case 'outdated':
      if (ctx.isPull) return { id: 'openReview', label: 'Open review' };
      return inSource({ id: 'rerun', label: 'Run another review' });
    case 'committed':
      return ctx.pullUrl?.startsWith('https://') ? { id: 'openPull', label: 'Open pull request' } : null;
    case 'failed':
      if (ctx.isPull) return { id: 'openReview', label: 'Open review' };
      return inSource({ id: 'retry', label: 'Retry review' });
  }
}

/** Why approval is not possible from here, when the source session is the blocker. */
export function sourceSessionNotice(
  state: ReviewLifecycle,
  ctx: ActionContext,
): { title: string; text: string } | null {
  if (ctx.isPull || state === 'committed' || state === 'reviewing') return null;
  // Fixes go to the source session from anywhere; only say so when it's closed.
  if (state === 'changesRequested') {
    return ctx.sourceOpen
      ? null
      : {
          title: 'Source session closed',
          text: 'Reopen the session that made these changes (Recent sessions) to send it the fixes.',
        };
  }
  if (ctx.viewingSource) return null;
  return ctx.sourceOpen
    ? { title: 'Source session required', text: 'Return to the session that owns these changes to commit them.' }
    : {
        title: 'Source session closed',
        text: 'Reopen the session that made these changes (Recent sessions) to commit or review them again.',
      };
}

export function formatDuration(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  return `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}`;
}
