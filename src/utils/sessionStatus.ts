import type { AgentSessionState } from '../ipc/types';

/**
 * Visual status for an agent session. Each kind has its own colour so running
 * and idle sessions are never confused (running = lime, ready = grey).
 */
export type SessionStatusKind =
  | 'running'
  | 'ready'
  | 'awaiting'
  | 'completed'
  | 'failed'
  | 'starting';

export interface SessionStatus {
  kind: SessionStatusKind;
  label: string;
  detail: string;
}

export interface SessionStatusInput {
  state: AgentSessionState;
  /** A prompt from this window is in flight for this session. */
  promptInFlight?: boolean;
  /** The session has an unanswered permission request. */
  hasPendingPermission?: boolean;
  /** A turn finished while the user was looking elsewhere. */
  finishedUnseen?: boolean;
}

const STATUS: Record<SessionStatusKind, Omit<SessionStatus, 'kind'>> = {
  running: { label: 'Running', detail: 'Executing task' },
  ready: { label: 'Ready', detail: 'Available for input' },
  awaiting: { label: 'Awaiting approval', detail: 'Requires your attention' },
  completed: { label: 'Completed', detail: 'Task finished' },
  failed: { label: 'Failed', detail: 'Execution error' },
  starting: { label: 'Starting', detail: 'Launching agent' },
};

function make(kind: SessionStatusKind, overrides: Partial<SessionStatus> = {}): SessionStatus {
  return { kind, ...STATUS[kind], ...overrides };
}

export function resolveSessionStatus(input: SessionStatusInput): SessionStatus {
  const { state } = input;
  if (state === 'failed') return make('failed');
  if (state === 'auth-required') {
    return make('awaiting', { label: 'Sign-in required', detail: 'Requires your attention' });
  }
  if (state === 'awaiting-approval' || input.hasPendingPermission) return make('awaiting');
  if (state === 'running' || state === 'canceling' || input.promptInFlight) {
    return state === 'canceling' ? make('running', { label: 'Canceling' }) : make('running');
  }
  if (state === 'starting') return make('starting');
  if (state === 'closed') return make('completed', { detail: 'Session ended' });
  if (input.finishedUnseen) return make('completed');
  return make('ready');
}

/** States that count as "work in progress" for detecting a finished turn. */
export function isBusyState(state: AgentSessionState): boolean {
  return state === 'running' || state === 'awaiting-approval' || state === 'canceling';
}
