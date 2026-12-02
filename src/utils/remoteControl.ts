/** Formatting helpers for the Remote control settings card (ADR 0004). */
import type { RemoteAuditEntry } from '../ipc/types';

/** One line for an audit row, e.g. `Sent "run the tests"` or `Allowed shell.exec: …`. */
export function formatRemoteAction(a: Pick<RemoteAuditEntry, 'action' | 'detail'>): string {
  switch (a.action) {
    case 'prompt':
      return a.detail ? `Sent “${a.detail}”` : 'Sent a message';
    case 'stop':
      return 'Stopped a turn';
    case 'allow':
      return a.detail ? `Allowed ${a.detail}` : 'Allowed a tool call';
    case 'deny':
      return a.detail ? `Denied ${a.detail}` : 'Denied a tool call';
  }
}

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
