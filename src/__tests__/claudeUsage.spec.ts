import { describe, expect, it } from 'vitest';
import { claudeContextTokens } from '../utils/claudeUsage';

const turn = (input: number, cacheRead: number, output: number) => ({
  kind: 'turn',
  usage: { input_tokens: input, cache_read_input_tokens: cacheRead, output_tokens: output },
});

describe('claudeContextTokens', () => {
  it('ignores the end-of-turn result total, which sums every API call', () => {
    const payloads = [
      turn(10, 40_000, 200),
      turn(12, 41_000, 300),
      turn(15, 42_000, 150),
      // Result usage: cache reads summed across 3 calls (≈123k), not the context size.
      {
        kind: 'result',
        usage: { input_tokens: 37, cache_read_input_tokens: 123_000, output_tokens: 650 },
        modelUsage: { 'claude-x': { contextWindow: 200_000 } },
      },
    ];
    const t = claudeContextTokens(payloads);
    expect(t.cacheReadTokens).toBe(42_000);
    expect(t.inputTokens).toBe(15);
    expect(t.outputTokens).toBe(150);
  });

  it('keeps the latest per-call usage across turns', () => {
    const t = claudeContextTokens([
      turn(10, 40_000, 200),
      { kind: 'result', usage: { input_tokens: 99, cache_read_input_tokens: 999_999 } },
      turn(20, 45_000, 100),
    ]);
    expect(t.cacheReadTokens).toBe(45_000);
  });

  it('falls back to result usage when no per-call usage exists', () => {
    const t = claudeContextTokens([
      { kind: 'init', model: 'claude-x' },
      { kind: 'result', usage: { input_tokens: 5, cache_read_input_tokens: 1_000, output_tokens: 7 } },
    ]);
    expect(t).toEqual({ inputTokens: 5, outputTokens: 7, cacheReadTokens: 1_000, cacheCreationTokens: 0 });
  });
});
