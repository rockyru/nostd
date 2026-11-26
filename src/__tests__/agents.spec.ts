import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useAgentsStore } from '../stores/agents';
import * as ipcClient from '../ipc/client';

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
    agentGetSession: vi.fn(),
    agentCloseSession: vi.fn(),
    agentSanitizeAttachment: vi.fn(),
    agentBuildDiagnosticPrompt: vi.fn(),
    agentExtractProposedFixes: vi.fn(),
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

  it('clears active session, conversation history, and closes backend sessions on workspace switch', async () => {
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
    vi.mocked(ipcClient.agentCloseSession).mockResolvedValueOnce();

    await store.startAcpSession('claude-terminal');
    store.userPrompts = [
      { id: 'u-1', sessionId: 'sess-ws-1', text: 'wadap', afterSequence: 0 },
    ];
    expect(store.sessions).toHaveLength(1);

    await store.resetForWorkspaceChange();

    expect(ipcClient.agentCloseSession).toHaveBeenCalledWith('sess-ws-1');
    expect(store.sessions).toHaveLength(0);
    expect(store.activeSessionId).toBeNull();
    expect(store.activeDetail).toBeNull();
    expect(store.userPrompts).toHaveLength(0);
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
    );
    expect(ipcClient.agentSendPrompt).toHaveBeenNthCalledWith(
      2,
      'sess-q-1',
      'queued follow-up',
      null,
      null,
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
    expect(ipcClient.agentStartAcpSession).toHaveBeenCalledWith('claude-terminal', 'work-max-1234');
  });
});
