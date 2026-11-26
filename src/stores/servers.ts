import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import {
  deleteServerProfile,
  formatIpcError,
  infraExecuteAction,
  infraGetLogs,
  infraGetSnapshot,
  infraListAuditLogs,
  listServerProfiles,
  sftpDownloadToWorkspace,
  sftpListDir,
  sftpMkdir,
  sftpRename,
  sftpUploadFromWorkspace,
  sshCollectMetrics,
  sshForgetHostKey,
  sshGetHealthHistory,
  sshProbeHostKey,
  sshTrustHostKey,
  upsertServerProfile,
} from '../ipc/client';
import type {
  HostVerificationResult,
  InfraActionOutcome,
  InfraActionRequest,
  InfraAuditRecord,
  InfraSnapshot,
  LinuxMetricsSnapshot,
  ServerProfile,
  ServerProfileInput,
  SftpEntry,
} from '../ipc/types';

export interface SshLaunchRequest {
  serverId: string;
  title: string;
  seq: number;
}

export interface UploadConflictPrompt {
  serverId: string;
  localRelativePath: string;
  remotePath: string;
}

const STALE_THRESHOLD_MS = 45_000;
const POLL_INTERVAL_MS = 15_000;

export const useServersStore = defineStore('servers', () => {
  const profiles = ref<ServerProfile[]>([]);
  const selectedServerId = ref<string | null>(null);
  const showDashboard = ref(false);

  const verificationByServer = ref<Record<string, HostVerificationResult | undefined>>({});
  const latestMetricsByServer = ref<Record<string, LinuxMetricsSnapshot | undefined>>({});
  const historyByServer = ref<Record<string, LinuxMetricsSnapshot[] | undefined>>({});
  const pollingByServer = ref<Record<string, boolean | undefined>>({});

  const sftpPathByServer = ref<Record<string, string | undefined>>({});
  const sftpEntriesByServer = ref<Record<string, SftpEntry[] | undefined>>({});
  const infraByServer = ref<Record<string, InfraSnapshot | undefined>>({});
  const infraAuditByServer = ref<Record<string, InfraAuditRecord[] | undefined>>({});
  const infraLogsOutput = ref<string>('');
  const pendingUploadConflict = ref<UploadConflictPrompt | null>(null);
  const pendingSshTerminal = ref<SshLaunchRequest | null>(null);

  const loading = ref(false);
  const serverError = ref<string | null>(null);
  const statusNote = ref<string | null>(null);
  const nowTickMs = ref(Date.now());

  const pollTimers = new Map<string, ReturnType<typeof setInterval>>();
  let visibilityListenerBound = false;
  let sshSeq = 0;

  const selectedServer = computed(
    () => profiles.value.find((p) => p.id === selectedServerId.value) ?? null,
  );

  function clearError(): void {
    serverError.value = null;
  }

  function setError(err: unknown): void {
    serverError.value = formatIpcError(err);
  }

  function handleVisibilityChange(): void {
    if (typeof document === 'undefined' || document.hidden) return;
    nowTickMs.value = Date.now();
    const activeId = selectedServerId.value;
    if (activeId && pollingByServer.value[activeId]) {
      void collectMetrics(activeId);
    }
  }

  function ensureVisibilityHook(): void {
    if (visibilityListenerBound || typeof document === 'undefined') return;
    document.addEventListener('visibilitychange', handleVisibilityChange);
    visibilityListenerBound = true;
  }

  async function refreshProfiles(workspaceId?: string | null): Promise<void> {
    try {
      clearError();
      profiles.value = await listServerProfiles(workspaceId);
      if (selectedServerId.value && !profiles.value.some((p) => p.id === selectedServerId.value)) {
        selectedServerId.value = profiles.value[0]?.id ?? null;
        if (!selectedServerId.value) {
          showDashboard.value = false;
        }
      }
    } catch (err) {
      setError(err);
    }
  }

  async function saveProfile(input: ServerProfileInput): Promise<ServerProfile | null> {
    try {
      clearError();
      const saved = await upsertServerProfile(input);
      await refreshProfiles(saved.workspaceId);
      selectedServerId.value = saved.id;
      if (!sftpPathByServer.value[saved.id]) {
        sftpPathByServer.value = {
          ...sftpPathByServer.value,
          [saved.id]: saved.defaultRemotePath || '/',
        };
      }
      statusNote.value = `Saved server profile ${saved.name}`;
      return saved;
    } catch (err) {
      setError(err);
      return null;
    }
  }

  async function removeProfile(serverId: string): Promise<void> {
    try {
      clearError();
      stopPolling(serverId);
      await deleteServerProfile(serverId);
      await refreshProfiles();
      statusNote.value = 'Removed server profile';
    } catch (err) {
      setError(err);
    }
  }

  async function inspectServer(serverId: string): Promise<void> {
    selectedServerId.value = serverId;
    showDashboard.value = true;
    const profile = profiles.value.find((p) => p.id === serverId);
    if (profile && !sftpPathByServer.value[serverId]) {
      sftpPathByServer.value = {
        ...sftpPathByServer.value,
        [serverId]: profile.defaultRemotePath || '/',
      };
    }
    try {
      const history = await sshGetHealthHistory(serverId, 20);
      historyByServer.value = {
        ...historyByServer.value,
        [serverId]: history,
      };
      if (history.length > 0 && !latestMetricsByServer.value[serverId]) {
        latestMetricsByServer.value = {
          ...latestMetricsByServer.value,
          [serverId]: history[0],
        };
      }
    } catch {
      // History optional on first inspect
    }
  }

  function closeDashboard(): void {
    showDashboard.value = false;
  }

  async function probeHostKey(serverId: string): Promise<HostVerificationResult | null> {
    const profile = profiles.value.find((p) => p.id === serverId);
    if (!profile) return null;
    try {
      clearError();
      loading.value = true;
      const result = await sshProbeHostKey(profile.host, profile.port);
      verificationByServer.value = {
        ...verificationByServer.value,
        [serverId]: result,
      };
      statusNote.value = `Host verification: ${result.status} (${result.fingerprint.sha256})`;
      return result;
    } catch (err) {
      setError(err);
      return null;
    } finally {
      loading.value = false;
    }
  }

  async function trustObservedHostKey(serverId: string): Promise<HostVerificationResult | null> {
    const profile = profiles.value.find((p) => p.id === serverId);
    const current = verificationByServer.value[serverId];
    if (!profile || !current) return null;
    try {
      clearError();
      loading.value = true;
      const trusted = await sshTrustHostKey(
        profile.host,
        profile.port,
        current.observedEntryLine,
      );
      verificationByServer.value = {
        ...verificationByServer.value,
        [serverId]: trusted,
      };
      statusNote.value = `Pinned host key for ${profile.host}:${profile.port}`;
      return trusted;
    } catch (err) {
      setError(err);
      return null;
    } finally {
      loading.value = false;
    }
  }

  async function resetHostKey(serverId: string): Promise<void> {
    const profile = profiles.value.find((p) => p.id === serverId);
    if (!profile) return;
    try {
      clearError();
      await sshForgetHostKey(profile.host, profile.port);
      verificationByServer.value = {
        ...verificationByServer.value,
        [serverId]: undefined,
      };
      statusNote.value = `Cleared stored host key for ${profile.host}:${profile.port}`;
    } catch (err) {
      setError(err);
    }
  }

  async function collectMetrics(serverId: string): Promise<LinuxMetricsSnapshot | null> {
    try {
      clearError();
      loading.value = true;
      const snap = await sshCollectMetrics(serverId);
      nowTickMs.value = Date.now();
      latestMetricsByServer.value = {
        ...latestMetricsByServer.value,
        [serverId]: snap,
      };
      const prev = historyByServer.value[serverId] ?? [];
      historyByServer.value = {
        ...historyByServer.value,
        [serverId]: [snap, ...prev].slice(0, 20),
      };
      return snap;
    } catch (err) {
      const existing = latestMetricsByServer.value[serverId];
      if (existing) {
        latestMetricsByServer.value = {
          ...latestMetricsByServer.value,
          [serverId]: { ...existing, stale: true },
        };
      }
      setError(err);
      return null;
    } finally {
      loading.value = false;
    }
  }

  function isMetricsStale(snap: LinuxMetricsSnapshot | undefined): boolean {
    if (!snap) return true;
    if (snap.stale) return true;
    return nowTickMs.value - snap.observedAtMs > STALE_THRESHOLD_MS;
  }

  function startPolling(serverId: string): void {
    ensureVisibilityHook();
    stopPolling(serverId);
    pollingByServer.value = {
      ...pollingByServer.value,
      [serverId]: true,
    };
    const timer = setInterval(() => {
      nowTickMs.value = Date.now();
      if (typeof document !== 'undefined' && document.hidden) {
        return;
      }
      void collectMetrics(serverId);
    }, POLL_INTERVAL_MS);
    pollTimers.set(serverId, timer);
  }

  function stopPolling(serverId: string): void {
    const existing = pollTimers.get(serverId);
    if (existing) {
      clearInterval(existing);
      pollTimers.delete(serverId);
    }
    pollingByServer.value = {
      ...pollingByServer.value,
      [serverId]: false,
    };
  }

  function togglePolling(serverId: string): void {
    if (pollingByServer.value[serverId]) {
      stopPolling(serverId);
    } else {
      startPolling(serverId);
      void collectMetrics(serverId);
    }
  }

  function disposePolling(): void {
    for (const timer of pollTimers.values()) {
      clearInterval(timer);
    }
    pollTimers.clear();
    if (visibilityListenerBound && typeof document !== 'undefined') {
      document.removeEventListener('visibilitychange', handleVisibilityChange);
      visibilityListenerBound = false;
    }
  }

  async function browseSftp(serverId: string, remotePath?: string): Promise<void> {
    const targetPath = remotePath ?? sftpPathByServer.value[serverId] ?? '/';
    try {
      clearError();
      loading.value = true;
      const entries = await sftpListDir(serverId, targetPath);
      sftpPathByServer.value = {
        ...sftpPathByServer.value,
        [serverId]: targetPath,
      };
      sftpEntriesByServer.value = {
        ...sftpEntriesByServer.value,
        [serverId]: entries,
      };
    } catch (err) {
      setError(err);
    } finally {
      loading.value = false;
    }
  }

  async function createRemoteDir(serverId: string, name: string): Promise<boolean> {
    const cleanName = name.trim();
    if (!cleanName) return false;
    const base = sftpPathByServer.value[serverId] ?? '/';
    const remotePath = base === '/' ? `/${cleanName}` : `${base}/${cleanName}`;
    try {
      clearError();
      await sftpMkdir(serverId, remotePath);
      await browseSftp(serverId, base);
      statusNote.value = `Created remote directory ${remotePath}`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  async function renameRemoteEntry(
    serverId: string,
    fromPath: string,
    toPath: string,
  ): Promise<boolean> {
    try {
      clearError();
      await sftpRename(serverId, fromPath, toPath);
      await browseSftp(serverId);
      statusNote.value = `Renamed ${fromPath} -> ${toPath}`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  async function downloadRemoteFile(
    serverId: string,
    remotePath: string,
    localRelativePath: string,
  ): Promise<boolean> {
    try {
      clearError();
      loading.value = true;
      const res = await sftpDownloadToWorkspace(serverId, remotePath, localRelativePath);
      statusNote.value = `Downloaded ${res.remotePath} -> ${localRelativePath} (${res.bytesTransferred} B)`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    } finally {
      loading.value = false;
    }
  }

  async function uploadWorkspaceFile(
    serverId: string,
    localRelativePath: string,
    remotePath: string,
    overwrite = false,
  ): Promise<boolean> {
    try {
      clearError();
      pendingUploadConflict.value = null;
      loading.value = true;
      const res = await sftpUploadFromWorkspace(serverId, localRelativePath, remotePath, overwrite);
      await browseSftp(serverId);
      statusNote.value = `Uploaded ${localRelativePath} -> ${res.remotePath} (${res.bytesTransferred} B)`;
      return true;
    } catch (err) {
      if (
        typeof err === 'object' &&
        err !== null &&
        'code' in err &&
        (err as { code?: string }).code === 'FILE_CONFLICT'
      ) {
        pendingUploadConflict.value = { serverId, localRelativePath, remotePath };
      }
      setError(err);
      return false;
    } finally {
      loading.value = false;
    }
  }

  function launchSshTerminal(serverId: string): void {
    const profile = profiles.value.find((p) => p.id === serverId);
    if (!profile) return;
    sshSeq += 1;
    pendingSshTerminal.value = {
      serverId,
      title: `ssh:${profile.username}@${profile.name}`,
      seq: sshSeq,
    };
  }

  async function refreshInfra(serverId: string): Promise<InfraSnapshot | null> {
    try {
      clearError();
      loading.value = true;
      const [snap, audit] = await Promise.all([
        infraGetSnapshot(serverId),
        infraListAuditLogs(serverId, 40),
      ]);
      infraByServer.value = { ...infraByServer.value, [serverId]: snap };
      infraAuditByServer.value = { ...infraAuditByServer.value, [serverId]: audit };
      return snap;
    } catch (err) {
      setError(err);
      return null;
    } finally {
      loading.value = false;
    }
  }

  async function fetchInfraLogs(
    serverId: string,
    kind: 'systemd' | 'docker',
    targetName: string,
    lines = 100,
  ): Promise<string> {
    try {
      clearError();
      loading.value = true;
      const out = await infraGetLogs(serverId, kind, targetName, lines);
      infraLogsOutput.value = out;
      return out;
    } catch (err) {
      setError(err);
      return '';
    } finally {
      loading.value = false;
    }
  }

  async function runInfraAction(
    request: InfraActionRequest,
  ): Promise<InfraActionOutcome | null> {
    try {
      clearError();
      loading.value = true;
      const outcome = await infraExecuteAction(request);
      statusNote.value = `${request.category}:${request.action} (${request.target}) -> ${outcome.status}`;
      await refreshInfra(request.serverId);
      return outcome;
    } catch (err) {
      setError(err);
      try {
        const audit = await infraListAuditLogs(request.serverId, 40);
        infraAuditByServer.value = { ...infraAuditByServer.value, [request.serverId]: audit };
      } catch {
        // ignore secondary audit refresh failure
      }
      return null;
    } finally {
      loading.value = false;
    }
  }

  return {
    profiles,
    selectedServerId,
    selectedServer,
    showDashboard,
    verificationByServer,
    latestMetricsByServer,
    historyByServer,
    pollingByServer,
    sftpPathByServer,
    sftpEntriesByServer,
    infraByServer,
    infraAuditByServer,
    infraLogsOutput,
    pendingUploadConflict,
    pendingSshTerminal,
    loading,
    serverError,
    statusNote,
    nowTickMs,
    clearError,
    refreshProfiles,
    saveProfile,
    removeProfile,
    inspectServer,
    closeDashboard,
    probeHostKey,
    trustObservedHostKey,
    resetHostKey,
    collectMetrics,
    isMetricsStale,
    startPolling,
    stopPolling,
    togglePolling,
    disposePolling,
    browseSftp,
    createRemoteDir,
    renameRemoteEntry,
    downloadRemoteFile,
    uploadWorkspaceFile,
    launchSshTerminal,
    refreshInfra,
    fetchInfraLogs,
    runInfraAction,
  };
});
