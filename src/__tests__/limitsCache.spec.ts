import { afterEach, describe, expect, it } from 'vitest';
import { asOfLabel, loadLimits, saveLimits } from '../utils/limitsCache';

describe('plan limits cache', () => {
  afterEach(() => localStorage.clear());

  it('round-trips per provider account', () => {
    const now = 1_800_000_000_000;
    saveLimits('claude-terminal', 'default', {
      at: now,
      windows: [{ key: '5h', label: '5-hour window', pct: 42, resetsAt: now / 1000 + 3600 }],
    });
    expect(loadLimits('claude-terminal', 'default', now)?.windows[0]?.pct).toBe(42);
    expect(loadLimits('claude-terminal', 'work', now)).toBeNull();
  });

  it('drops windows whose reset time has passed', () => {
    const now = 1_800_000_000_000;
    saveLimits('claude-terminal', 'default', {
      at: now - 7_200_000,
      windows: [
        { key: '5h', label: '5-hour window', pct: 90, resetsAt: now / 1000 - 60 },
        { key: '7d', label: '7-day window', pct: 20, resetsAt: now / 1000 + 86_400 },
      ],
    });
    const loaded = loadLimits('claude-terminal', 'default', now);
    expect(loaded?.windows.map((w) => w.key)).toEqual(['7d']);
  });

  it('ignores corrupt storage', () => {
    localStorage.setItem('nostd.planLimits.claude-terminal.default', '{oops');
    expect(loadLimits('claude-terminal', 'default')).toBeNull();
  });

  it('labels same-day snapshots with a time only', () => {
    const now = new Date(2026, 10, 27, 15, 0).getTime();
    expect(asOfLabel(now - 60_000, now)).toMatch(/^as of \d/);
    expect(asOfLabel(now - 3 * 86_400_000, now)).toMatch(/^as of [A-Za-z]{3} \d+, /);
  });
});
