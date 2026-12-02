/** HTTP client for the Mac's remote-control server (ADR 0004). */
import type { RemoteEvent, RemotePrompt } from './transcript';

const TOKEN_KEY = 'nostd-remote-token';

export type RemoteSessionState =
  | 'starting'
  | 'auth-required'
  | 'ready'
  | 'running'
  | 'awaiting-approval'
  | 'canceling'
  | 'failed'
  | 'closed';

export interface RemoteDevice {
  id: string;
  name: string;
  scope: 'view' | 'control';
  createdMs: number;
  lastSeenMs: number | null;
}

export interface RemoteSessionSummary {
  id: string;
  provider: string;
  state: RemoteSessionState;
  approvalMode: 'ask' | 'auto';
  agentName: string | null;
  folder: string;
  lastError: string | null;
  pendingApprovals: number;
  lastPrompt: string | null;
}

export interface RemotePendingPermission {
  sessionId: string;
  requestId: unknown;
  toolName: string;
  title: string;
}

export interface RemoteSessionDetail {
  summary: RemoteSessionSummary;
  events: RemoteEvent[];
  truncated: boolean;
  pendingPermissions: RemotePendingPermission[];
  prompts: RemotePrompt[];
}

export class RemoteApiError extends Error {
  constructor(
    readonly status: number,
    message: string,
  ) {
    super(message);
  }
}

export function getToken(): string | null {
  try {
    return localStorage.getItem(TOKEN_KEY);
  } catch {
    return null;
  }
}

export function setToken(token: string | null): void {
  try {
    if (token) localStorage.setItem(TOKEN_KEY, token);
    else localStorage.removeItem(TOKEN_KEY);
  } catch {
    // Private browsing: the session lasts until the page closes.
  }
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
  const headers = new Headers(init.headers);
  const token = getToken();
  if (token) headers.set('Authorization', `Bearer ${token}`);
  let res: Response;
  try {
    res = await fetch(path, { ...init, headers, cache: 'no-store' });
  } catch {
    throw new RemoteApiError(0, 'Cannot reach your Mac. Is it awake and on Tailscale?');
  }
  if (res.status === 204) return undefined as T;
  if (!res.ok) {
    let message = `Request failed (${res.status})`;
    try {
      const body = (await res.json()) as { error?: unknown };
      if (typeof body.error === 'string') message = body.error;
    } catch {
      // Not JSON (e.g. a proxy error page).
    }
    throw new RemoteApiError(res.status, message);
  }
  return (await res.json()) as T;
}

export function pair(code: string, deviceName: string): Promise<{ token: string; device: RemoteDevice }> {
  return request('/api/pair', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ code, deviceName }),
  });
}

export function me(): Promise<RemoteDevice> {
  return request('/api/me');
}

export function listSessions(): Promise<RemoteSessionSummary[]> {
  return request('/api/sessions');
}

export function sessionDetail(
  id: string,
  since?: number,
  promptsAfter?: number,
): Promise<RemoteSessionDetail> {
  const q = new URLSearchParams();
  if (since !== undefined) q.set('since', String(since));
  if (promptsAfter !== undefined) q.set('promptsAfter', String(promptsAfter));
  const qs = q.toString();
  return request(`/api/sessions/${encodeURIComponent(id)}${qs ? `?${qs}` : ''}`);
}

/** Starts a turn in a shared chat (needs a `control` device). */
export function sendPrompt(id: string, text: string): Promise<{ promptId: number }> {
  return request(`/api/sessions/${encodeURIComponent(id)}/prompt`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text }),
  });
}

export function stopTurn(id: string): Promise<void> {
  return request(`/api/sessions/${encodeURIComponent(id)}/stop`, { method: 'POST' });
}

/** Allow once or deny; "always allow" is only offered on the Mac. */
export function answerPermission(id: string, requestId: unknown, decision: 'allow' | 'deny'): Promise<void> {
  return request(`/api/sessions/${encodeURIComponent(id)}/permissions`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ requestId, decision }),
  });
}

/** The chat can take a new message (not mid-turn). */
export function canSend(state: RemoteSessionState): boolean {
  return state === 'ready' || state === 'failed';
}

/** A turn is in progress and can be stopped. */
export function canStop(state: RemoteSessionState): boolean {
  return state === 'running' || state === 'awaiting-approval';
}

/** Reads `#pair=123456` from the pairing QR link. */
export function pairingCodeFromHash(hash: string): string | null {
  const m = /^#pair=(\d{6})$/.exec(hash.trim());
  return m ? m[1] : null;
}

/** Sessions that need the user first, then running ones. */
export function sortSessions(list: RemoteSessionSummary[]): RemoteSessionSummary[] {
  const rank = (s: RemoteSessionSummary) =>
    s.state === 'awaiting-approval' || s.pendingApprovals > 0
      ? 0
      : s.state === 'running' || s.state === 'canceling'
        ? 1
        : s.state === 'failed' || s.state === 'auth-required'
          ? 2
          : 3;
  return [...list].sort((a, b) => rank(a) - rank(b) || a.folder.localeCompare(b.folder));
}

export function stateLabel(state: RemoteSessionState): string {
  switch (state) {
    case 'awaiting-approval':
      return 'Needs approval';
    case 'auth-required':
      return 'Sign-in needed';
    case 'canceling':
      return 'Stopping';
    default:
      return state.charAt(0).toUpperCase() + state.slice(1);
  }
}
