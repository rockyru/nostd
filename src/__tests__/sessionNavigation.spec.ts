import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useAgentsStore } from '../stores/agents';
import * as ipcClient from '../ipc/client';
import type { AgentSessionSummary } from '../ipc/types';

let stateListener: ((s: AgentSessionSummary) => void) | null = null;

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    agentStartAcpSession: vi.fn(),
    agentSendPrompt: vi.fn(),
    agentGetSession: vi.fn(),
    agentSaveConversation: vi.fn(async () => true),
    onAgentPermissionRequest: vi.fn(async () => () => {}),
    onAgentStateChanged: vi.fn(async (cb: (s: AgentSessionSummary) => void) => {
      stateListener = cb;
      return () => {};
    }),
  };
});

function summary(id: string, state: AgentSessionSummary['state'] = 'ready'): AgentSessionSummary {
  return {
    id,
    provider: 'claude-terminal',
    billingMode: 'subscription',
    state,
    remoteSessionId: null,
    authMethods: [],
    agentName: null,
    agentVersion: null,
    lastError: null,
  };
}

describe('session navigation and status tracking', () => {
  beforeEach(() => {
    localStorage.clear();
    setActivePinia(createPinia());
    vi.mocked(ipcClient.agentGetSession).mockImplementation(async (id: string) => ({
      summary: summary(id),
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    }));
  });

  it('pins and unpins sessions and persists the pin list', () => {
    const store = useAgentsStore();
    store.togglePinSession('a');
    expect(store.isSessionPinned('a')).toBe(true);
    expect(JSON.parse(localStorage.getItem('nostd:pinnedSessions:v1') ?? '[]')).toEqual(['a']);

    setActivePinia(createPinia());
    const reloaded = useAgentsStore();
    expect(reloaded.isSessionPinned('a')).toBe(true);
    reloaded.togglePinSession('a');
    expect(reloaded.isSessionPinned('a')).toBe(false);
  });

  it('follows a turn the agent starts by itself in the open chat', async () => {
    vi.useFakeTimers();
    try {
      const store = useAgentsStore();
      await store.initListeners();
      store.sessions = [summary('s1', 'ready')];
      store.openSession('s1');
      vi.mocked(ipcClient.agentGetSession).mockClear();

      // Claude reports back from a background agent: the chat polls for it.
      stateListener?.(summary('s1', 'running'));
      await vi.advanceTimersByTimeAsync(1000);
      expect(vi.mocked(ipcClient.agentGetSession).mock.calls.length).toBeGreaterThanOrEqual(2);
      // The composer stays free: you can send while it works.
      expect(store.loading).toBe(false);

      // The turn ends: polling stops after a final refresh.
      stateListener?.(summary('s1', 'ready'));
      await vi.advanceTimersByTimeAsync(0);
      const calls = vi.mocked(ipcClient.agentGetSession).mock.calls.length;
      await vi.advanceTimersByTimeAsync(2000);
      expect(vi.mocked(ipcClient.agentGetSession).mock.calls.length).toBe(calls);
    } finally {
      vi.useRealTimers();
    }
  });

  it('marks a background session completed when its turn finishes, cleared on open', async () => {
    const store = useAgentsStore();
    await store.initListeners();
    store.sessions = [summary('bg', 'running'), summary('fg', 'ready')];
    store.openSession('fg');

    stateListener?.(summary('bg', 'ready'));
    expect(store.isFinishedUnseen('bg')).toBe(true);

    // A turn finishing in the session being viewed is not "unseen".
    store.sessions = store.sessions.map((s) => (s.id === 'fg' ? summary('fg', 'running') : s));
    stateListener?.(summary('fg', 'ready'));
    expect(store.isFinishedUnseen('fg')).toBe(false);

    store.openSession('bg');
    expect(store.isFinishedUnseen('bg')).toBe(false);
  });

  it('passes the worktree isolation preference when starting sessions', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValue(summary('iso'));
    store.setIsolateNewSessions(true);
    expect(localStorage.getItem('nostd:isolateAgentSessions:v1')).toBe('1');
    await store.startAcpSession('claude-terminal');
    expect(ipcClient.agentStartAcpSession).toHaveBeenLastCalledWith('claude-terminal', null, true, null, null);

    store.setIsolateNewSessions(false);
    await store.startAcpSession('claude-terminal');
    expect(ipcClient.agentStartAcpSession).toHaveBeenLastCalledWith('claude-terminal', null, false, null, null);
  });

  it('starts task sessions inside a given worktree, named and pinned, without isolating again', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValue(summary('pr-review'));
    vi.mocked(ipcClient.agentSendPrompt).mockResolvedValue({
      sessionId: 'pr-review',
      state: 'ready',
      result: null,
    });
    store.setIsolateNewSessions(true);
    await store.startTaskSession('claude-terminal', 'Review PR #7', 'review it', {
      workdir: '/repo-wt-nostd-pr-7',
    });
    expect(ipcClient.agentStartAcpSession).toHaveBeenLastCalledWith(
      'claude-terminal',
      null,
      false,
      '/repo-wt-nostd-pr-7',
      null,
    );
    expect(store.getSessionTitle('pr-review')).toBe('Review PR #7');
    expect(store.isSessionPinned('pr-review')).toBe(true);
    await vi.waitFor(() => expect(ipcClient.agentSendPrompt).toHaveBeenCalled());
    expect(vi.mocked(ipcClient.agentSendPrompt).mock.calls[0][1]).toBe('review it');
  });

  it('provider picker starts a new chat instead of jumping to another session', () => {
    const store = useAgentsStore();
    store.sessions = [summary('claude-1'), { ...summary('agy-1'), provider: 'antigravity' }];
    store.openSession('claude-1');
    store.selectChatProvider('antigravity');
    expect(store.activeSessionId).toBeNull();
    expect(store.preferredProvider).toBe('antigravity');
  });
});
