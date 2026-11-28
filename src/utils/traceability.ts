import type { CoverageState, CoverageSummary, EvidenceKind, EvidenceResult } from '../ipc/types';

/** State text; always shown with an icon so colour is never the only cue. */
export const COVERAGE_STATE_LABEL: Record<CoverageState, string> = {
  unverified: 'Unverified',
  verified: 'Verified',
  failed: 'Failed',
  stale: 'Stale',
  waived: 'Waived',
  not_applicable: 'Not applicable',
};

export const COVERAGE_STATE_ICON: Record<CoverageState, string> = {
  unverified: '○',
  verified: '✓',
  failed: '✕',
  stale: '↻',
  waived: '–',
  not_applicable: '∅',
};

export function coverageTone(s: CoverageState): 'done' | 'danger' | 'attention' | 'neutral' {
  if (s === 'verified') return 'done';
  if (s === 'failed') return 'danger';
  if (s === 'stale') return 'attention';
  return 'neutral';
}

export const EVIDENCE_KIND_LABEL: Record<EvidenceKind, string> = {
  validation_command: 'Command',
  manual: 'Manual',
  review: 'Review',
  ci: 'CI',
};

export const EVIDENCE_RESULT_LABEL: Record<EvidenceResult, string> = {
  pass: 'Pass',
  fail: 'Fail',
  error: 'Error',
};

/**
 * "3 of 5 requirements verified · 1 waived · 1 stale". Never a percentage;
 * zero applicable requirements is "N/A", not 100%.
 */
export function formatCoverageSummary(s: CoverageSummary): string {
  if (s.applicable === 0) {
    return s.notApplicable > 0
      ? `Coverage: N/A (all ${s.notApplicable} requirements not applicable)`
      : 'Coverage: N/A (no applicable requirements)';
  }
  const noun = s.applicable === 1 ? 'requirement' : 'requirements';
  const parts = [`${s.verified} of ${s.applicable} ${noun} verified`];
  if (s.failed) parts.push(`${s.failed} failed`);
  if (s.waived) parts.push(`${s.waived} waived`);
  if (s.stale) parts.push(`${s.stale} stale`);
  if (s.notApplicable) parts.push(`${s.notApplicable} not applicable`);
  return parts.join(' · ');
}

/** Display form of an argv: each argument quoted only when needed. */
export function formatArgv(argv: readonly string[]): string {
  return argv.map((a) => (/^[A-Za-z0-9_./:=@%+-]+$/.test(a) ? a : JSON.stringify(a))).join(' ');
}

/** Short fingerprint: tree id and spec hash prefixes. */
export function shortFingerprint(treeId: string | null, specHash: string): string {
  return `${treeId ? treeId.slice(0, 7) : 'no-git'}/${specHash.slice(0, 7)}`;
}
