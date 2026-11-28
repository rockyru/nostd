import type { DriftItem, DriftRemediation } from '../ipc/types';

/** Drift reasons as short phrases (codes come from Rust, SC-11). */
export const DRIFT_REASON_LABEL: Record<string, string> = {
  requirements_changed: 'Requirements changed',
  spec_missing: 'spec.md missing',
  plan_changed: 'Plan changed',
  plan_missing: 'plan.md missing',
  source_changed: 'Source changed',
  source_unknown: 'Source cannot be compared',
  base_changed: 'Base ref moved',
  base_unknown: 'Base cannot be compared',
};

export const REMEDIATION_LABEL: Record<DriftRemediation, string> = {
  re_approve: 'Re-approve',
  re_run_validation: 'Re-run validation',
  re_review: 'Re-review',
};

const ORDER: DriftRemediation[] = ['re_approve', 're_run_validation', 're_review'];

export function driftReasonLabel(reason: string): string {
  return DRIFT_REASON_LABEL[reason] ?? reason.replace(/_/g, ' ');
}

/**
 * The actions to offer: each remediation the items need, in a fixed order,
 * limited to those the host view can carry out.
 */
export function driftActions(
  items: readonly DriftItem[],
  available: readonly DriftRemediation[],
): DriftRemediation[] {
  const needed = new Set(items.map((i) => i.remediation));
  return ORDER.filter((r) => needed.has(r) && available.includes(r));
}

/** One-line summary, e.g. "3 stale: requirements changed, source changed". */
export function driftSummary(items: readonly DriftItem[]): string {
  if (!items.length) return '';
  const reasons = Array.from(new Set(items.map((i) => driftReasonLabel(i.reason).toLowerCase())));
  return `${items.length} stale: ${reasons.join(', ')}`;
}
