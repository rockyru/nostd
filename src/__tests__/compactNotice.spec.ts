import { describe, expect, it } from 'vitest';
import type { AgentEvent } from '../ipc/types';
import {
  buildFallbackCompactNotice,
  formatCompactNotice,
  formatCompactTokenCount,
  isCompactCommand,
} from '../utils/compactNotice';

describe('compactNotice utilities', () => {
  it('recognizes /compact slash commands with or without arguments', () => {
    expect(isCompactCommand('/compact')).toBe(true);
    expect(isCompactCommand('  /COMPACT  ')).toBe(true);
    expect(isCompactCommand('/compact focus on tests')).toBe(true);
    expect(isCompactCommand('/compact\nkeep errors')).toBe(true);
    expect(isCompactCommand('/compactor')).toBe(false);
    expect(isCompactCommand('please /compact this')).toBe(false);
    expect(isCompactCommand('')).toBe(false);
  });

  it('formats token counts concisely', () => {
    expect(formatCompactTokenCount(512)).toBe('512');
    expect(formatCompactTokenCount(3_617)).toBe('3.6k');
    expect(formatCompactTokenCount(408_636)).toBe('408.6k');
    expect(formatCompactTokenCount(1_000_000)).toBe('1M');
    expect(formatCompactTokenCount(1_250_000)).toBe('1.3M');
  });

  it('formats compact notices from backend payloads', () => {
    expect(formatCompactNotice({ message: 'Compaction cancelled.' })).toBe('Compaction cancelled.');
    expect(
      formatCompactNotice({
        trigger: 'manual',
        preTokens: 408_636,
        summaryTokens: 3_617,
      }),
    ).toBe('Conversation compacted · 408.6k tokens summarized to 3.6k');
    expect(
      formatCompactNotice({
        trigger: 'auto',
        preTokens: 185_000,
      }),
    ).toBe('Context auto-compacted · 185.0k tokens before compaction');
    expect(formatCompactNotice(null)).toBe('Conversation compacted');
  });

  it('builds fallback notice from acp/usage events within the turn sequence window', () => {
    const events: AgentEvent[] = [
      {
        sequence: 6087,
        method: 'acp/usage',
        payload: { usage: { inputTokens: 14_766, outputTokens: 3_578 } },
      },
      {
        sequence: 6088,
        method: 'session/update',
        payload: { update: { sessionUpdate: 'usage_update', used: 412_253, size: 1_048_576 } },
      },
      {
        sequence: 6089,
        method: 'acp/usage',
        payload: { usage: { inputTokens: 408_636, outputTokens: 3_617 } },
      },
      {
        sequence: 6095,
        method: 'acp/usage',
        payload: { usage: { inputTokens: 12_000, outputTokens: 900 } },
      },
    ];

    expect(buildFallbackCompactNotice(events, 6087, 6090)).toBe(
      'Conversation compacted · 408.6k tokens summarized to 3.6k',
    );
    expect(buildFallbackCompactNotice(events, 7000, 7010)).toBe('Conversation compacted');
  });
});
