<script setup lang="ts">
import { ref } from 'vue';
import { useOpsStore } from '../../stores/ops';
import { memoryPct, serverHealth } from '../../utils/ops';
import OpsIcon from '../ops/OpsIcon.vue';
import type { ServerEnvironment, SshAuthMode } from '../../ipc/types';
import { useServersStore } from '../../stores/servers';
import { useWorkspaceStore } from '../../stores/workspace';
import { requestConfirm } from '../../utils/confirm';

const servers = useServersStore();
const ops = useOpsStore();
const workspace = useWorkspaceStore();

const name = ref('');
const environment = ref<ServerEnvironment>('staging');
const host = ref('');
const port = ref(22);
const username = ref('deploy');
const authMode = ref<SshAuthMode>('agent');
const identityFilePath = ref('');
const defaultRemotePath = ref('/var/www');
const bindToWorkspace = ref(true);

function envLabel(env: ServerEnvironment): string {
  switch (env) {
    case 'production':
      return 'PRODUCTION';
    case 'staging':
      return 'STAGING';
    case 'development':
      return 'DEV';
    default:
      return 'CUSTOM';
  }
}

async function onCreateProfile(): Promise<void> {
  const created = await servers.saveProfile({
    id: null,
    workspaceId: bindToWorkspace.value ? workspace.workspaceId : null,
    name: name.value,
    environment: environment.value,
    host: host.value,
    port: Number(port.value) || 22,
    username: username.value,
    authMode: authMode.value,
    identityFilePath: authMode.value === 'key_path' ? identityFilePath.value : null,
    defaultRemotePath: defaultRemotePath.value || '/',
  });

  if (created) {
    name.value = '';
    host.value = '';
    ops.serverFormOpen = false;
    await servers.inspectServer(created.id);
  }
}

async function onRemoveProfile(id: string, profileName: string): Promise<void> {
  const ok = await requestConfirm({
    title: 'Remove server profile',
    message: `Delete SSH server profile "${profileName}"?`,
    confirmLabel: 'Delete',
    danger: true,
  });
  if (!ok) return;
  await servers.removeProfile(id);
}
</script>

<template>
  <div class="servers-view">
    <div class="head">
      <h3>Servers</h3>
      <button type="button" class="ghost-btn" @click="ops.serverFormOpen = !ops.serverFormOpen">
        <OpsIcon :name="ops.serverFormOpen ? 'close' : 'plus'" :size="12" />
        {{ ops.serverFormOpen ? 'Cancel' : 'Add server' }}
      </button>
    </div>

    <form v-if="ops.serverFormOpen" class="profile-form" @submit.prevent="onCreateProfile">
      <div class="grid">
        <label>Name<input v-model="name" type="text" class="text-input" placeholder="prod-web" required /></label>
        <label>Environment
          <select v-model="environment" class="text-input">
            <option value="development">development</option>
            <option value="staging">staging</option>
            <option value="production">production</option>
            <option value="custom">custom</option>
          </select>
        </label>
        <label>Host<input v-model="host" type="text" class="text-input" placeholder="host or IP" required /></label>
        <label>Port<input v-model.number="port" type="number" min="1" max="65535" class="text-input" /></label>
        <label>Username<input v-model="username" type="text" class="text-input" required /></label>
        <label>Authentication
          <select v-model="authMode" class="text-input">
            <option value="agent">SSH agent</option>
            <option value="key_path">Private key path</option>
          </select>
        </label>
        <label v-if="authMode === 'key_path'" class="wide">Key path
          <input v-model="identityFilePath" type="text" class="text-input" placeholder="~/.ssh/id_ed25519" required />
        </label>
        <label class="wide">Default remote path
          <input v-model="defaultRemotePath" type="text" class="text-input" placeholder="/var/www" />
        </label>
      </div>
      <label v-if="workspace.workspaceId" class="checkbox-row">
        <input v-model="bindToWorkspace" type="checkbox" />
        <span>Only show in {{ workspace.workspace?.name }}</span>
      </label>
      <div class="form-foot">
        <span class="muted">Uses ssh-agent or a local key path; secrets are never stored.</span>
        <button type="submit" class="primary-btn">Save server</button>
      </div>
    </form>

    <div v-if="servers.profiles.length === 0 && !ops.serverFormOpen" class="empty">
      No servers yet. Add an SSH host to monitor it and open terminals.
    </div>

    <ul v-else class="rows">
      <li v-for="profile in servers.profiles" :key="profile.id" class="row">
        <button type="button" class="row-main" @click="servers.inspectServer(profile.id)">
          <span
            class="dot"
            :class="serverHealth(servers.latestMetricsByServer[profile.id], servers.isMetricsStale(servers.latestMetricsByServer[profile.id]))"
            aria-hidden="true"
          />
          <span class="name">{{ profile.name }}</span>
          <span class="env" :class="profile.environment">{{ envLabel(profile.environment) }}</span>
          <span class="host mono" :title="`${profile.username}@${profile.host}:${profile.port}`">
            {{ profile.username }}@{{ profile.host }}
          </span>
          <span v-if="servers.latestMetricsByServer[profile.id]" class="stats">
            CPU {{ Math.round(servers.latestMetricsByServer[profile.id]!.cpuPct) }}% · Mem
            {{ memoryPct(servers.latestMetricsByServer[profile.id]!) }}%
          </span>
        </button>
        <button
          type="button"
          class="icon-btn"
          title="Open SSH terminal"
          aria-label="Open SSH terminal"
          @click="servers.launchSshTerminal(profile.id)"
        >
          <OpsIcon name="terminal" :size="13" />
        </button>
        <button
          type="button"
          class="icon-btn danger"
          title="Delete server"
          aria-label="Delete server"
          @click="onRemoveProfile(profile.id, profile.name)"
        >
          <OpsIcon name="close" :size="13" />
        </button>
      </li>
    </ul>
  </div>
</template>

<style scoped>
.servers-view {
  flex: 1;
  overflow-y: auto;
  padding: 16px 20px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.head {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.head h3 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
}

.ghost-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 4px 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.ghost-btn:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}

.profile-form {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 12px 14px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
  max-width: 720px;
}

.grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px 12px;
}

.grid label {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 11.5px;
  color: var(--text-muted);
}

.grid .wide {
  grid-column: 1 / -1;
}

.text-input {
  width: 100%;
  min-width: 0;
  padding: 5px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  font-size: 12px;
}

.checkbox-row {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-secondary);
}

.form-foot {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.primary-btn {
  padding: 6px 14px;
  border: none;
  border-radius: 6px;
  background: var(--brand-accent);
  color: var(--on-brand);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.rows {
  list-style: none;
  margin: 0;
  padding: 0;
}

.row {
  display: flex;
  align-items: center;
  gap: 4px;
  border-bottom: 1px solid var(--border-subtle);
}

.row-main {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 8px;
  border: none;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  font-size: 13px;
  text-align: left;
  cursor: pointer;
}

.row:hover {
  background: var(--bg-surface);
}

.dot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--status-ready);
}

.dot.online {
  background: var(--status-completed);
}

.dot.stale {
  background: var(--status-awaiting);
}

.name {
  font-weight: 500;
}

.env {
  font-size: 10.5px;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.env.production {
  color: var(--status-failed);
}

.host {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-muted);
}

.mono {
  font-family: var(--font-mono);
  font-size: 11.5px;
}

.stats {
  margin-left: auto;
  flex: none;
  font-size: 11.5px;
  color: var(--text-secondary);
  font-variant-numeric: tabular-nums;
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 26px;
  height: 26px;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.icon-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.icon-btn.danger:hover {
  color: var(--status-failed);
}

.empty,
.muted {
  font-size: 12px;
  color: var(--text-muted);
}
</style>
