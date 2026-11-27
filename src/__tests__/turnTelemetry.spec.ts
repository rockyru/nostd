import { describe, expect, it } from 'vitest';
import {
  computeTurnTelemetry,
  formatElapsed,
  formatTokenCount,
  usageTone,
  type TelemetryItem,
} from '../utils/turnTelemetry';

const tool = (id: string, kind: string, input: Record<string, unknown>, status = 'completed'): TelemetryItem => ({
  id,
  kind: 'tool',
  title: id,
  status,
  raw: { kind, rawInput: input },
});

describe('computeTurnTelemetry', () => {
  it('only counts the current turn after the last user prompt', () => {
    const items: TelemetryItem[] = [
      { id: 'u1', kind: 'user', text: 'old' },
      tool('t-old', 'execute', { command: 'ls' }),
      { id: 'u2', kind: 'user', text: 'new' },
      tool('t1', 'execute', { command: 'pnpm test' }),
      tool('t2', 'read', { file_path: '/repo/README.md' }),
      tool('t3', 'read', { file_path: '/repo/README.md' }),
      tool('t4', 'search', { path: '/repo/src' }),
      tool('t5', 'edit', { file_path: '/repo/src/a.ts' }, 'in_progress'),
    ];
    const t = computeTurnTelemetry(items, { workspaceRoot: '/repo' });
    expect(t.commandCount).toBe(1);
    expect(t.filesInspected).toBe(2);
    expect(t.filesEdited).toBe(1);
    expect(t.phase).toBe('editing');
    expect(t.headline).toBe('Editing files');
    expect(t.currentStep).toBe('Editing src/a.ts');
    expect(t.recentSteps.map((s) => s.id)).toEqual(['t1', 't2', 't3', 't4', 't5']);
  });

  it('reports thinking, writing and compacting phases and estimates tokens', () => {
    expect(computeTurnTelemetry([{ id: 'u', kind: 'user', text: 'hi' }]).headline).toBe('Thinking');
    const writing = computeTurnTelemetry([
      { id: 'u', kind: 'user', text: 'hi' },
      { id: 'a', kind: 'assistant', text: 'x'.repeat(4000) },
    ]);
    expect(writing.phase).toBe('writing');
    expect(writing.approxTokens).toBe(1000);
    expect(writing.currentStep).toBeNull();
    expect(computeTurnTelemetry([], { compacting: true }).headline).toBe('Compacting conversation');
  });

  it('caps recent steps', () => {
    const items = Array.from({ length: 10 }, (_, i) => tool(`t${i}`, 'read', { file_path: `/f${i}` }));
    expect(computeTurnTelemetry(items, { maxRecent: 3 }).recentSteps.map((s) => s.id)).toEqual([
      't7',
      't8',
      't9',
    ]);
  });
});

describe('telemetry formatting', () => {
  it('formats elapsed time and token counts', () => {
    expect(formatElapsed(24_000)).toBe('00:24');
    expect(formatElapsed(3_725_000)).toBe('1:02:05');
    expect(formatTokenCount(950)).toBe('950');
    expect(formatTokenCount(2400)).toBe('2.4k');
    expect(formatTokenCount(48_000)).toBe('48k');
  });

  it('changes usage tone as limits approach', () => {
    expect(usageTone(5)).toBe('ok');
    expect(usageTone(69)).toBe('ok');
    expect(usageTone(70)).toBe('warn');
    expect(usageTone(86)).toBe('warn');
    expect(usageTone(90)).toBe('danger');
  });
});
