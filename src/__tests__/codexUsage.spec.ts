import { describe, expect, it } from 'vitest';
import { codexUsage, windowLabel } from '../utils/codexUsage';

describe('codex usage', () => {
  it('returns null without usage events', () => {
    expect(codexUsage([{ method: 'session/update', payload: {} }])).toBeNull();
  });

  it('reads context from the last call and merges sparse limit updates', () => {
    const u = codexUsage([
      {
        method: 'codex/rateLimits',
        payload: {
          rateLimits: {
            primary: { usedPercent: 10, windowDurationMins: 300, resetsAt: 100 },
            secondary: { usedPercent: 30, windowDurationMins: 10080, resetsAt: 200 },
          },
        },
      },
      {
        method: 'codex/usage',
        payload: {
          tokenUsage: {
            last: { totalTokens: 27200, inputTokens: 27000, cachedInputTokens: 20000, outputTokens: 200, reasoningOutputTokens: 50 },
            total: { totalTokens: 90000 },
            modelContextWindow: 272000,
          },
        },
      },
      { method: 'codex/rateLimits', payload: { rateLimits: { primary: { usedPercent: 15, windowDurationMins: 300 } } } },
    ])!;
    expect(u.contextTokens).toBe(27200);
    expect(u.contextPct).toBe(10);
    expect(u.cachedInputTokens).toBe(20000);
    expect(u.limits.map((l) => [l.label, l.pct])).toEqual([
      ['5-hour window', 15],
      ['Weekly window', 30],
    ]);
  });

  it('labels window lengths', () => {
    expect(windowLabel(300, 'x')).toBe('5-hour window');
    expect(windowLabel(10080, 'x')).toBe('Weekly window');
    expect(windowLabel(2880, 'x')).toBe('2-day window');
    expect(windowLabel(null, 'Short window')).toBe('Short window');
  });
});
