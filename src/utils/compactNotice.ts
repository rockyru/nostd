import type { AgentEvent } from '../ipc/types';

export const CONTEXT_COMPACT_METHOD = 'nostd/context-compact';

export function isCompactCommand(text: string): boolean {
  const firstToken = text.trim().split(/\s+/, 1)[0];
  return firstToken?.toLowerCase() === '/compact';
}

export function formatCompactTokenCount(count: number): string {
  if (count >= 1_000_000) {
    return `${(count / 1_000_000).toFixed(count % 1_000_000 === 0 ? 0 : 1)}M`;
  }
  if (count >= 1_000) {
    return `${(count / 1_000).toFixed(1)}k`;
  }
  return String(Math.round(count));
}

function positiveFiniteNumber(value: unknown): number | null {
  return typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : null;
}

export function formatCompactNotice(
  payload: Record<string, unknown> | null | undefined,
): string {
  if (typeof payload?.message === 'string' && payload.message.trim()) {
    return payload.message.trim();
  }
  const prefix = payload?.trigger === 'auto' ? 'Context auto-compacted' : 'Conversation compacted';
  const preTokens = positiveFiniteNumber(payload?.preTokens);
  const summaryTokens = positiveFiniteNumber(payload?.summaryTokens);
  if (preTokens !== null && summaryTokens !== null) {
    return `${prefix} · ${formatCompactTokenCount(preTokens)} tokens summarized to ${formatCompactTokenCount(summaryTokens)}`;
  }
  if (preTokens !== null) {
    return `${prefix} · ${formatCompactTokenCount(preTokens)} tokens before compaction`;
  }
  return prefix;
}

export function buildFallbackCompactNotice(
  events: AgentEvent[],
  afterSequence: number,
  upToSequence: number,
): string {
  let preTokens: number | null = null;
  let summaryTokens: number | null = null;
  for (const ev of events) {
    if (ev.sequence <= afterSequence || ev.sequence > upToSequence) continue;
    if (ev.method !== 'acp/usage') continue;
    const payload = ev.payload as Record<string, unknown> | null;
    const usage =
      payload && typeof payload === 'object' && payload.usage && typeof payload.usage === 'object'
        ? (payload.usage as Record<string, unknown>)
        : null;
    if (!usage) continue;
    const input = positiveFiniteNumber(usage.inputTokens);
    const output = positiveFiniteNumber(usage.outputTokens);
    if (input !== null) preTokens = input;
    if (output !== null) summaryTokens = output;
  }
  return formatCompactNotice({
    trigger: 'manual',
    preTokens: preTokens ?? undefined,
    summaryTokens: summaryTokens ?? undefined,
  });
}
