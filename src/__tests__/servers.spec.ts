import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useServersStore } from '../stores/servers';
import * as ipcClient from '../ipc/client';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    listServerProfiles: vi.fn(),
    upsertServerProfile: vi.fn(),
    deleteServerProfile: vi.fn(),
    sshProbeHostKey: vi.fn(),
    sshTrustHostKey: vi.fn(),
    sshForgetHostKey: vi.fn(),
    sshCollectMetrics: vi.fn(),
    sshGetHealthHistory: vi.fn(),
    sftpListDir: vi.fn(),
    sftpMkdir: vi.fn(),
    sftpRename: vi.fn(),
    sftpDownloadToWorkspace: vi.fn(),
    sftpUploadFromWorkspace: vi.fn(),
  };
});

describe('servers store', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.resetAllMocks();
    vi.useFakeTimers();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it('creates server profile, probes and trusts unknown host key, and detects MITM change', async () => {
    const profile = {
      id: 'srv-1',
      workspaceId: null,
      name: 'staging-web',
      environment: 'staging' as const,
      host: '127.0.0.1',
      port: 2222,
      username: 'nostd',
      authMode: 'key_path' as const,
      identityFilePath: '/tmp/test_key',
      defaultRemotePath: '/var/www',
      createdAtMs: 1000,
      updatedAtMs: 1000,
    };

    vi.mocked(ipcClient.upsertServerProfile).mockResolvedValue(profile);
    vi.mocked(ipcClient.listServerProfiles).mockResolvedValue([profile]);
    vi.mocked(ipcClient.sshGetHealthHistory).mockResolvedValue([]);
    vi.mocked(ipcClient.sshProbeHostKey)
      .mockResolvedValueOnce({
        status: 'unknown',
        host: '127.0.0.1',
        port: 2222,
        fingerprint: {
          bits: 256,
          sha256: 'SHA256:testfingerprint1',
          keyType: 'ED25519',
        },
        observedEntryLine: '[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaTestOne',
        expectedKey: null,
        actualKey: null,
      })
      .mockResolvedValueOnce({
        status: 'changed',
        host: '127.0.0.1',
        port: 2222,
        fingerprint: {
          bits: 256,
          sha256: 'SHA256:testfingerprint2',
          keyType: 'ED25519',
        },
        observedEntryLine: '[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaTestTwo',
        expectedKey: 'AAAAC3NzaTestOne',
        actualKey: 'AAAAC3NzaTestTwo',
      });
    vi.mocked(ipcClient.sshTrustHostKey).mockResolvedValue({
      status: 'trusted',
      host: '127.0.0.1',
      port: 2222,
      fingerprint: {
        bits: 256,
        sha256: 'SHA256:testfingerprint1',
        keyType: 'ED25519',
      },
      observedEntryLine: '[127.0.0.1]:2222 ssh-ed25519 AAAAC3NzaTestOne',
      expectedKey: null,
      actualKey: null,
    });

    const store = useServersStore();
    const saved = await store.saveProfile({
      id: null,
      workspaceId: null,
      name: 'staging-web',
      environment: 'staging',
      host: '127.0.0.1',
      port: 2222,
      username: 'nostd',
      authMode: 'key_path',
      identityFilePath: '/tmp/test_key',
      defaultRemotePath: '/var/www',
    });
    expect(saved?.id).toBe('srv-1');

    const probed = await store.probeHostKey('srv-1');
    expect(probed?.status).toBe('unknown');

    const trusted = await store.trustObservedHostKey('srv-1');
    expect(trusted?.status).toBe('trusted');

    const changed = await store.probeHostKey('srv-1');
    expect(changed?.status).toBe('changed');
    expect(changed?.expectedKey).toBe('AAAAC3NzaTestOne');
  });

  it('collects metrics, marks stale after threshold, and handles SFTP conflicts and SSH launch', async () => {
    const profile = {
      id: 'srv-prod',
      workspaceId: null,
      name: 'prod-api',
      environment: 'production' as const,
      host: 'prod.internal',
      port: 22,
      username: 'deploy',
      authMode: 'agent' as const,
      identityFilePath: null,
      defaultRemotePath: '/var/www/app',
      createdAtMs: 1000,
      updatedAtMs: 1000,
    };

    vi.mocked(ipcClient.listServerProfiles).mockResolvedValue([profile]);
    vi.mocked(ipcClient.sshGetHealthHistory).mockResolvedValue([]);
    vi.mocked(ipcClient.sshCollectMetrics).mockResolvedValue({
      cpuPct: 18.4,
      memTotalBytes: 8 * 1024 * 1024 * 1024,
      memAvailableBytes: 5 * 1024 * 1024 * 1024,
      memFreeBytes: 1 * 1024 * 1024 * 1024,
      uptimeSecs: 9000,
      disks: [],
      observedAtMs: Date.now(),
      stale: false,
    });
    vi.mocked(ipcClient.sftpListDir).mockResolvedValue([
      {
        name: 'releases',
        remotePath: '/var/www/app/releases',
        isDir: true,
        isSymlink: false,
        permissions: 'drwxr-xr-x',
        sizeBytes: 4096,
        modifiedLabel: 'Nov 26 14:10',
      },
    ]);
    vi.mocked(ipcClient.sftpUploadFromWorkspace)
      .mockRejectedValueOnce({
        code: 'FILE_CONFLICT',
        message: 'File exists on remote target',
      })
      .mockResolvedValueOnce({
        localPath: '/tmp/ws/README.md',
        remotePath: '/var/www/app/README.md',
        bytesTransferred: 128,
        atomicRename: false,
      });

    const store = useServersStore();
    await store.refreshProfiles();
    await store.inspectServer('srv-prod');

    const snap = await store.collectMetrics('srv-prod');
    expect(snap?.cpuPct).toBe(18.4);
    expect(store.isMetricsStale(snap ?? undefined)).toBe(false);

    // Advance clock past stale threshold (45s) and verify stale flips true
    store.nowTickMs = (snap?.observedAtMs ?? 0) + 50_000;
    expect(store.isMetricsStale(store.latestMetricsByServer['srv-prod'])).toBe(true);

    await store.browseSftp('srv-prod');
    expect(store.sftpEntriesByServer['srv-prod']).toHaveLength(1);

    const firstUpload = await store.uploadWorkspaceFile(
      'srv-prod',
      'README.md',
      '/var/www/app/README.md',
      false,
    );
    expect(firstUpload).toBe(false);
    expect(store.pendingUploadConflict?.remotePath).toBe('/var/www/app/README.md');

    const forcedUpload = await store.uploadWorkspaceFile(
      'srv-prod',
      'README.md',
      '/var/www/app/README.md',
      true,
    );
    expect(forcedUpload).toBe(true);
    expect(store.pendingUploadConflict).toBeNull();

    store.launchSshTerminal('srv-prod');
    expect(store.pendingSshTerminal?.serverId).toBe('srv-prod');
    expect(store.pendingSshTerminal?.title).toBe('ssh:deploy@prod-api');

    store.disposePolling();
  });
});
