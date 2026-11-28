// Session handling for the web client (synthetic evaluation fixture).

export interface Session {
  userId: string;
  accessToken: string;
  refreshToken: string;
  expiresAt: number;
}

const REFRESH_MARGIN_MS = 60_000;

export function isExpired(session: Session, now = Date.now()): boolean {
  return session.expiresAt - REFRESH_MARGIN_MS <= now;
}

/** Exchanges the refresh token for a new access token before it expires. */
export async function refreshSession(session: Session): Promise<Session> {
  const res = await fetch('/api/auth/refresh', {
    method: 'POST',
    body: JSON.stringify({ refreshToken: session.refreshToken }),
  });
  if (!res.ok) {
    throw new Error('session refresh failed');
  }
  const body = (await res.json()) as { accessToken: string; expiresIn: number };
  return {
    ...session,
    accessToken: body.accessToken,
    expiresAt: Date.now() + body.expiresIn * 1000,
  };
}

export function logout(): void {
  localStorage.removeItem('session');
}
