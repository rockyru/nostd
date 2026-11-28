import type {
  AgentWorkflowConfig,
  ContextEvidence,
  ContextManifest,
  ContextReasonCode,
  ContextStrategy,
} from '../ipc/types';
import { selectedStrategyId } from './composerControls';

/** Evidence rows rendered at most (the backend caps candidates as well). */
export const MAX_EVIDENCE_ROWS = 100;
/** Longest query sent (the backend limit). */
export const MAX_CONTEXT_QUERY_CHARS = 4000;

/** The session's execution strategy as a retrieval strategy (`custom` → balanced). */
export function contextStrategyFor(cfg: AgentWorkflowConfig): ContextStrategy {
  const id = selectedStrategyId(cfg);
  return id === 'custom' ? 'balanced' : id;
}

const STRATEGY_LABELS: Record<ContextStrategy, string> = {
  performance: 'Performance',
  balanced: 'Balanced',
  economy: 'Economy',
  precision: 'Precision',
  manual: 'Manual (explicit paths only)',
};

export function formatContextStrategy(s: ContextStrategy): string {
  return STRATEGY_LABELS[s];
}

const REASON_LABELS: Record<ContextReasonCode, string> = {
  lexical_match: 'lexical',
  path_match: 'path',
  explicit_path: 'explicit',
  changed_file: 'changed',
  diagnostic: 'diagnostic',
  required_instruction: 'instructions',
};

export function formatReasonCode(code: string): string {
  return REASON_LABELS[code as ContextReasonCode] ?? code;
}

/** `src/a.ts:10-42`, or `src/a.ts (diff)` for a diff item. */
export function formatEvidenceLocation(e: Pick<ContextEvidence, 'relativePath' | 'startLine' | 'endLine' | 'kind'>): string {
  if (e.kind === 'diff') return `${e.relativePath} (diff)`;
  return e.startLine === e.endLine
    ? `${e.relativePath}:${e.startLine}`
    : `${e.relativePath}:${e.startLine}-${e.endLine}`;
}

export function formatTokenCount(n: number): string {
  if (n >= 10_000) return `${Math.round(n / 1000)}k`;
  if (n >= 1000) return `${(n / 1000).toFixed(1).replace(/\.0$/, '')}k`;
  return String(n);
}

/** "~3.2k / 12k est. tokens": always labelled as an estimate. */
export function formatPackageTokens(m: Pick<ContextManifest, 'estimatedTokens' | 'budget'>): string {
  return `~${formatTokenCount(m.estimatedTokens)} / ${formatTokenCount(m.budget)} est. tokens`;
}

const EXCLUDED_LABELS: Record<string, string> = {
  secrets: 'possible secrets',
  denied: 'denied by policy',
  stale: 'changed since indexing',
  duplicate: 'duplicates',
  budget: 'over budget',
  unreadable: 'unreadable',
};

/** Non-zero excluded counts as text (counts only, never content). */
export function formatExcludedCounts(counts: Record<string, number>): string[] {
  return Object.keys(counts)
    .sort()
    .filter((k) => (counts[k] ?? 0) > 0)
    .map((k) => `${counts[k]} ${EXCLUDED_LABELS[k] ?? k}`);
}

/** Warning text without the machine prefix (`stale_evidence: ...`). */
export function formatContextWarning(w: string): string {
  const m = /^[a-z_]+:\s*(.*)$/s.exec(w);
  const text = m ? m[1] : w;
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** Whether a retrieval error is the "mandatory instructions do not fit" case. */
export function isInsufficientBudget(message: string): boolean {
  return message.includes('insufficient_budget');
}

/** Attachment file name for a rendered package. */
export function contextAttachmentName(m: Pick<ContextManifest, 'packageId'>): string {
  return `nostd-context-${m.packageId.slice(0, 8)}.md`;
}

/** Comma/newline separated repository-relative paths, trimmed and deduplicated. */
export function parseExplicitPaths(raw: string): string[] {
  const out: string[] = [];
  for (const part of raw.split(/[\n,]/)) {
    const p = part.trim();
    if (p && !out.includes(p)) out.push(p);
  }
  return out.slice(0, 32);
}

/** Last user prompt of a session, bounded for the query box. */
export function lastPromptText(
  prompts: readonly { sessionId: string; text: string }[],
  sessionId: string | null,
): string {
  if (!sessionId) return '';
  for (let i = prompts.length - 1; i >= 0; i -= 1) {
    if (prompts[i].sessionId === sessionId) {
      return prompts[i].text.slice(0, MAX_CONTEXT_QUERY_CHARS);
    }
  }
  return '';
}
