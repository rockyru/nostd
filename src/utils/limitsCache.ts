/**
 * Last plan limits a provider reported, kept per provider account so a new chat
 * can show them before its first reply. Claude Code only reports limits inside
 * a reply, and nostd may not query its private usage endpoint.
 */

const KEY_PREFIX = 'nostd.planLimits.';

export interface CachedLimitWindow {
  key: string;
  label: string;
  pct: number;
  /** Unix seconds; null when the provider did not say. */
  resetsAt: number | null;
}

export interface CachedLimits {
  /** Epoch ms when the provider reported these numbers. */
  at: number;
  windows: CachedLimitWindow[];
}

function storageKey(provider: string, profileId: string): string {
  return `${KEY_PREFIX}${provider}.${profileId}`;
}

export function saveLimits(provider: string, profileId: string, limits: CachedLimits): void {
  try {
    localStorage.setItem(storageKey(provider, profileId), JSON.stringify(limits));
  } catch {
    // Storage full or unavailable: the panel just waits for the next reply.
  }
}

/**
 * Cached limits with windows whose reset time has passed dropped (their usage
 * restarted, so the old percentage would mislead). Null when nothing is left.
 */
export function loadLimits(
  provider: string,
  profileId: string,
  nowMs: number = Date.now(),
): CachedLimits | null {
  let parsed: unknown;
  try {
    parsed = JSON.parse(localStorage.getItem(storageKey(provider, profileId)) ?? 'null');
  } catch {
    return null;
  }
  const rec = parsed as Partial<CachedLimits> | null;
  if (!rec || typeof rec.at !== 'number' || !Array.isArray(rec.windows)) return null;
  const windows = rec.windows.filter(
    (w): w is CachedLimitWindow =>
      Boolean(w) &&
      typeof w.key === 'string' &&
      typeof w.label === 'string' &&
      typeof w.pct === 'number' &&
      (w.resetsAt === null || typeof w.resetsAt === 'number') &&
      (w.resetsAt === null || w.resetsAt * 1000 > nowMs),
  );
  return windows.length > 0 ? { at: rec.at, windows } : null;
}

/** "as of 14:05" today, otherwise "as of Nov 26, 14:05". */
export function asOfLabel(atMs: number, nowMs: number = Date.now()): string {
  const at = new Date(atMs);
  const sameDay = at.toDateString() === new Date(nowMs).toDateString();
  const time = at.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  return sameDay
    ? `as of ${time}`
    : `as of ${at.toLocaleDateString(undefined, { month: 'short', day: 'numeric' })}, ${time}`;
}
