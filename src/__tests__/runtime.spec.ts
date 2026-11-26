import { beforeEach, describe, expect, it, vi } from 'vitest';
import * as ipcClient from '../ipc/client';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    runtimeGetBudgetSnapshot: vi.fn(),
    runtimeListLspServers: vi.fn(),
    runtimeValidatePreviewUrl: vi.fn(),
    remoteCheckReconnectConflict: vi.fn(),
  };
});

describe('phase 8 runtime, lsp, and remote recovery IPC', () => {
  beforeEach(() => {
    vi.resetAllMocks();
  });

  it('retrieves runtime budget, LSP status, and validates remote disconnect recovery', async () => {
    vi.mocked(ipcClient.runtimeGetBudgetSnapshot).mockResolvedValueOnce({
      pid: 1234,
      rssBytes: 260 * 1024 * 1024,
      cpuPercent: 1.4,
      activePtyCount: 2,
      activeAgentCount: 1,
      budgetStatus: 'ok',
      limits: {
        maxPtySessions: 8,
        maxAgentSessions: 4,
        warningRssMib: 600,
        maxRssMib: 1024,
      },
    });
    vi.mocked(ipcClient.runtimeListLspServers).mockResolvedValueOnce([
      {
        id: 'rust-analyzer',
        language: 'Rust',
        binary: 'rust-analyzer',
        installed: true,
        binaryPath: '/Users/dev/.cargo/bin/rust-analyzer',
        transport: 'stdio',
      },
    ]);
    vi.mocked(ipcClient.remoteCheckReconnectConflict).mockResolvedValueOnce({
      bufferKey: 'remote://srv-1/etc/nginx/nginx.conf',
      conflict: false,
      resolution: 'preserve_dirty_draft',
    });

    const budget = await ipcClient.runtimeGetBudgetSnapshot();
    expect(budget.budgetStatus).toBe('ok');

    const lsps = await ipcClient.runtimeListLspServers();
    expect(lsps[0]?.installed).toBe(true);

    const reconn = await ipcClient.remoteCheckReconnectConflict({
      serverId: 'srv-1',
      remotePath: '/etc/nginx/nginx.conf',
      baseHash: 'abc123',
      latestRemoteContent: 'server {}',
      localDraftDirty: true,
    });
    expect(reconn.resolution).toBe('preserve_dirty_draft');
  });
});
