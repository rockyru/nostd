/**
 * Context and plan-limit usage for Codex sessions, built from the backend's
 * `codex/usage` ({ tokenUsage }) and `codex/rateLimits` ({ rateLimits }) events.
 */

export const CODEX_USAGE_METHOD = 'codex/usage';
export const CODEX_RATE_LIMITS_METHOD = 'codex/rateLimits';

export interface CodexLimitWindow {
  key: 'primary' | 'secondary';
  label: string;
  pct: number;
  resetsAt: number | null;
}

export interface CodexUsage {
  /** Tokens in the context window after the last model call. */
  contextTokens: number;
  contextWindow: number | null;
  contextPct: number | null;
  inputTokens: number;
  cachedInputTokens: number;
  outputTokens: number;
  reasoningTokens: number;
  limits: CodexLimitWindow[];
}

interface EventLike {
  method: string;
  payload: unknown;
}

function rec(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function num(v: unknown): number | null {
  return typeof v === 'number' && Number.isFinite(v) ? v : null;
}

/** "5-hour window", "Weekly window", or "N-minute window" from the window length. */
export function windowLabel(mins: number | null, fallback: string): string {
  if (mins === null || mins <= 0) return fallback;
  if (mins === 10_080) return 'Weekly window';
  if (mins % 1440 === 0) return `${mins / 1440}-day window`;
  if (mins % 60 === 0) return `${mins / 60}-hour window`;
  return `${mins}-minute window`;
}

export function codexUsage(events: EventLike[]): CodexUsage | null {
  let tokenUsage: Record<string, unknown> | null = null;
  const windows: Partial<Record<'primary' | 'secondary', Record<string, unknown>>> = {};
  for (const ev of events) {
    const p = rec(ev.payload);
    if (!p) continue;
    if (ev.method === CODEX_USAGE_METHOD) {
      tokenUsage = rec(p.tokenUsage) ?? tokenUsage;
    } else if (ev.method === CODEX_RATE_LIMITS_METHOD) {
      // Rolling updates are sparse: merge each window instead of replacing.
      const rl = rec(p.rateLimits);
      for (const key of ['primary', 'secondary'] as const) {
        const w = rec(rl?.[key]);
        if (w && num(w.usedPercent) !== null) windows[key] = w;
      }
    }
  }
  if (!tokenUsage && !windows.primary && !windows.secondary) return null;

  const last = rec(tokenUsage?.last) ?? {};
  const contextTokens = num(last.totalTokens) ?? 0;
  const contextWindow = num(tokenUsage?.modelContextWindow);
  const contextPct =
    contextWindow && contextWindow > 0
      ? Math.min(100, Math.round((contextTokens / contextWindow) * 1000) / 10)
      : null;

  const limits: CodexLimitWindow[] = [];
  for (const key of ['primary', 'secondary'] as const) {
    const w = windows[key];
    if (!w) continue;
    limits.push({
      key,
      label: windowLabel(num(w.windowDurationMins), key === 'primary' ? 'Short window' : 'Long window'),
      pct: Math.max(0, Math.min(100, Math.round(num(w.usedPercent) ?? 0))),
      resetsAt: num(w.resetsAt),
    });
  }

  return {
    contextTokens,
    contextWindow,
    contextPct,
    inputTokens: num(last.inputTokens) ?? 0,
    cachedInputTokens: num(last.cachedInputTokens) ?? 0,
    outputTokens: num(last.outputTokens) ?? 0,
    reasoningTokens: num(last.reasoningOutputTokens) ?? 0,
    limits,
  };
}
