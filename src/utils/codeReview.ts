import type {
  AgentBillingMode,
  AgentProviderId,
  AgentWorkflowConfig,
  ReviewDepth,
  ReviewFinding,
  ReviewSeverity,
} from '../ipc/types';
import { isValidationCommand } from './orchestrationGraph';
import type { ToolStepLike } from './turnSummary';

/** Review depth each execution strategy uses by default. */
export function reviewDepthForWorkflow(workflow: AgentWorkflowConfig): ReviewDepth {
  if (!workflow.enabled) return 'standard';
  switch (workflow.profile) {
    case 'performance':
      return 'light';
    case 'economy':
      return 'focused';
    case 'precision':
      return 'deep';
    default:
      return 'standard';
  }
}

export const REVIEW_DEPTH_LABELS: Record<ReviewDepth, { label: string; hint: string }> = {
  light: { label: 'Light', hint: 'Changed lines only' },
  standard: { label: 'Standard', hint: 'Changes and affected code' },
  focused: { label: 'Focused', hint: 'Riskiest hunks only' },
  deep: { label: 'Deep', hint: 'Adds security and regression analysis' },
};

export const SEVERITY_ORDER: ReviewSeverity[] = ['critical', 'high', 'medium', 'low', 'info'];

export function severityCounts(findings: readonly ReviewFinding[]): Record<ReviewSeverity, number> {
  const counts: Record<ReviewSeverity, number> = { critical: 0, high: 0, medium: 0, low: 0, info: 0 };
  for (const f of findings) counts[f.severity] += 1;
  return counts;
}

/** "1 high · 2 medium" — highest severities first, zero buckets omitted. */
export function formatSeveritySummary(findings: readonly ReviewFinding[]): string {
  const counts = severityCounts(findings);
  return SEVERITY_ORDER.filter((s) => counts[s] > 0)
    .map((s) => `${counts[s]} ${s}`)
    .join(' · ');
}

interface TimelineItemLike extends ToolStepLike {
  kind: string;
  text?: string;
}

/** Assistant text of the most recent turn (everything after the last user message). */
export function lastTurnAssistantText(items: readonly TimelineItemLike[]): string {
  let start = 0;
  for (let i = items.length - 1; i >= 0; i -= 1) {
    if (items[i].kind === 'user') {
      start = i + 1;
      break;
    }
  }
  return items
    .slice(start)
    .filter((it) => it.kind === 'assistant' && it.text)
    .map((it) => it.text as string)
    .join('\n');
}

/** First user message of a session: the original request the work was for. */
export function originalRequirements(items: readonly TimelineItemLike[]): string | null {
  const first = items.find((it) => it.kind === 'user' && (it.text ?? '').trim());
  return first?.text?.trim() ?? null;
}

/** "pnpm test — completed" lines for the test/lint/build commands the session ran. */
export function validationSummary(items: readonly TimelineItemLike[]): string | null {
  const lines: string[] = [];
  for (const it of items) {
    if (it.kind !== 'tool' || !isValidationCommand(it)) continue;
    const title = (it.title ?? '').trim() || 'command';
    lines.push(`${title} — ${it.status ?? 'unknown'}`);
  }
  return lines.length ? lines.slice(-20).join('\n') : null;
}

/** Prompt sent to the implementation session when the user clicks "Fix findings". */
export function buildFixPrompt(findings: readonly ReviewFinding[]): string {
  const out: string[] = [
    'An independent code review of your changes requested the fixes below.',
    'Fix each one, keep unrelated code unchanged, then rerun the relevant tests and lint.',
    'If you disagree with a finding, explain why instead of changing the code.',
    '',
  ];
  findings.forEach((f, i) => {
    const where = f.file ? ` (${f.file}${f.line ? `:${f.line}` : ''})` : '';
    out.push(`${i + 1}. [${f.severity}] ${f.title}${where}`);
    if (f.detail) out.push(`   ${f.detail}`);
    if (f.suggestion) out.push(`   Suggested fix: ${f.suggestion}`);
  });
  return out.join('\n');
}

/** Hard cap on automatic fix rounds, whatever the user sets. */
export const MAX_AUTO_FIX_ROUNDS = 5;

export function clampAutoFixRounds(n: number): number {
  if (!Number.isFinite(n)) return 2;
  return Math.min(MAX_AUTO_FIX_ROUNDS, Math.max(1, Math.round(n)));
}

/** The auto-fix loop is only allowed on pay-per-token API billing. */
export function isAutoFixEligible(billingMode: AgentBillingMode | undefined): boolean {
  return billingMode === 'api-metered';
}

/** True when `severity` meets the minimum; no minimum means everything counts. */
export function atOrAboveSeverity(severity: ReviewSeverity, min: string | null | undefined): boolean {
  const minIdx = SEVERITY_ORDER.indexOf((min ?? '') as ReviewSeverity);
  if (minIdx === -1) return true;
  return SEVERITY_ORDER.indexOf(severity) <= minIdx;
}

interface ApprovalRunLike {
  sourceTitle: string;
  depth: ReviewDepth;
  round: number;
  dismissedIds: readonly string[];
  report: { findings: readonly ReviewFinding[] } | null;
}

/** Default commit message for an approved review chain (rounds oldest first). */
export function buildApprovalCommitMessage(chain: readonly ApprovalRunLike[]): string {
  const last = chain[chain.length - 1];
  if (!last) return '';
  const title = last.sourceTitle.trim().split('\n')[0].slice(0, 72) || 'Reviewed changes';
  const dismissed = last.dismissedIds.length;
  const fixed = chain
    .slice(0, -1)
    .reduce((n, r) => n + (r.report?.findings.length ?? 0) - r.dismissedIds.length, 0);
  const lines = [
    `Reviewed by nostd: ${REVIEW_DEPTH_LABELS[last.depth].label.toLowerCase()} review, ${last.round} round${last.round === 1 ? '' : 's'}.`,
  ];
  if (fixed > 0) lines.push(`Findings addressed in earlier rounds: ${fixed}.`);
  if (dismissed > 0) lines.push(`Findings dismissed by the approver: ${dismissed}.`);
  return `${title}\n\n${lines.join('\n')}`;
}

/** Which provider/model reviews; 'same' reuses the reviewed session's provider. */
export interface ReviewerChoice {
  provider: AgentProviderId | 'same';
  /** Model id, or 'default' for the provider's own default. */
  model: string;
}

export const SAME_REVIEWER: ReviewerChoice = { provider: 'same', model: 'default' };

/** Reviewer for a strategy, falling back to the reviewed session's provider. */
export function resolveReviewer(
  byStrategy: Partial<Record<string, ReviewerChoice>>,
  strategyKey: string,
  sourceProvider: AgentProviderId,
): { provider: AgentProviderId; model: string | null } {
  const choice = byStrategy[strategyKey] ?? SAME_REVIEWER;
  const provider = choice.provider === 'same' ? sourceProvider : choice.provider;
  const model = choice.model.trim();
  // A model only makes sense for the provider it was picked for.
  return { provider, model: choice.provider !== 'same' && model && model !== 'default' ? model : null };
}

export const BILLING_NOTES: Record<AgentBillingMode, string> = {
  subscription: "uses your plan's quota",
  'api-metered': 'is billed to your API key',
  local: 'runs on your local model',
  unknown: 'has unknown billing',
};

/** Strategy key used to store reviewer choices (disabled workflow = manual). */
export function reviewStrategyKey(workflow: AgentWorkflowConfig): string {
  return workflow.enabled ? workflow.profile : 'manual';
}

/** A review finding placed on a line of the open file (Editor margin + hover). */
export interface ReviewMarker {
  id: string;
  line: number;
  severity: ReviewSeverity;
  message: string;
}

/** Normalises "./src/a.ts" and "src\\a.ts" to "src/a.ts" for path comparison. */
export function normalizeReviewPath(p: string): string {
  return p.trim().replace(/\\/g, '/').replace(/^\.\//, '').replace(/^\/+/, '');
}

export function reviewMarkersForFile(
  findings: readonly ReviewFinding[],
  relativePath: string,
): ReviewMarker[] {
  const target = normalizeReviewPath(relativePath);
  return findings
    .filter((f) => f.file && normalizeReviewPath(f.file) === target)
    .map((f) => {
      const parts = [`nostd review · ${f.severity}: ${f.title}`];
      if (f.detail) parts.push(f.detail);
      if (f.suggestion) parts.push(`Suggested fix: ${f.suggestion}`);
      return { id: f.id, line: Math.max(1, f.line ?? 1), severity: f.severity, message: parts.join('\n\n') };
    });
}

export type GateState = 'pass' | 'fail' | 'pending' | 'none';

export interface QualityGate {
  state: GateState;
  checks: { label: string; state: GateState; detail: string }[];
}

/**
 * Pull request quality checks: AI review (no open critical/high findings) and
 * CI (latest run on the head branch). Advisory only; nostd never merges.
 */
export function pullQualityGate(
  review: {
    status: 'running' | 'done';
    report: { parseError: string | null } | null;
    open: readonly ReviewFinding[];
  } | null,
  ci: { status: string; conclusion: string | null } | null,
): QualityGate {
  const checks: QualityGate['checks'] = [];
  if (!review) checks.push({ label: 'AI review', state: 'none', detail: 'Not reviewed yet' });
  else if (review.status === 'running') checks.push({ label: 'AI review', state: 'pending', detail: 'Running' });
  else if (!review.report || review.report.parseError)
    checks.push({ label: 'AI review', state: 'fail', detail: 'Result could not be read' });
  else {
    const blocking = review.open.filter((f) => f.severity === 'critical' || f.severity === 'high');
    checks.push({
      label: 'AI review',
      state: blocking.length ? 'fail' : 'pass',
      detail: review.open.length ? formatSeveritySummary(review.open) : 'No open findings',
    });
  }
  if (!ci) checks.push({ label: 'CI', state: 'none', detail: 'No runs loaded for this branch' });
  else if (ci.status !== 'completed') checks.push({ label: 'CI', state: 'pending', detail: ci.status.replace(/_/g, ' ') });
  else
    checks.push({
      label: 'CI',
      state: ci.conclusion === 'success' ? 'pass' : ci.conclusion === 'skipped' || ci.conclusion === 'neutral' ? 'none' : 'fail',
      detail: ci.conclusion ?? 'unknown',
    });
  const states = checks.map((c) => c.state);
  const state: GateState = states.includes('fail')
    ? 'fail'
    : states.includes('pending')
      ? 'pending'
      : states.every((s) => s === 'pass')
        ? 'pass'
        : 'none';
  return { state, checks };
}

interface PullBodyRunLike extends ApprovalRunLike {
  report: { findings: readonly ReviewFinding[]; summary?: string } | null;
}

/** Pull request description for an approved review chain (rounds oldest first). */
export function buildApprovalPullBody(chain: readonly PullBodyRunLike[]): string {
  const last = chain[chain.length - 1];
  if (!last) return '';
  const out: string[] = [];
  if (last.report?.summary) out.push(last.report.summary.trim(), '');
  out.push(
    '## Review',
    `- ${REVIEW_DEPTH_LABELS[last.depth].label} AI review, ${last.round} round${last.round === 1 ? '' : 's'}; approved by a person in nostd.`,
  );
  const fixed = chain.slice(0, -1).flatMap((r) => (r.report?.findings ?? []).filter((f) => !r.dismissedIds.includes(f.id)));
  if (fixed.length) {
    out.push('', '### Addressed in earlier rounds');
    for (const f of fixed.slice(0, 20)) out.push(`- [${f.severity}] ${f.title}`);
  }
  const dismissed = (last.report?.findings ?? []).filter((f) => last.dismissedIds.includes(f.id));
  if (dismissed.length) {
    out.push('', '### Dismissed by the approver');
    for (const f of dismissed.slice(0, 20)) out.push(`- [${f.severity}] ${f.title}`);
  }
  return out.join('\n');
}
