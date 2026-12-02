import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useAgentsStore } from '../stores/agents';
import { useWorkspaceStore } from '../stores/workspace';
import * as ipcClient from '../ipc/client';
import type { GitStatusSummary } from '../ipc/types';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    agentListProviders: vi.fn(),
    agentListProfiles: vi.fn(async () => []),
    agentCreateProfile: vi.fn(),
    agentDeleteProfile: vi.fn(),
    agentStartAcpSession: vi.fn(),
    agentSendPrompt: vi.fn(),
    agentRespondPermission: vi.fn(),
    agentCancelPrompt: vi.fn(),
    agentSetApprovalMode: vi.fn(),
    agentSetRemoteShared: vi.fn(),
    agentGetSession: vi.fn(),
    agentCloseSession: vi.fn(),
    agentSanitizeAttachment: vi.fn(),
    agentBuildDiagnosticPrompt: vi.fn(),
    agentExtractProposedFixes: vi.fn(),
    agentSaveConversation: vi.fn(),
    agentListConversations: vi.fn(),
    agentDeleteConversation: vi.fn(),
    agentResumeConversation: vi.fn(),
    onAgentPermissionRequest: vi.fn(async () => () => {}),
    onAgentStateChanged: vi.fn(async () => () => {}),
  };
});

describe('agents store', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.resetAllMocks();
  });

  it('refuses to launch disabled providers and supports interactive PTY for enabled ones', async () => {
    vi.mocked(ipcClient.agentListProviders).mockResolvedValueOnce([
      {
        provider: 'antigravity',
        displayName: 'Google Antigravity (ACP v1)',
        transport: 'acp-v1',
        billingMode: 'subscription',
        installed: true,
        enabled: true,
        binaryPath: '/Users/test/.local/bin/agy',
        disabledReason: null,
        complianceNote: 'ACP v1',
      },
      {
        provider: 'claude-terminal',
        displayName: 'Anthropic Claude Code (Interactive PTY)',
        transport: 'interactive-pty',
        billingMode: 'subscription',
        installed: false,
        enabled: false,
        binaryPath: null,
        disabledReason: '`claude` CLI not installed in allowlisted paths; explicitly disabled',
        complianceNote: 'PTY only',
      },
      {
        provider: 'codex',
        displayName: 'OpenAI Codex CLI (Interactive PTY)',
        transport: 'interactive-pty',
        billingMode: 'subscription',
        installed: true,
        enabled: true,
        binaryPath: '/opt/homebrew/bin/codex',
        disabledReason: null,
        complianceNote: 'PTY first',
      },
    ]);

    const store = useAgentsStore();
    await store.refreshProviders();

    expect(store.launchInteractivePtyProvider('claude-terminal')).toBe(false);
    expect(store.error).toContain('explicitly disabled');

    expect(store.launchInteractivePtyProvider('codex')).toBe(true);
    expect(store.pendingProviderTerminal?.provider).toBe('codex');
  });

  it('starts new sessions in the chosen workspace repository, but never overrides an explicit workdir', async () => {
    const store = useAgentsStore();
    const summary = {
      id: 'sess-r',
      provider: 'antigravity' as const,
      billingMode: 'subscription' as const,
      state: 'ready' as const,
      remoteSessionId: 'remote-r',
      authMethods: [],
      agentName: null,
      agentVersion: null,
      lastError: null,
    };
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValue(summary);

    store.setNewSessionRepoId('w-api');
    await store.startAcpSession('antigravity');
    expect(vi.mocked(ipcClient.agentStartAcpSession).mock.calls.at(-1)?.slice(2)).toEqual([
      store.isolateNewSessions,
      null,
      'w-api',
    ]);

    // A reviewer reusing a session's workdir stays in that directory.
    await store.startAcpSession('antigravity', { workdir: '/src/pulse-web' });
    expect(vi.mocked(ipcClient.agentStartAcpSession).mock.calls.at(-1)?.slice(2)).toEqual([
      false,
      '/src/pulse-web',
      null,
    ]);

    store.setNewSessionRepoId(null);
    await store.startAcpSession('antigravity');
    expect(vi.mocked(ipcClient.agentStartAcpSession).mock.calls.at(-1)?.[4]).toBeNull();
  });

  it('skips the isolated worktree with a notice when the target folder is not a Git repository', async () => {
    const store = useAgentsStore();
    const workspace = useWorkspaceStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValue({
      id: 'sess-g',
      provider: 'antigravity',
      billingMode: 'subscription',
      state: 'ready',
      remoteSessionId: 'remote-g',
      authMethods: [],
      agentName: null,
      agentVersion: null,
      lastError: null,
    });
    store.setIsolateNewSessions(true);

    // Focused folder is not a Git repository: run in place, explain why.
    workspace.gitSummary = { isRepo: false } as GitStatusSummary;
    await store.startAcpSession('antigravity');
    expect(vi.mocked(ipcClient.agentStartAcpSession).mock.calls.at(-1)?.[2]).toBe(false);
    expect(store.notice).toContain("isn't a Git repository");

    // A Git repository chosen in "Run in" still gets its worktree.
    workspace.repoStatuses = { 'w-api': { isRepo: true } as GitStatusSummary };
    store.setNewSessionRepoId('w-api');
    await store.startAcpSession('antigravity');
    expect(vi.mocked(ipcClient.agentStartAcpSession).mock.calls.at(-1)?.[2]).toBe(true);
    expect(store.notice).toBeNull();

    // Unknown status (not loaded yet) never blocks isolation.
    store.setNewSessionRepoId('w-unknown');
    await store.startAcpSession('antigravity');
    expect(vi.mocked(ipcClient.agentStartAcpSession).mock.calls.at(-1)?.[2]).toBe(true);

    // The toggle is persisted; restore the default for later tests.
    store.setIsolateNewSessions(false);
  });

  it('starts ACP session, tracks pending approvals, and delivers explicit allow/deny', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce({
      id: 'sess-1',
      provider: 'antigravity',
      billingMode: 'subscription',
      state: 'ready',
      remoteSessionId: 'remote-1',
      authMethods: ['oauth-personal'],
      agentName: 'Antigravity ACP Server',
      agentVersion: '1.5.17',
      lastError: null,
    });
    vi.mocked(ipcClient.agentGetSession).mockResolvedValueOnce({
      summary: {
        id: 'sess-1',
        provider: 'antigravity',
        billingMode: 'subscription',
        state: 'awaiting-approval',
        remoteSessionId: 'remote-1',
        authMethods: ['oauth-personal'],
        agentName: 'Antigravity ACP Server',
        agentVersion: '1.5.17',
        lastError: null,
      },
      events: [{ sequence: 1, method: 'session/update', payload: { text: 'thinking' } }],
      pendingPermissions: [
        {
          sessionId: 'sess-1',
          requestId: 99,
          toolName: 'fs/write',
          title: 'Write README.md',
        },
      ],
      stderrPreview: '',
    });

    const summary = await store.startAcpSession('antigravity');
    expect(summary?.id).toBe('sess-1');
    expect(store.pendingPermissions).toHaveLength(1);

    vi.mocked(ipcClient.agentRespondPermission).mockResolvedValueOnce(undefined);
    vi.mocked(ipcClient.agentGetSession).mockResolvedValueOnce({
      summary: {
        id: 'sess-1',
        provider: 'antigravity',
        billingMode: 'subscription',
        state: 'ready',
        remoteSessionId: 'remote-1',
        authMethods: ['oauth-personal'],
        agentName: 'Antigravity ACP Server',
        agentVersion: '1.5.17',
        lastError: null,
      },
      events: [{ sequence: 1, method: 'session/update', payload: { text: 'thinking' } }],
      pendingPermissions: [],
      stderrPreview: '',
    });

    await store.respondPermission('sess-1', 99, 'deny');
    expect(ipcClient.agentRespondPermission).toHaveBeenCalledWith('sess-1', 99, 'deny');
    expect(store.pendingPermissions).toHaveLength(0);
  });

  it('sanitizes diagnostic attachments, builds prompt, and extracts reviewed fixes', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentSanitizeAttachment).mockResolvedValueOnce({
      id: 'att-1',
      label: 'nginx-err',
      sourceKind: 'infra_logs',
      sanitizedContent: 'Authorization: Bearer [REDACTED]',
      byteLen: 32,
      redactedCount: 1,
      truncated: false,
      omittedLines: 0,
    });

    const att = await store.attachDiagnosticLog(
      'nginx-err',
      'infra_logs',
      'Authorization: Bearer secret-123',
    );
    expect(att?.redactedCount).toBe(1);
    expect(store.attachments).toHaveLength(1);

    vi.mocked(ipcClient.agentExtractProposedFixes).mockResolvedValueOnce({
      patches: [
        {
          id: 'p-1',
          title: 'nginx.conf',
          unifiedDiff: '--- a/nginx.conf\n+++ b/nginx.conf',
          targetFileHint: 'nginx.conf',
        },
      ],
      commands: [
        {
          id: 'c-1',
          command: 'sudo systemctl reload nginx',
          privileged: true,
          requiresReview: true,
        },
      ],
    });

    const plan = await store.extractProposedFixes('```diff\n...\n```');
    expect(plan?.patches).toHaveLength(1);
    expect(plan?.commands[0]?.privileged).toBe(true);
    expect(plan?.commands[0]?.requiresReview).toBe(true);
  });

  it('prepares a diagnostic preview without starting a session or sending anything', async () => {
    const store = useAgentsStore();
    const att = {
      id: 'att-ci',
      label: 'Diagnose CI: build',
      sourceKind: 'job_logs' as const,
      sanitizedContent: '##[error]boom',
      byteLen: 13,
      redactedCount: 0,
      truncated: true,
      omittedLines: 120,
    };
    vi.mocked(ipcClient.agentSanitizeAttachment).mockResolvedValueOnce(att);

    const prepared = await store.prepareDiagnosticAttachment(att.label, 'job_logs', 'raw log');
    expect(prepared).toEqual(att);
    expect(store.attachments).toHaveLength(0);
    expect(ipcClient.agentStartAcpSession).not.toHaveBeenCalled();
    expect(ipcClient.agentBuildDiagnosticPrompt).not.toHaveBeenCalled();

    vi.mocked(ipcClient.agentBuildDiagnosticPrompt).mockRejectedValueOnce(
      new Error('Diagnostic prompt question cannot be empty'),
    );
    const summary = await store.startDiagnosisSession('codex', att.label, att, ' ');
    expect(summary).toBeNull();
    expect(ipcClient.agentStartAcpSession).not.toHaveBeenCalled();
    expect(store.error).toBeTruthy();
  });

  it('keeps running sessions, transcripts and the open session on workspace switch', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce({
      id: 'sess-ws-1',
      provider: 'claude-terminal',
      billingMode: 'subscription',
      state: 'ready',
      remoteSessionId: 'remote-ws-1',
      authMethods: ['claude-cli'],
      agentName: 'Claude Code',
      agentVersion: null,
      lastError: null,
    });
    vi.mocked(ipcClient.agentGetSession).mockResolvedValueOnce({
      summary: {
        id: 'sess-ws-1',
        provider: 'claude-terminal',
        billingMode: 'subscription',
        state: 'ready',
        remoteSessionId: 'remote-ws-1',
        authMethods: ['claude-cli'],
        agentName: 'Claude Code',
        agentVersion: null,
        lastError: null,
      },
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });
    await store.startAcpSession('claude-terminal');
    store.userPrompts = [
      { id: 'u-1', sessionId: 'sess-ws-1', text: 'wadap', attachments: [], afterSequence: 0 },
    ];
    expect(store.sessions).toHaveLength(1);
    const activeBefore = store.activeSessionId;

    store.onWorkspaceFocusChange();

    expect(ipcClient.agentCloseSession).not.toHaveBeenCalled();
    expect(store.sessions.map((s) => s.id)).toEqual(['sess-ws-1']);
    expect(store.activeSessionId).toBe(activeBefore);
    expect(store.userPrompts).toHaveLength(1);
    expect(store.savedConversations).toHaveLength(0);
  });

  it('stops a running reply in place and keeps queued messages waiting', async () => {
    const store = useAgentsStore();
    const summary = {
      id: 'sess-stop',
      provider: 'codex' as const,
      billingMode: 'subscription' as const,
      state: 'ready' as const,
      remoteSessionId: 'thr-1',
      authMethods: ['chatgpt'],
      agentName: 'Codex',
      agentVersion: null,
      lastError: null,
    };
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce(summary);
    vi.mocked(ipcClient.agentGetSession).mockResolvedValue({
      summary,
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });
    await store.startAcpSession('codex');

    let finishTurn!: () => void;
    const turn = new Promise<void>((resolve) => {
      finishTurn = resolve;
    });
    vi.mocked(ipcClient.agentSendPrompt).mockImplementationOnce(async () => {
      await turn;
      return { sessionId: 'sess-stop', state: 'ready', result: { stopReason: 'cancelled' } };
    });
    vi.mocked(ipcClient.agentCancelPrompt).mockImplementationOnce(async () => {
      finishTurn();
      return { ...summary, state: 'canceling' as const };
    });

    const running = store.sendPrompt('long task');
    await store.sendPrompt('follow-up');
    expect(store.queuedPrompts).toHaveLength(1);

    await store.stopPrompt('sess-stop');
    expect(ipcClient.agentCancelPrompt).toHaveBeenCalledWith('sess-stop');
    await running;

    expect(store.loading).toBe(false);
    expect(store.stoppingSessionIds).toEqual([]);
    // Not closed or restarted, and the queued follow-up did not start.
    expect(ipcClient.agentCloseSession).not.toHaveBeenCalled();
    expect(ipcClient.agentSendPrompt).toHaveBeenCalledTimes(1);
    expect(store.queuedPrompts.map((q) => q.text)).toEqual(['follow-up']);
  });

  it('shows a turn as running only on its own session, and clears it when the turn ends', async () => {
    const store = useAgentsStore();
    const summary = (id: string) => ({
      id,
      provider: 'claude-terminal' as const,
      billingMode: 'subscription' as const,
      state: 'ready' as const,
      remoteSessionId: `remote-${id}`,
      authMethods: ['claude-cli'],
      agentName: 'Claude Code',
      agentVersion: null,
      lastError: null,
    });
    vi.mocked(ipcClient.agentStartAcpSession)
      .mockResolvedValueOnce(summary('sess-a'))
      .mockResolvedValueOnce(summary('sess-b'));
    vi.mocked(ipcClient.agentGetSession).mockImplementation(async (id: string) => ({
      summary: summary(id),
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    }));

    await store.startAcpSession('claude-terminal');
    await store.startAcpSession('claude-terminal', { focus: false });
    store.openSession('sess-a');
    expect(store.loading).toBe(false);

    let finishTurn!: () => void;
    const turn = new Promise<void>((resolve) => {
      finishTurn = resolve;
    });
    vi.mocked(ipcClient.agentSendPrompt).mockImplementationOnce(async () => {
      await turn;
      return { sessionId: 'sess-a', state: 'ready', result: { stopReason: 'end_turn' } };
    });
    const sending = store.sendPrompt('long task');
    expect(store.loading).toBe(true);
    expect(store.isTurnRunning('sess-a')).toBe(true);

    // Viewing another session must not show A's turn as running.
    store.openSession('sess-b');
    expect(store.loading).toBe(false);
    expect(store.isTurnRunning('sess-b')).toBe(false);

    store.openSession('sess-a');
    expect(store.loading).toBe(true);
    finishTurn();
    await sending;
    expect(store.loading).toBe(false);
    expect(store.isTurnRunning('sess-a')).toBe(false);
  });

  it('drains a session queue in the background while another session is open', async () => {
    const store = useAgentsStore();
    const summary = (id: string) => ({
      id,
      provider: 'claude-terminal' as const,
      billingMode: 'subscription' as const,
      state: 'ready' as const,
      remoteSessionId: `remote-${id}`,
      authMethods: ['claude-cli'],
      agentName: 'Claude Code',
      agentVersion: null,
      lastError: null,
    });
    vi.mocked(ipcClient.agentStartAcpSession)
      .mockResolvedValueOnce(summary('sess-a'))
      .mockResolvedValueOnce(summary('sess-b'));
    vi.mocked(ipcClient.agentGetSession).mockImplementation(async (id: string) => ({
      summary: summary(id),
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    }));
    await store.startAcpSession('claude-terminal');
    await store.startAcpSession('claude-terminal', { focus: false });
    store.openSession('sess-a');

    let finishFirst!: () => void;
    const first = new Promise<void>((resolve) => {
      finishFirst = resolve;
    });
    vi.mocked(ipcClient.agentSendPrompt)
      .mockImplementationOnce(async () => {
        await first;
        return { sessionId: 'sess-a', state: 'ready', result: { stopReason: 'end_turn' } };
      })
      .mockResolvedValueOnce({
        sessionId: 'sess-a',
        state: 'ready',
        result: { stopReason: 'end_turn' },
      });

    const sending = store.sendPrompt('first');
    await store.sendPrompt('follow-up');
    expect(store.queuedPrompts.map((q) => q.text)).toEqual(['follow-up']);

    // Move to another session before A's turn ends; A's queue still drains.
    store.openSession('sess-b');
    finishFirst();
    await sending;

    expect(store.queuedPrompts).toHaveLength(0);
    expect(ipcClient.agentSendPrompt).toHaveBeenNthCalledWith(2, 'sess-a', 'follow-up', null, null, []);
    expect(store.isTurnRunning('sess-a')).toBe(false);
    expect(store.activeSessionId).toBe('sess-b');
    expect(store.userPrompts.filter((p) => p.sessionId === 'sess-a').map((p) => p.text)).toEqual([
      'first',
      'follow-up',
    ]);
  });

  it('queues follow-up prompts while a turn is processing and drains them in order', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce({
      id: 'sess-q-1',
      provider: 'claude-terminal',
      billingMode: 'subscription',
      state: 'ready',
      remoteSessionId: 'remote-q-1',
      authMethods: ['claude-cli'],
      agentName: 'Claude Code',
      agentVersion: null,
      lastError: null,
    });
    vi.mocked(ipcClient.agentGetSession).mockResolvedValue({
      summary: {
        id: 'sess-q-1',
        provider: 'claude-terminal',
        billingMode: 'subscription',
        state: 'ready',
        remoteSessionId: 'remote-q-1',
        authMethods: ['claude-cli'],
        agentName: 'Claude Code',
        agentVersion: null,
        lastError: null,
      },
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });

    await store.startAcpSession('claude-terminal');

    let resolveFirst!: () => void;
    const firstTurn = new Promise<void>((resolve) => {
      resolveFirst = resolve;
    });

    vi.mocked(ipcClient.agentSendPrompt)
      .mockImplementationOnce(async () => {
        await firstTurn;
        return { sessionId: 'sess-q-1', state: 'ready', result: { stopReason: 'end_turn' } };
      })
      .mockResolvedValueOnce({
        sessionId: 'sess-q-1',
        state: 'ready',
        result: { stopReason: 'end_turn' },
      });

    const firstSend = store.sendPrompt('first message');
    expect(store.loading).toBe(true);

    await store.sendPrompt('queued follow-up');
    expect(store.queuedPrompts).toHaveLength(1);
    expect(store.queuedPrompts[0]?.text).toBe('queued follow-up');

    resolveFirst();
    await firstSend;

    expect(store.loading).toBe(false);
    expect(store.queuedPrompts).toHaveLength(0);
    expect(ipcClient.agentSendPrompt).toHaveBeenNthCalledWith(
      1,
      'sess-q-1',
      'first message',
      null,
      null,
      [],
    );
    expect(ipcClient.agentSendPrompt).toHaveBeenNthCalledWith(
      2,
      'sess-q-1',
      'queued follow-up',
      null,
      null,
      [],
    );
  });

  it('creates, switches, and passes per-provider subscription profileId on session start', async () => {
    const store = useAgentsStore();
    store.providers = [
      {
        provider: 'claude-terminal',
        displayName: 'Claude Code',
        transport: 'interactive-pty',
        billingMode: 'subscription',
        installed: true,
        enabled: true,
        binaryPath: '/Users/test/.local/bin/claude',
        disabledReason: null,
        complianceNote: 'CLI',
      },
    ];

    vi.mocked(ipcClient.agentCreateProfile).mockResolvedValueOnce({
      id: 'work-max-1234',
      provider: 'claude-terminal',
      label: 'Work Max',
      configDir: '/tmp/profiles/claude-terminal/work-max-1234',
      isDefault: false,
    });
    vi.mocked(ipcClient.agentListProfiles).mockResolvedValueOnce([
      {
        id: 'default',
        provider: 'claude-terminal',
        label: 'Default',
        configDir: null,
        isDefault: true,
      },
      {
        id: 'work-max-1234',
        provider: 'claude-terminal',
        label: 'Work Max',
        configDir: '/tmp/profiles/claude-terminal/work-max-1234',
        isDefault: false,
      },
    ]);

    const created = await store.createProfile('claude-terminal', 'Work Max', true);
    expect(created?.id).toBe('work-max-1234');
    expect(store.getActiveProfileId('claude-terminal')).toBe('work-max-1234');
    expect(store.pendingProviderTerminal?.profileId).toBe('work-max-1234');

    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce({
      id: 'sess-prof-1',
      provider: 'claude-terminal',
      billingMode: 'subscription',
      state: 'ready',
      remoteSessionId: 'r-prof-1',
      authMethods: ['claude-cli'],
      agentName: 'Claude Code',
      agentVersion: null,
      lastError: null,
    });
    vi.mocked(ipcClient.agentGetSession).mockResolvedValueOnce({
      summary: {
        id: 'sess-prof-1',
        provider: 'claude-terminal',
        billingMode: 'subscription',
        state: 'ready',
        remoteSessionId: 'r-prof-1',
        authMethods: ['claude-cli'],
        agentName: 'Claude Code',
        agentVersion: null,
        lastError: null,
      },
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });

    await store.startAcpSession('claude-terminal');
    expect(ipcClient.agentStartAcpSession).toHaveBeenCalledWith('claude-terminal', 'work-max-1234', false, null, null);
  });

  it('switches approval mode between ask and auto and clears pending approvals on auto', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce({
      id: 'sess-mode-1',
      provider: 'antigravity',
      billingMode: 'subscription',
      approvalMode: 'ask',
      state: 'awaiting-approval',
      remoteSessionId: 'r-mode-1',
      authMethods: ['oauth-personal'],
      agentName: 'Antigravity ACP Server',
      agentVersion: '1.5.17',
      lastError: null,
    });
    vi.mocked(ipcClient.agentGetSession).mockResolvedValueOnce({
      summary: {
        id: 'sess-mode-1',
        provider: 'antigravity',
        billingMode: 'subscription',
        approvalMode: 'ask',
        state: 'awaiting-approval',
        remoteSessionId: 'r-mode-1',
        authMethods: ['oauth-personal'],
        agentName: 'Antigravity ACP Server',
        agentVersion: '1.5.17',
        lastError: null,
      },
      events: [],
      pendingPermissions: [
        {
          sessionId: 'sess-mode-1',
          requestId: 7,
          toolName: 'edit_file',
          title: 'Edit AgentDashboard.vue',
        },
      ],
      stderrPreview: '',
    });

    await store.startAcpSession('antigravity');
    expect(store.approvalMode).toBe('ask');
    expect(store.pendingPermissions).toHaveLength(1);

    vi.mocked(ipcClient.agentSetApprovalMode).mockResolvedValueOnce({
      id: 'sess-mode-1',
      provider: 'antigravity',
      billingMode: 'subscription',
      approvalMode: 'auto',
      state: 'running',
      remoteSessionId: 'r-mode-1',
      authMethods: ['oauth-personal'],
      agentName: 'Antigravity ACP Server',
      agentVersion: '1.5.17',
      lastError: null,
    });
    vi.mocked(ipcClient.agentGetSession).mockResolvedValueOnce({
      summary: {
        id: 'sess-mode-1',
        provider: 'antigravity',
        billingMode: 'subscription',
        approvalMode: 'auto',
        state: 'running',
        remoteSessionId: 'r-mode-1',
        authMethods: ['oauth-personal'],
        agentName: 'Antigravity ACP Server',
        agentVersion: '1.5.17',
        lastError: null,
      },
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });

    await store.setApprovalMode('auto');
    expect(ipcClient.agentSetApprovalMode).toHaveBeenCalledWith('sess-mode-1', 'auto');
    expect(store.approvalMode).toBe('auto');
    expect(store.activeSession?.approvalMode).toBe('auto');
    expect(store.pendingPermissions).toHaveLength(0);
  });

  it('shows prompts sent from a phone and clears approvals it answered', () => {
    const store = useAgentsStore();
    const ev = { sessionId: 's1', promptId: 4, afterSequence: 12, text: 'run tests', deviceName: 'iPhone' };
    store.addRemotePrompt(ev);
    store.addRemotePrompt(ev);
    expect(store.userPrompts).toEqual([
      { id: 'remote-s1-4', sessionId: 's1', text: 'run tests', attachments: [], afterSequence: 12 },
    ]);
    expect(store.lastRemoteAction?.text).toBe('Sent from iPhone');

    store.pendingPermissions = [
      { sessionId: 's1', requestId: 7, toolName: 'shell.exec', title: 'ls' },
      { sessionId: 's1', requestId: 8, toolName: 'shell.exec', title: 'pwd' },
      { sessionId: 's2', requestId: 7, toolName: 'shell.exec', title: 'ls' },
    ];
    store.clearRemoteAnswer({ sessionId: 's1', requestId: 7, allowed: false, deviceName: 'iPhone' });
    expect(store.pendingPermissions.map((p) => `${p.sessionId}:${String(p.requestId)}`)).toEqual([
      's1:8',
      's2:7',
    ]);
    expect(store.lastRemoteAction?.text).toBe('Denied from iPhone');
  });

  it('shares a chat with paired phones only when asked and reports failures', async () => {
    const store = useAgentsStore();
    const base = {
      id: 'sess-share',
      provider: 'codex' as const,
      billingMode: 'subscription' as const,
      approvalMode: 'ask' as const,
      state: 'ready' as const,
      remoteSessionId: 'r',
      authMethods: [],
      agentName: null,
      agentVersion: null,
      lastError: null,
      remoteShared: false,
    };
    store.sessions = [base];
    vi.mocked(ipcClient.agentSetRemoteShared).mockResolvedValueOnce({ ...base, remoteShared: true });
    expect(await store.setRemoteShared('sess-share', true)).toBe(true);
    expect(ipcClient.agentSetRemoteShared).toHaveBeenCalledWith('sess-share', true);
    expect(store.sessions[0].remoteShared).toBe(true);

    vi.mocked(ipcClient.agentSetRemoteShared).mockRejectedValueOnce({ code: 'NOT_FOUND', message: 'gone' });
    expect(await store.setRemoteShared('sess-share', false)).toBe(false);
    expect(store.sessions[0].remoteShared).toBe(true);
    expect(store.error).toContain('gone');
  });

  const claudeSummary = (id: string) => ({
    id,
    provider: 'claude-terminal' as const,
    billingMode: 'subscription' as const,
    state: 'ready' as const,
    remoteSessionId: '00000000-0000-4000-8000-000000000001',
    authMethods: ['claude-cli'],
    agentName: 'Claude Code',
    agentVersion: null,
    lastError: null,
  });

  it('saves the conversation after each turn for resume after restart', async () => {
    localStorage.clear(); // earlier tests persist an active profile
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce(claudeSummary('sess-p'));
    vi.mocked(ipcClient.agentGetSession).mockResolvedValue({
      summary: claudeSummary('sess-p'),
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });
    vi.mocked(ipcClient.agentSendPrompt).mockResolvedValue({
      sessionId: 'sess-p',
      state: 'ready',
      result: {},
    });
    vi.mocked(ipcClient.agentSaveConversation).mockResolvedValue(true);
    vi.mocked(ipcClient.agentListConversations).mockResolvedValue([]);

    await store.startAcpSession('claude-terminal');
    await store.sendPrompt('  Fix the   login bug ');
    await vi.waitFor(() => expect(ipcClient.agentSaveConversation).toHaveBeenCalled());

    const [sid, profileId, title, prompts] = vi.mocked(ipcClient.agentSaveConversation).mock
      .calls[0];
    expect(sid).toBe('sess-p');
    expect(profileId).toBeNull();
    expect(title).toBe('Fix the login bug');
    expect(prompts).toEqual([
      expect.objectContaining({ text: 'Fix the   login bug', afterSequence: 0, attachments: [] }),
    ]);
  });

  it('restores the most recent saved conversation with its prompts', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentListConversations).mockResolvedValue([
      {
        id: 'sess-old',
        provider: 'claude-terminal',
        profileId: 'work',
        title: 'Earlier chat',
        createdAtMs: 1,
        updatedAtMs: 2,
      },
    ]);
    vi.mocked(ipcClient.agentResumeConversation).mockResolvedValueOnce({
      summary: claudeSummary('sess-old'),
      conversation: {
        id: 'sess-old',
        provider: 'claude-terminal',
        profileId: 'work',
        title: 'Earlier chat',
        createdAtMs: 1,
        updatedAtMs: 2,
      },
      prompts: [
        { id: 'p1', text: 'hello', attachments: [], afterSequence: 0 },
        { bogus: true },
      ],
    });
    vi.mocked(ipcClient.agentGetSession).mockResolvedValue({
      summary: claudeSummary('sess-old'),
      events: [{ sequence: 1, method: 'claude/usage', payload: {} }],
      pendingPermissions: [],
      stderrPreview: '',
    });

    await store.restoreLastConversation();

    expect(ipcClient.agentResumeConversation).toHaveBeenCalledWith('sess-old');
    expect(store.activeSessionId).toBe('sess-old');
    expect(store.showDashboard).toBe(false);
    expect(store.userPrompts).toEqual([
      { id: 'p1', sessionId: 'sess-old', text: 'hello', attachments: [], afterSequence: 0 },
    ]);
    expect(store.activeDetail?.events).toHaveLength(1);
  });

  it('does not auto-restore when a session is already open', async () => {
    const store = useAgentsStore();
    vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce(claudeSummary('live'));
    vi.mocked(ipcClient.agentGetSession).mockResolvedValue({
      summary: claudeSummary('live'),
      events: [],
      pendingPermissions: [],
      stderrPreview: '',
    });
    vi.mocked(ipcClient.agentListConversations).mockResolvedValue([
      {
        id: 'sess-old',
        provider: 'claude-terminal',
        profileId: null,
        title: 't',
        createdAtMs: 1,
        updatedAtMs: 2,
      },
    ]);
    await store.startAcpSession('claude-terminal');
    await store.restoreLastConversation();
    expect(ipcClient.agentResumeConversation).not.toHaveBeenCalled();
    expect(store.savedConversations).toHaveLength(1);
  });

  it('captures post-turn events even when a background poll is in flight and discards stale poll results', async () => {
    vi.useFakeTimers();
    try {
      const store = useAgentsStore();
      const summary = claudeSummary('sess-race');
      vi.mocked(ipcClient.agentStartAcpSession).mockResolvedValueOnce(summary);
      vi.mocked(ipcClient.agentGetSession).mockResolvedValueOnce({
        summary,
        events: [{ sequence: 1, method: 'claude/usage', payload: { kind: 'init' } }],
        pendingPermissions: [],
        stderrPreview: '',
      });
      await store.startAcpSession('claude-terminal');

      let resolvePrompt!: () => void;
      vi.mocked(ipcClient.agentSendPrompt).mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            resolvePrompt = () =>
              resolve({ sessionId: 'sess-race', state: 'ready', result: { stopReason: 'end_turn' } });
          }),
      );

      let resolveStalePoll!: (detail: Awaited<ReturnType<typeof ipcClient.agentGetSession>>) => void;
      vi.mocked(ipcClient.agentGetSession)
        // Background 800ms poll starts and hangs until after turn completes
        .mockImplementationOnce(
          () =>
            new Promise((resolve) => {
              resolveStalePoll = resolve;
            }),
        )
        // Post-turn refresh completes immediately with the final compact marker
        .mockResolvedValueOnce({
          summary,
          events: [
            { sequence: 1, method: 'claude/usage', payload: { kind: 'init' } },
            {
              sequence: 2,
              method: 'nostd/context-compact',
              payload: { message: 'Conversation compacted' },
            },
          ],
          pendingPermissions: [],
          stderrPreview: '',
        });
      vi.mocked(ipcClient.agentSaveConversation).mockResolvedValue(true);
      vi.mocked(ipcClient.agentListConversations).mockResolvedValue([]);

      const sendPromise = store.sendPrompt('/compact');
      await vi.advanceTimersByTimeAsync(850);
      expect(ipcClient.agentGetSession).toHaveBeenCalledTimes(2);

      // Prompt finishes while the 800ms poll is still pending
      resolvePrompt();
      await sendPromise;

      expect(store.activeDetail?.events.map((e) => e.method)).toEqual([
        'claude/usage',
        'nostd/context-compact',
      ]);

      // When the older in-flight poll finally resolves, it must not overwrite the newer detail
      resolveStalePoll({
        summary,
        events: [{ sequence: 1, method: 'claude/usage', payload: { kind: 'init' } }],
        pendingPermissions: [],
        stderrPreview: '',
      });
      await Promise.resolve();
      await Promise.resolve();

      expect(store.activeDetail?.events.map((e) => e.method)).toEqual([
        'claude/usage',
        'nostd/context-compact',
      ]);
    } finally {
      vi.useRealTimers();
    }
  });
});
