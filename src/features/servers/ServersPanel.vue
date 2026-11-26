<script setup lang="ts">
import { ref } from 'vue';
import type { ServerEnvironment, SshAuthMode } from '../../ipc/types';
import { useServersStore } from '../../stores/servers';
import { useWorkspaceStore } from '../../stores/workspace';
import { requestConfirm } from '../../utils/confirm';

const servers = useServersStore();
const workspace = useWorkspaceStore();

const showForm = ref(false);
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
    showForm.value = false;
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
  <aside class="panel">
    <div class="panel-header">
      <span>SERVERS</span>
      <button type="button" class="mini-btn" @click="showForm = !showForm">
        {{ showForm ? 'Cancel' : '+ Add' }}
      </button>
    </div>

    <div class="scroll-body">
      <form v-if="showForm" class="profile-form" @submit.prevent="onCreateProfile">
        <input v-model="name" type="text" class="text-input" placeholder="Profile name (e.g. prod-web)" required />

        <div class="row-two">
          <select v-model="environment" class="text-input">
            <option value="development">development</option>
            <option value="staging">staging</option>
            <option value="production">production</option>
            <option value="custom">custom</option>
          </select>
          <input v-model.number="port" type="number" min="1" max="65535" class="text-input" placeholder="22" />
        </div>

        <input v-model="host" type="text" class="text-input" placeholder="Host / IP" required />
        <input v-model="username" type="text" class="text-input" placeholder="Username" required />

        <select v-model="authMode" class="text-input">
          <option value="agent">SSH Agent (ssh-agent)</option>
          <option value="key_path">Private Key Path (~/.ssh/...)</option>
        </select>

        <input
          v-if="authMode === 'key_path'"
          v-model="identityFilePath"
          type="text"
          class="text-input"
          placeholder="/Users/.../.ssh/id_ed25519"
          required
        />

        <input v-model="defaultRemotePath" type="text" class="text-input" placeholder="/var/www" />

        <label v-if="workspace.workspaceId" class="checkbox-row">
          <input v-model="bindToWorkspace" type="checkbox" />
          <span>Bind to {{ workspace.workspace?.name }}</span>
        </label>

        <button type="submit" class="action-btn">Save Server Profile</button>
      </form>

      <div v-if="servers.profiles.length === 0 && !showForm" class="empty">
        No server profiles yet. Add an SSH host (uses ssh-agent or local key path — secrets are never stored).
      </div>

      <div
        v-for="profile in servers.profiles"
        :key="profile.id"
        class="server-card"
        :class="{ active: profile.id === servers.selectedServerId }"
      >
        <div class="card-top">
          <span class="srv-name">{{ profile.name }}</span>
          <span class="env-badge" :class="profile.environment">{{ envLabel(profile.environment) }}</span>
        </div>
        <div class="srv-host">{{ profile.username }}@{{ profile.host }}:{{ profile.port }}</div>
        <div class="srv-actions">
          <button type="button" class="mini-btn" @click="servers.inspectServer(profile.id)">
            Inspect
          </button>
          <button type="button" class="mini-btn" @click="servers.launchSshTerminal(profile.id)">
            SSH Shell
          </button>
          <button type="button" class="mini-btn danger" @click="onRemoveProfile(profile.id, profile.name)">
            Delete
          </button>
        </div>
      </div>
    </div>
  </aside>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  width: 248px;
  min-width: 180px;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  overflow: hidden;
}

.panel-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 10px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.scroll-body {
  flex: 1;
  overflow-y: auto;
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.profile-form {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-elevated);
}

.row-two {
  display: grid;
  grid-template-columns: 1fr 72px;
  gap: 6px;
}

.text-input {
  width: 100%;
  min-width: 0;
  padding: 4px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  font-size: 12px;
}

.checkbox-row {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--text-secondary);
}

.action-btn {
  padding: 5px 8px;
  border: 1px solid var(--accent);
  border-radius: 4px;
  background: var(--accent);
  color: var(--on-accent);
  font-size: 11px;
  font-weight: 600;
  cursor: pointer;
}

.server-card {
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-elevated);
}

.server-card.active {
  background: var(--accent-muted);
  border-color: transparent;
}

.card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.srv-name {
  font-size: 12px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.env-badge {
  font-family: var(--font-mono);
  font-size: 9px;
  font-weight: 600;
  border: 1px solid var(--border-strong);
  border-radius: 3px;
  padding: 1px 5px;
}

.env-badge.production {
  border-color: var(--danger);
  color: var(--danger);
}

.env-badge.staging {
  border-color: var(--warn);
  color: var(--warn);
}

.env-badge.development {
  border-color: var(--ok);
  color: var(--ok);
}

.srv-host {
  margin-top: 3px;
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.srv-actions {
  margin-top: 7px;
  display: flex;
  gap: 5px;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  border-radius: 3px;
  padding: 2px 6px;
  font-size: 10px;
  cursor: pointer;
}

.mini-btn:hover {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.mini-btn.danger:hover {
  border-color: var(--danger);
  color: var(--danger);
}

.empty {
  padding: 8px;
  font-size: 12px;
  color: var(--text-muted);
  line-height: 1.5;
}
</style>
