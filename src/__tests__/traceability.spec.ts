import { describe, expect, it } from 'vitest';
import type { CoverageSummary } from '../ipc/types';
import {
  COVERAGE_STATE_ICON,
  COVERAGE_STATE_LABEL,
  coverageTone,
  formatArgv,
  formatCoverageSummary,
  shortFingerprint,
} from '../utils/traceability';

const summary = (over: Partial<CoverageSummary> = {}): CoverageSummary => ({
  applicable: 5,
  verified: 3,
  failed: 0,
  stale: 1,
  waived: 1,
  unverified: 0,
  notApplicable: 0,
  ...over,
});

describe('coverage formatting', () => {
  it('counts, never a percentage', () => {
    expect(formatCoverageSummary(summary())).toBe('3 of 5 requirements verified · 1 waived · 1 stale');
    expect(formatCoverageSummary(summary({ applicable: 1, verified: 1, stale: 0, waived: 0 }))).toBe(
      '1 of 1 requirement verified',
    );
    expect(formatCoverageSummary(summary({ failed: 2, notApplicable: 1 }))).toContain('2 failed');
    expect(formatCoverageSummary(summary())).not.toContain('%');
  });

  it('zero applicable is N/A, not 100%', () => {
    expect(formatCoverageSummary(summary({ applicable: 0, verified: 0, stale: 0, waived: 0 }))).toBe(
      'Coverage: N/A (no applicable requirements)',
    );
    expect(
      formatCoverageSummary(summary({ applicable: 0, verified: 0, stale: 0, waived: 0, notApplicable: 2 })),
    ).toBe('Coverage: N/A (all 2 requirements not applicable)');
  });

  it('every state has a text label and an icon', () => {
    for (const s of Object.keys(COVERAGE_STATE_LABEL) as Array<keyof typeof COVERAGE_STATE_LABEL>) {
      expect(COVERAGE_STATE_LABEL[s]).toBeTruthy();
      expect(COVERAGE_STATE_ICON[s]).toBeTruthy();
    }
    expect(coverageTone('verified')).toBe('done');
    expect(coverageTone('waived')).toBe('neutral');
  });

  it('shows argv exactly, quoting only where needed', () => {
    expect(formatArgv(['pnpm', 'test', '--', '--grep', 'login page'])).toBe('pnpm test -- --grep "login page"');
    expect(formatArgv(['cargo', '$(id)'])).toBe('cargo "$(id)"');
    expect(shortFingerprint('abcdef123456', '0123456789')).toBe('abcdef1/0123456');
    expect(shortFingerprint(null, '0123456789')).toBe('no-git/0123456');
  });
});
