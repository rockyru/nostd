export interface ClaudeContextTokens {
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheCreationTokens: number;
}

/**
 * Token counts describing what currently occupies Claude's context window.
 *
 * Claude Code reports usage per API call (`kind: 'turn'`) and again at the end
 * of each turn (`kind: 'result'`). The result usage is summed over every call in
 * the turn, so it counts the cached prompt once per call and overstates the
 * context (often past 100%). Only per-call usage is used; result usage is a
 * fallback when no per-call usage exists (e.g. very old saved transcripts).
 */
export function claudeContextTokens(payloads: Array<Record<string, unknown>>): ClaudeContextTokens {
  const out: ClaudeContextTokens = {
    inputTokens: 0,
    outputTokens: 0,
    cacheReadTokens: 0,
    cacheCreationTokens: 0,
  };
  const hasTurnUsage = payloads.some((p) => p.kind === 'turn' && isRecord(p.usage));
  for (const p of payloads) {
    const u = p.usage;
    if (!isRecord(u)) continue;
    if (hasTurnUsage && p.kind !== 'turn') continue;
    out.inputTokens = Number(u.input_tokens ?? out.inputTokens);
    out.outputTokens = Number(u.output_tokens ?? out.outputTokens);
    out.cacheReadTokens = Number(u.cache_read_input_tokens ?? out.cacheReadTokens);
    out.cacheCreationTokens = Number(u.cache_creation_input_tokens ?? out.cacheCreationTokens);
  }
  return out;
}

function isRecord(v: unknown): v is Record<string, unknown> {
  return Boolean(v) && typeof v === 'object' && !Array.isArray(v);
}
