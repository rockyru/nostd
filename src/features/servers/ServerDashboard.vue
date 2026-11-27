<script setup lang="ts">
import { computed, ref } from 'vue';
import { useServersStore } from '../../stores/servers';
import { useWorkspaceStore } from '../../stores/workspace';
import ServerInfraTab from './ServerInfraTab.vue';

const servers = useServersStore();
const workspace = useWorkspaceStore();

const newDirName = ref('');
const uploadLocalRelPath = ref('');
const renameTarget = ref<string | null>(null);
const renameDest = ref('');

const profile = computed(() => servers.selectedServer);
const verification = computed(() =>
  profile.value ? servers.verificationByServer[profile.value.id] : undefined,
);
const metrics = computed(() =>
  profile.value ? servers.latestMetricsByServer[profile.value.id] : undefined,
);
const history = computed(() =>
  profile.value ? (servers.historyByServer[profile.value.id] ?? []) : [],
);
const isPolling = computed(() =>
  profile.value ? Boolean(servers.pollingByServer[profile.value.id]) : false,
);
const stale = computed(() => servers.isMetricsStale(metrics.value));
const sftpPath = computed(() =>
  profile.value ? (servers.sftpPathByServer[profile.value.id] ?? profile.value.defaultRemotePath) : '/',
);
const sftpEntries = computed(() =>
  profile.value ? (servers.sftpEntriesByServer[profile.value.id] ?? []) : [],
);

function formatGiB(bytes: number): string {
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
}

function formatMiB(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

function formatUptime(secs: number): string {
  const days = Math.floor(secs / 86400);
  const hrs = Math.floor((secs % 86400) / 3600);
  const mins = Math.floor((secs % 3600) / 60);
  return days > 0 ? `${days}d ${hrs}h ${mins}m` : `${hrs}h ${mins}m`;
}

function formatTime(ms: number): string {
  return new Date(ms).toLocaleTimeString();
}

function parentPath(p: string): string {
  if (p === '/') return '/';
  const idx = p.lastIndexOf('/');
  return idx <= 0 ? '/' : p.slice(0, idx);
}

async function onCreateDir(): Promise<void> {
  if (!profile.value) return;
  const ok = await servers.createRemoteDir(profile.value.id, newDirName.value);
  if (ok) {
    newDirName.value = '';
  }
}

async function onUploadFile(overwrite = false): Promise<void> {
  if (!profile.value || !uploadLocalRelPath.value.trim()) return;
  const rel = uploadLocalRelPath.value.trim();
  const baseName = rel.split('/').pop() ?? rel;
  const remoteDest = sftpPath.value === '/' ? `/${baseName}` : `${sftpPath.value}/${baseName}`;
  await servers.uploadWorkspaceFile(profile.value.id, rel, remoteDest, overwrite);
}

async function onDownloadEntry(remotePath: string, name: string): Promise<void> {
  if (!profile.value) return;
  const destRel = `downloads/${name}`;
  await servers.downloadRemoteFile(profile.value.id, remotePath, destRel);
}

function startRename(remotePath: string): void {
  renameTarget.value = remotePath;
  renameDest.value = remotePath;
}

async function confirmRename(): Promise<void> {
  if (!profile.value || !renameTarget.value || !renameDest.value.trim()) return;
  const ok = await servers.renameRemoteEntry(
    profile.value.id,
    renameTarget.value,
    renameDest.value.trim(),
  );
  if (ok) {
    renameTarget.value = null;
    renameDest.value = '';
  }
}
</script>

<template>
  <section v-if="profile" class="dashboard">
    <div v-if="profile.environment === 'production'" class="prod-warning">
      <span>PRODUCTION ENVIRONMENT — {{ profile.username }}@{{ profile.host }}:{{ profile.port }} (Read-only telemetry & explicit file transfers)</span>
    </div>

    <div v-if="servers.serverError" class="err-strip">
      <span>{{ servers.serverError }}</span>
      <button type="button" class="mini-btn" @click="servers.clearError()">Dismiss</button>
    </div>

    <header class="dash-header">
      <div class="title-block">
        <h2>{{ profile.name }}</h2>
        <div class="meta-line">
          <span>{{ profile.environment.toUpperCase() }}</span>
          <span>{{ profile.username }}@{{ profile.host }}:{{ profile.port }}</span>
          <span>auth: {{ profile.authMode === 'agent' ? 'ssh-agent' : profile.identityFilePath }}</span>
        </div>
      </div>
      <div v-if="$slots['mode-switcher']" class="dash-header-switcher">
        <slot name="mode-switcher" />
      </div>
      <div class="header-actions">
        <button type="button" class="btn" @click="servers.launchSshTerminal(profile.id)">
          Open SSH Shell
        </button>
        <button type="button" class="btn" @click="servers.closeDashboard()">
          Back to Editor
        </button>
      </div>
    </header>

    <div class="dash-grid">
      <!-- Host Key Trust -->
      <div class="card">
        <div class="card-head">
          <h3>SSH Host Verification</h3>
          <div class="card-actions">
            <button
              type="button"
              class="mini-btn"
              :disabled="servers.loading"
              @click="servers.probeHostKey(profile.id)"
            >
              Verify Host Key
            </button>
            <button
              v-if="verification?.status === 'unknown'"
              type="button"
              class="mini-btn accent"
              @click="servers.trustObservedHostKey(profile.id)"
            >
              Trust &amp; Pin
            </button>
            <button
              v-if="verification?.status === 'changed'"
              type="button"
              class="mini-btn danger"
              @click="servers.resetHostKey(profile.id)"
            >
              Forget Stored Key
            </button>
          </div>
        </div>

        <div v-if="!verification" class="muted">
          Click <strong>Verify Host Key</strong> before connecting to inspect the server's SHA-256 fingerprint against known_hosts.
        </div>
        <div v-else class="kv-list">
          <div>
            <span class="k">Status:</span>
            <span class="status-pill" :class="verification.status">{{ verification.status.toUpperCase() }}</span>
          </div>
          <div>
            <span class="k">Fingerprint:</span>
            <code>{{ verification.fingerprint.bits }} {{ verification.fingerprint.sha256 }} ({{ verification.fingerprint.keyType }})</code>
          </div>
          <div v-if="verification.status === 'changed'" class="mitm-alert">
            HOST KEY CHANGED — Connection blocked (possible MITM or rebuilt host). Verify with server administrator before resetting stored key.
          </div>
        </div>
      </div>

      <!-- Read-only Linux Health -->
      <div class="card">
        <div class="card-head">
          <h3>Linux Health Telemetry (Read-Only)</h3>
          <div class="card-actions">
            <span v-if="metrics" class="status-pill" :class="stale ? 'warn' : 'trusted'">
              {{ stale ? 'STALE' : 'LIVE' }} · {{ formatTime(metrics.observedAtMs) }}
            </span>
            <button
              type="button"
              class="mini-btn"
              :disabled="servers.loading"
              @click="servers.collectMetrics(profile.id)"
            >
              Collect Now
            </button>
            <button
              type="button"
              class="mini-btn"
              :class="{ accent: isPolling }"
              @click="servers.togglePolling(profile.id)"
            >
              {{ isPolling ? 'Stop Poll (15s)' : 'Auto-Poll (15s)' }}
            </button>
          </div>
        </div>

        <div v-if="!metrics" class="muted">
          No telemetry collected yet. Verify host key, then click <strong>Collect Now</strong>.
        </div>
        <div v-else class="metrics-body">
          <div class="stat-row">
            <div class="stat-box">
              <span class="stat-label">CPU Usage</span>
              <span class="stat-val">{{ metrics.cpuPct.toFixed(1) }}%</span>
            </div>
            <div class="stat-box">
              <span class="stat-label">Mem Available / Total</span>
              <span class="stat-val">{{ formatGiB(metrics.memAvailableBytes) }} / {{ formatGiB(metrics.memTotalBytes) }}</span>
            </div>
            <div class="stat-box">
              <span class="stat-label">Mem Free (raw)</span>
              <span class="stat-val">{{ formatMiB(metrics.memFreeBytes) }}</span>
            </div>
            <div class="stat-box">
              <span class="stat-label">Uptime</span>
              <span class="stat-val">{{ formatUptime(metrics.uptimeSecs) }}</span>
            </div>
          </div>

          <table v-if="metrics.disks.length > 0" class="disk-table">
            <thead>
              <tr>
                <th>Mount</th>
                <th>Filesystem</th>
                <th>Used / Total</th>
                <th>Available</th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="disk in metrics.disks" :key="disk.mountPoint">
                <td><code>{{ disk.mountPoint }}</code></td>
                <td>{{ disk.filesystem }} ({{ disk.fsType ?? 'unknown' }})</td>
                <td>{{ formatGiB(disk.usedBytes) }} / {{ formatGiB(disk.totalBytes) }}</td>
                <td>{{ formatGiB(disk.availableBytes) }}</td>
              </tr>
            </tbody>
          </table>

          <div v-if="history.length > 1" class="history-line">
            Recent samples ({{ history.length }}):
            <span v-for="(s, idx) in history.slice(0, 6)" :key="idx" class="sample-chip">
              {{ s.cpuPct.toFixed(1) }}% @ {{ formatTime(s.observedAtMs) }}
            </span>
          </div>
        </div>
      </div>

      <!-- SFTP Browser -->
      <div class="card full-span">
        <div class="card-head">
          <h3>SFTP Browser (Explicit Transfers · No Recursive Delete)</h3>
          <div class="card-actions">
            <code class="path-badge">{{ sftpPath }}</code>
            <button type="button" class="mini-btn" @click="servers.browseSftp(profile.id, parentPath(sftpPath))">
              Up
            </button>
            <button type="button" class="mini-btn" @click="servers.browseSftp(profile.id, sftpPath)">
              Browse / Refresh
            </button>
          </div>
        </div>

        <div class="sftp-tools">
          <form class="inline-form" @submit.prevent="onCreateDir">
            <input v-model="newDirName" type="text" class="text-input" placeholder="New folder name" />
            <button type="submit" class="mini-btn" :disabled="!newDirName.trim()">Mkdir</button>
          </form>

          <form v-if="workspace.workspace" class="inline-form" @submit.prevent="onUploadFile(false)">
            <input
              v-model="uploadLocalRelPath"
              type="text"
              class="text-input"
              placeholder="Workspace relative path to upload (e.g. README.md)"
            />
            <button type="submit" class="mini-btn" :disabled="!uploadLocalRelPath.trim()">
              Upload Here
            </button>
          </form>
        </div>

        <div v-if="servers.pendingUploadConflict && servers.pendingUploadConflict.serverId === profile.id" class="conflict-bar">
          <span>Remote file already exists: {{ servers.pendingUploadConflict.remotePath }}</span>
          <div class="card-actions">
            <button
              type="button"
              class="mini-btn danger"
              @click="servers.uploadWorkspaceFile(profile.id, servers.pendingUploadConflict.localRelativePath, servers.pendingUploadConflict.remotePath, true)"
            >
              Overwrite Remote File
            </button>
            <button type="button" class="mini-btn" @click="servers.pendingUploadConflict = null">
              Cancel
            </button>
          </div>
        </div>

        <div v-if="renameTarget" class="conflict-bar">
          <span>Rename <code>{{ renameTarget }}</code>:</span>
          <input v-model="renameDest" type="text" class="text-input wide" />
          <button type="button" class="mini-btn accent" @click="confirmRename">Apply Rename</button>
          <button type="button" class="mini-btn" @click="renameTarget = null">Cancel</button>
        </div>

        <table class="disk-table">
          <thead>
            <tr>
              <th>Name</th>
              <th>Permissions</th>
              <th>Size</th>
              <th>Modified</th>
              <th>Actions</th>
            </tr>
          </thead>
          <tbody>
            <tr v-if="sftpEntries.length === 0">
              <td colspan="5" class="muted">Click <strong>Browse / Refresh</strong> to list directory contents.</td>
            </tr>
            <tr v-for="entry in sftpEntries" :key="entry.remotePath">
              <td>
                <button
                  v-if="entry.isDir"
                  type="button"
                  class="link-btn"
                  @click="servers.browseSftp(profile.id, entry.remotePath)"
                >
                  📁 {{ entry.name }}
                </button>
                <span v-else>{{ entry.isSymlink ? '🔗 ' : '' }}{{ entry.name }}</span>
              </td>
              <td><code>{{ entry.permissions }}</code></td>
              <td>{{ entry.isDir ? '-' : `${entry.sizeBytes} B` }}</td>
              <td>{{ entry.modifiedLabel }}</td>
              <td class="row-actions">
                <button
                  v-if="!entry.isDir && workspace.workspace"
                  type="button"
                  class="mini-btn"
                  @click="onDownloadEntry(entry.remotePath, entry.name)"
                >
                  Download
                </button>
                <button type="button" class="mini-btn" @click="startRename(entry.remotePath)">
                  Rename
                </button>
              </td>
            </tr>
          </tbody>
        </table>
      </div>

      <ServerInfraTab :profile="profile" />
    </div>
  </section>
</template>

<style scoped>
.dashboard {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  background: var(--bg-canvas);
}

.prod-warning {
  padding: 6px 14px;
  background: rgba(186, 26, 26, 0.16);
  border-bottom: 1px solid var(--danger);
  color: var(--danger);
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 600;
}

.err-strip {
  display: flex;
  justify-content: space-between;
  align-items: center;
  padding: 6px 14px;
  background: rgba(186, 26, 26, 0.12);
  border-bottom: 1px solid var(--danger);
  color: var(--danger);
  font-size: 12px;
}

.dash-header {
  display: flex;
  align-items: center;
  gap: 12px;
  min-height: 40px;
  padding: 6px 16px;
  box-sizing: border-box;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.dash-header-switcher {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  padding-left: 12px;
  border-left: 1px solid var(--border-subtle);
}

.title-block {
  min-width: 0;
}

.dash-header h2 {
  margin: 0;
  font-size: 16px;
}

.meta-line {
  margin-top: 4px;
  display: flex;
  gap: 12px;
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}

.header-actions {
  display: flex;
  gap: 8px;
  flex-shrink: 0;
  margin-left: auto;
}

.dash-grid {
  padding: 14px;
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(360px, 1fr));
  gap: 14px;
}

.card {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.full-span {
  grid-column: 1 / -1;
}

.card-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  flex-wrap: wrap;
}

.card-head h3 {
  margin: 0;
  font-size: 13px;
}

.card-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
}

.btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  border-radius: 5px;
  padding: 4px 10px;
  font-size: 12px;
  cursor: pointer;
}

.btn:hover {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  border-radius: 4px;
  padding: 3px 8px;
  font-size: 11px;
  cursor: pointer;
}

.mini-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.mini-btn.accent {
  border-color: var(--brand-accent);
  background: var(--brand-accent);
  color: var(--on-brand);
  font-weight: 600;
}

.mini-btn.danger {
  border-color: var(--danger);
  color: var(--danger);
}

.status-pill {
  font-family: var(--font-mono);
  font-size: 10px;
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  padding: 2px 6px;
}

.status-pill.trusted {
  border-color: var(--ok);
  color: var(--ok);
}

.status-pill.unknown,
.status-pill.warn {
  border-color: var(--warn);
  color: var(--warn);
}

.status-pill.changed {
  border-color: var(--danger);
  color: var(--danger);
}

.kv-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 12px;
}

.k {
  color: var(--text-muted);
  margin-right: 6px;
}

.mitm-alert {
  padding: 8px;
  border: 1px solid var(--danger);
  border-radius: 4px;
  background: rgba(186, 26, 26, 0.14);
  color: var(--danger);
  font-size: 11px;
  font-weight: 600;
}

.stat-row {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(140px, 1fr));
  gap: 8px;
}

.stat-box {
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.stat-label {
  font-size: 10px;
  color: var(--text-muted);
  text-transform: uppercase;
}

.stat-val {
  font-family: var(--font-mono);
  font-size: 13px;
  font-weight: 600;
}

.disk-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 11px;
}

.disk-table th,
.disk-table td {
  text-align: left;
  padding: 5px 6px;
  border-bottom: 1px solid var(--border-subtle);
}

.disk-table th {
  color: var(--text-muted);
  font-weight: 600;
}

.history-line {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  align-items: center;
  font-size: 11px;
  color: var(--text-muted);
}

.sample-chip {
  font-family: var(--font-mono);
  font-size: 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  padding: 1px 5px;
}

.sftp-tools {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
}

.inline-form {
  display: flex;
  gap: 6px;
  flex: 1;
  min-width: 240px;
}

.text-input {
  flex: 1;
  min-width: 0;
  padding: 4px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  font-size: 12px;
}

.text-input.wide {
  max-width: 340px;
}

.conflict-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 10px;
  border: 1px solid var(--warn);
  border-radius: 4px;
  background: rgba(229, 181, 103, 0.12);
  font-size: 11px;
}

.path-badge {
  background: var(--bg-canvas);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 2px 6px;
  font-size: 11px;
}

.link-btn {
  border: 0;
  background: transparent;
  padding: 0;
  cursor: pointer;
  color: var(--accent);
  font-weight: 600;
}

.row-actions {
  display: flex;
  gap: 4px;
}

.muted {
  color: var(--text-muted);
  font-size: 12px;
}
</style>
