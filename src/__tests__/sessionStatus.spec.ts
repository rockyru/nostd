import { describe, expect, it } from 'vitest';
import { resolveSessionStatus } from '../utils/sessionStatus';

describe('resolveSessionStatus', () => {
  it('keeps running and ready visually distinct', () => {
    const running = resolveSessionStatus({ state: 'running' });
    const ready = resolveSessionStatus({ state: 'ready' });
    expect(running.kind).toBe('running');
    expect(running.detail).toBe('Executing task');
    expect(ready.kind).toBe('ready');
    expect(ready.detail).toBe('Available for input');
    expect(running.kind).not.toBe(ready.kind);
  });

  it('treats an in-flight prompt as running even before the backend reports it', () => {
    expect(resolveSessionStatus({ state: 'ready', promptInFlight: true }).kind).toBe('running');
  });

  it('flags approvals and sign-in as needing attention', () => {
    expect(resolveSessionStatus({ state: 'awaiting-approval' }).label).toBe('Awaiting approval');
    expect(resolveSessionStatus({ state: 'running', hasPendingPermission: true }).kind).toBe(
      'awaiting',
    );
    const auth = resolveSessionStatus({ state: 'auth-required' });
    expect(auth.kind).toBe('awaiting');
    expect(auth.label).toBe('Sign-in required');
  });

  it('shows completed for unseen finished turns and closed sessions, failed for errors', () => {
    expect(resolveSessionStatus({ state: 'ready', finishedUnseen: true }).kind).toBe('completed');
    expect(resolveSessionStatus({ state: 'closed' }).kind).toBe('completed');
    expect(resolveSessionStatus({ state: 'failed', finishedUnseen: true }).kind).toBe('failed');
  });
});
