/** Formatting helpers for the Remote control settings card (ADR 0004). */

/** `1:05` style minutes and seconds, rounded up. */
export function formatCountdown(ms: number): string {
  const total = Math.max(0, Math.ceil(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${String(s).padStart(2, '0')}`;
}

/** "never", "just now", "5 min ago", "3 h ago", "2 days ago". */
export function formatLastSeen(lastSeenMs: number | null, nowMs: number): string {
  if (lastSeenMs == null) return 'never';
  const sec = Math.max(0, Math.floor((nowMs - lastSeenMs) / 1000));
  if (sec < 60) return 'just now';
  const min = Math.floor(sec / 60);
  if (min < 60) return `${min} min ago`;
  const h = Math.floor(min / 60);
  if (h < 24) return `${h} h ago`;
  const d = Math.floor(h / 24);
  return d === 1 ? '1 day ago' : `${d} days ago`;
}
