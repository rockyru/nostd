<script setup lang="ts">
import { computed, ref } from 'vue';
import type { InfraActionRequest, ServerProfile } from '../../ipc/types';
import { useServersStore } from '../../stores/servers';

const props = defineProps<{
  profile: ServerProfile;
}>();

const servers = useServersStore();

const snapshot = computed(() => servers.infraByServer[props.profile.id]);
const auditLogs = computed(() => servers.infraAuditByServer[props.profile.id] ?? []);

const pendingAction = ref<{
  category: InfraActionRequest['category'];
  action: string;
  target: string;
  destructive: boolean;
  note: string;
} | null>(null);

const approveAction = ref(false);
const confirmProduction = ref(false);
const confirmDestructive = ref(false);
const firewallPortInput = ref('443/tcp');
const activeLogLabel = ref<string | null>(null);

function requestAction(
  category: InfraActionRequest['category'],
  action: string,
  target: string,
  destructive: boolean,
  note: string,
): void {
  pendingAction.value = { category, action, target, destructive, note };
  approveAction.value = false;
  confirmProduction.value = false;
  confirmDestructive.value = false;
}

async function confirmAndExecute(): Promise<void> {
  if (!pendingAction.value) return;
  const req: InfraActionRequest = {
    serverId: props.profile.id,
    category: pendingAction.value.category,
    action: pendingAction.value.action,
    target: pendingAction.value.target,
    approvedByUser: approveAction.value,
    productionConfirmed: confirmProduction.value,
    destructiveConfirmed: confirmDestructive.value,
  };
  const outcome = await servers.runInfraAction(req);
  if (outcome) {
    pendingAction.value = null;
  }
}

async function viewLogs(kind: 'systemd' | 'docker', target: string): Promise<void> {
  activeLogLabel.value = `${kind}:${target}`;
  await servers.fetchInfraLogs(props.profile.id, kind, target, 120);
}
</script>

<template>
  <div class="card full-span">
    <div class="card-head">
      <h3>Infrastructure &amp; Operations (Read-Only Default)</h3>
      <div class="card-actions">
        <button
          type="button"
          class="mini-btn"
          :disabled="servers.loading"
          @click="servers.refreshInfra(props.profile.id)"
        >
          Inspect Infra
        </button>
      </div>
    </div>

    <div v-if="pendingAction" class="gate-box">
      <div class="gate-title">
        Guarded Operation: <code>{{ pendingAction.category }}:{{ pendingAction.action }}</code> on
        <code>{{ pendingAction.target }}</code>
      </div>
      <div class="muted">{{ pendingAction.note }}</div>
      <label class="gate-check">
        <input v-model="approveAction" type="checkbox" />
        <span>Approve this {{ pendingAction.category }} operation</span>
      </label>
      <label v-if="props.profile.environment === 'production'" class="gate-check">
        <input v-model="confirmProduction" type="checkbox" />
        <span>Confirm PRODUCTION target ({{ props.profile.name }})</span>
      </label>
      <label v-if="pendingAction.destructive" class="gate-check danger-text">
        <input v-model="confirmDestructive" type="checkbox" />
        <span>Confirm DESTRUCTIVE action (may interrupt service or remove state)</span>
      </label>
      <div class="card-actions">
        <button
          type="button"
          class="mini-btn accent"
          :disabled="
            servers.loading ||
            !approveAction ||
            (props.profile.environment === 'production' && !confirmProduction) ||
            (pendingAction.destructive && !confirmDestructive)
          "
          @click="confirmAndExecute"
        >
          Execute Approved Action
        </button>
        <button type="button" class="mini-btn" @click="pendingAction = null">Cancel</button>
      </div>
    </div>

    <div v-if="!snapshot" class="muted">
      Click <strong>Inspect Infra</strong> to run read-only discovery for systemd, Nginx, SSL, Docker, cron, databases, and firewall.
    </div>

    <div v-else class="infra-grid">
      <!-- systemd -->
      <div class="subcard">
        <div class="subhead">systemd Services ({{ snapshot.systemd.length }})</div>
        <div v-if="snapshot.systemd.length === 0" class="muted">No systemd units detected.</div>
        <div v-else class="item-list">
          <div v-for="u in snapshot.systemd.slice(0, 12)" :key="u.unit" class="item-row">
            <div class="item-main">
              <strong>{{ u.unit }}</strong>
              <span class="badge">{{ u.active }}/{{ u.sub }}</span>
            </div>
            <div class="item-actions">
              <button type="button" class="tiny-btn" @click="viewLogs('systemd', u.unit)">Logs</button>
              <button
                type="button"
                class="tiny-btn"
                @click="requestAction('systemd', 'restart', u.unit, false, 'Uses allowlisted sudo -n systemctl restart.')"
              >
                Restart
              </button>
              <button
                type="button"
                class="tiny-btn danger"
                @click="requestAction('systemd', 'stop', u.unit, true, 'Stops the systemd service on remote host.')"
              >
                Stop
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Nginx & SSL -->
      <div class="subcard">
        <div class="subhead">Nginx &amp; SSL</div>
        <div class="kv-mini">
          <div>Nginx: {{ snapshot.nginx.installed ? snapshot.nginx.version ?? 'installed' : 'not installed' }}</div>
          <div v-if="snapshot.nginx.installed">
            Config: <strong>{{ snapshot.nginx.configValid ? 'VALID' : 'CHECK FAILED' }}</strong>
          </div>
          <div v-if="snapshot.nginx.enabledSites.length > 0">
            Sites: {{ snapshot.nginx.enabledSites.join(', ') }}
          </div>
        </div>
        <div class="item-actions">
          <button
            v-if="snapshot.nginx.installed"
            type="button"
            class="tiny-btn"
            @click="requestAction('nginx', 'validate_reload', 'nginx', false, 'Backs up /etc/nginx/nginx.conf, runs nginx -t, and reloads only if valid.')"
          >
            Backup + Validate + Reload
          </button>
          <button
            type="button"
            class="tiny-btn"
            @click="requestAction('ssl', 'renew_dry_run', 'certbot', false, 'Runs certbot renew --dry-run (safe check).')"
          >
            SSL Dry-Run
          </button>
          <button
            type="button"
            class="tiny-btn"
            @click="requestAction('ssl', 'renew', 'certbot', false, 'Explicitly runs certbot renew.')"
          >
            SSL Renew
          </button>
        </div>
        <div v-if="snapshot.sslCerts.length > 0" class="item-list">
          <div v-for="c in snapshot.sslCerts" :key="c.certName" class="item-row">
            <span><strong>{{ c.certName }}</strong> · {{ c.expiry }}</span>
          </div>
        </div>
      </div>

      <!-- Docker -->
      <div class="subcard">
        <div class="subhead">Docker Containers ({{ snapshot.docker.length }})</div>
        <div v-if="snapshot.docker.length === 0" class="muted">No Docker containers found.</div>
        <div v-else class="item-list">
          <div v-for="d in snapshot.docker" :key="d.id" class="item-row">
            <div class="item-main">
              <strong>{{ d.name }}</strong>
              <span class="badge">{{ d.state }}</span>
            </div>
            <div class="item-actions">
              <button type="button" class="tiny-btn" @click="viewLogs('docker', d.id)">Logs</button>
              <button
                type="button"
                class="tiny-btn"
                @click="requestAction('docker', 'restart', d.id, false, 'Restarts Docker container.')"
              >
                Restart
              </button>
              <button
                type="button"
                class="tiny-btn danger"
                @click="requestAction('docker', 'remove', d.id, true, 'Force-removes container (docker rm -f).')"
              >
                Remove
              </button>
            </div>
          </div>
        </div>
      </div>

      <!-- Cron, DB, Firewall -->
      <div class="subcard">
        <div class="subhead">Cron, Databases &amp; Firewall</div>
        <div class="kv-mini">
          <div>Cron jobs: {{ snapshot.cronJobs.length }}</div>
          <div>
            Databases:
            {{ snapshot.databases.length > 0 ? snapshot.databases.map((db) => db.engine).join(', ') : 'none detected' }}
          </div>
          <div>
            Firewall ({{ snapshot.firewall.backend }}):
            <strong>{{ snapshot.firewall.active ? 'ACTIVE' : 'inactive / unprivileged' }}</strong>
          </div>
        </div>
        <div class="fw-row">
          <input v-model="firewallPortInput" type="text" class="text-input" placeholder="443/tcp" />
          <button
            type="button"
            class="tiny-btn"
            @click="requestAction('firewall', 'allow', firewallPortInput, false, 'Backs up UFW rules and allows port.')"
          >
            Allow
          </button>
          <button
            type="button"
            class="tiny-btn danger"
            @click="requestAction('firewall', 'deny', firewallPortInput, true, 'Backs up UFW rules and denies port.')"
          >
            Deny
          </button>
        </div>
      </div>
    </div>

    <div v-if="servers.infraLogsOutput" class="log-viewer">
      <div class="subhead">Logs: {{ activeLogLabel }}</div>
      <pre class="log-pre">{{ servers.infraLogsOutput }}</pre>
    </div>

    <div v-if="auditLogs.length > 0" class="audit-section">
      <div class="subhead">Infrastructure Audit Trail</div>
      <div class="item-list">
        <div v-for="a in auditLogs.slice(0, 8)" :key="a.id" class="item-row">
          <span>
            <code>{{ a.category }}:{{ a.action }}</code> ({{ a.target }}) ·
            <strong>{{ a.status }}</strong>
            <span v-if="a.backupPath"> · backup: <code>{{ a.backupPath }}</code></span>
          </span>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.infra-grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
  gap: 10px;
}

.subcard {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  background: var(--bg-app);
}

.subhead {
  font-size: 11px;
  font-weight: 700;
  text-transform: uppercase;
  color: var(--text-muted);
}

.item-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.item-row {
  display: flex;
  justify-content: space-between;
  align-items: center;
  gap: 8px;
  font-size: 12px;
  flex-wrap: wrap;
}

.item-main {
  display: flex;
  align-items: center;
  gap: 6px;
}

.badge {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--bg-hover);
  color: var(--text-muted);
}

.item-actions {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}

.tiny-btn {
  padding: 2px 7px;
  border-radius: 4px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11px;
  cursor: pointer;
}

.tiny-btn.danger {
  color: var(--danger);
}

.gate-box {
  border: 1px solid var(--border-subtle);
  background: var(--bg-app);
  border-radius: 6px;
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 12px;
}

.gate-title {
  font-weight: 600;
}

.gate-check {
  display: flex;
  align-items: center;
  gap: 6px;
}

.danger-text {
  color: var(--danger);
}

.kv-mini {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 12px;
}

.fw-row {
  display: flex;
  gap: 6px;
  align-items: center;
}

.log-viewer {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.log-pre {
  margin: 0;
  max-height: 200px;
  overflow: auto;
  padding: 8px;
  border-radius: 4px;
  background: var(--bg-app);
  border: 1px solid var(--border-subtle);
  font-family: var(--font-mono);
  font-size: 11px;
}

.audit-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
</style>
