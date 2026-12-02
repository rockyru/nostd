<script setup lang="ts">
// Remote session control (ADR 0004): follow chats from a paired phone.
import { computed, onMounted, onUnmounted, ref } from 'vue';
import type { UnlistenFn } from '@tauri-apps/api/event';
import {
  formatIpcError,
  onRemoteAudit,
  onRemotePaired,
  remoteCancelPairing,
  remoteDetectTailscale,
  remoteGetStatus,
  remoteRevokeDevice,
  remoteSetDeviceScope,
  remoteSetEnabled,
  remoteStartPairing,
  remoteUpdateSettings,
} from '../../ipc/client';
import type { RemotePairingTicket, RemoteStatus } from '../../ipc/types';
import { formatCountdown, formatLastSeen, formatRemoteAction } from '../../utils/remoteControl';

const status = ref<RemoteStatus | null>(null);
const error = ref<string | null>(null);
const notice = ref<string | null>(null);
const busy = ref(false);

const portInput = ref('');
const urlInput = ref('');
const detecting = ref(false);

const ticket = ref<RemotePairingTicket | null>(null);
const remainingMs = ref(0);
const confirmRemove = ref<string | null>(null);
const now = ref(Date.now());

let countdown: ReturnType<typeof setInterval> | null = null;
let unlisten: UnlistenFn | null = null;
let unlistenAudit: UnlistenFn | null = null;

const running = computed(() => status.value?.listeningPort != null);
const dirty = computed(() => {
  const s = status.value?.settings;
  if (!s) return false;
  return portInput.value.trim() !== String(s.port) || urlInput.value.trim() !== (s.publicUrl ?? '');
});

function apply(next: RemoteStatus): void {
  status.value = next;
  now.value = Date.now();
  portInput.value = String(next.settings.port);
  urlInput.value = next.settings.publicUrl ?? '';
}

async function run(action: () => Promise<void>): Promise<void> {
  busy.value = true;
  error.value = null;
  try {
    await action();
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

async function refresh(): Promise<void> {
  await run(async () => apply(await remoteGetStatus()));
}

async function toggle(ev: Event): Promise<void> {
  const enabled = (ev.target as HTMLInputElement).checked;
  if (!enabled) stopPairingView();
  await run(async () => apply(await remoteSetEnabled(enabled)));
  // The checkbox follows the saved state even when starting failed.
  (ev.target as HTMLInputElement).checked = status.value?.settings.enabled ?? false;
}

async function save(): Promise<void> {
  const port = Number(portInput.value.trim());
  if (!Number.isInteger(port) || port < 1024 || port > 65535) {
    error.value = 'Port must be a number between 1024 and 65535.';
    return;
  }
  const url = urlInput.value.trim();
  await run(async () => apply(await remoteUpdateSettings(port, url === '' ? null : url)));
}

async function detect(): Promise<void> {
  detecting.value = true;
  error.value = null;
  try {
    const url = await remoteDetectTailscale();
    if (url) {
      urlInput.value = url;
      notice.value = 'Found your Tailscale name. Save to use it.';
    } else {
      notice.value = 'Tailscale is not installed or not running on this Mac.';
    }
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    detecting.value = false;
  }
}

async function copyCommand(): Promise<void> {
  const cmd = status.value?.serveCommand;
  if (!cmd) return;
  try {
    await navigator.clipboard.writeText(cmd);
    notice.value = 'Command copied. Run it once in a terminal.';
  } catch {
    notice.value = 'Clipboard unavailable; select the command and copy it.';
  }
}

function stopPairingView(): void {
  ticket.value = null;
  if (countdown) clearInterval(countdown);
  countdown = null;
}

async function startPairing(): Promise<void> {
  notice.value = null;
  await run(async () => {
    const t = await remoteStartPairing();
    ticket.value = t;
    if (status.value && !status.value.settings.publicUrl) {
      // The backend found and saved this Mac's Tailscale name.
      status.value = { ...status.value, settings: { ...status.value.settings, publicUrl: t.publicUrl } };
      urlInput.value = t.publicUrl;
      notice.value = `Using your Tailscale name ${t.publicUrl}.`;
    }
    const deadline = Date.now() + t.expiresInMs;
    remainingMs.value = t.expiresInMs;
    if (countdown) clearInterval(countdown);
    countdown = setInterval(() => {
      remainingMs.value = Math.max(0, deadline - Date.now());
      if (remainingMs.value === 0) {
        stopPairingView();
        notice.value = 'Pairing code expired.';
      }
    }, 1000);
  });
}

async function cancelPairing(): Promise<void> {
  stopPairingView();
  await run(() => remoteCancelPairing());
}

async function revoke(id: string): Promise<void> {
  confirmRemove.value = null;
  await run(async () => apply(await remoteRevokeDevice(id)));
}

async function setControl(id: string, control: boolean): Promise<void> {
  await run(async () => apply(await remoteSetDeviceScope(id, control ? 'control' : 'view')));
}

onMounted(async () => {
  await refresh();
  unlisten = await onRemotePaired((device) => {
    stopPairingView();
    notice.value = `${device.name} is paired (view only).`;
    void refresh();
  });
  unlistenAudit = await onRemoteAudit(() => {
    if (!busy.value) void refresh();
  });
});

onUnmounted(() => {
  stopPairingView();
  unlisten?.();
  unlistenAudit?.();
  if (ticket.value) void remoteCancelPairing();
});
</script>

<template>
  <section class="section" data-testid="remote-control-card">
    <div class="header-row">
      <span class="section-title">Remote control</span>
      <span class="state" :class="{ on: running }">{{ running ? 'on' : 'off' }}</span>
    </div>
    <p class="muted">
      Follow chats from your phone. Each chat stays hidden until you choose
      <strong>Share to Phone</strong> in its ⋯ menu. nostd listens only on this Mac; you publish it
      to your own devices with Tailscale. Works while this Mac is awake.
    </p>

    <label class="toggle">
      <input
        type="checkbox"
        data-testid="remote-enabled"
        :checked="status?.settings.enabled ?? false"
        :disabled="busy || !status"
        @change="toggle"
      />
      <span>Allow paired phones to follow shared chats</span>
    </label>
    <div v-if="status?.settings.enabled && running" class="repo-meta">
      Listening on 127.0.0.1:{{ status.listeningPort }}
    </div>
    <div v-else-if="status?.settings.enabled" class="warn-line">
      Enabled but not running. Change the port and save, or turn it off and on.
    </div>

    <template v-if="status">
      <div class="field-row">
        <label class="field">
          <span>Port</span>
          <input v-model="portInput" inputmode="numeric" maxlength="5" aria-label="Remote control port" />
        </label>
        <label class="field grow">
          <span>Phone address</span>
          <input
            v-model="urlInput"
            placeholder="https://my-mac.tailnet.ts.net"
            spellcheck="false"
            aria-label="Phone address (HTTPS URL)"
          />
        </label>
      </div>
      <div class="repo-actions">
        <button type="button" class="mini-btn" :disabled="detecting" @click="detect">
          {{ detecting ? 'Checking…' : 'Find Tailscale name' }}
        </button>
        <button type="button" class="mini-btn" :disabled="busy || !dirty" @click="save">Save</button>
      </div>

      <div class="repo-row">
        <span class="repo-name">1. Publish to your tailnet (once)</span>
        <code class="cmd" tabindex="0" aria-label="Tailscale serve command">{{ status.serveCommand }}</code>
        <div class="repo-actions">
          <button type="button" class="mini-btn" @click="copyCommand">Copy</button>
        </div>
        <div class="repo-meta">
          Install Tailscale on this Mac and your phone with the same account. Only your devices can
          open the address.
        </div>
      </div>

      <div class="repo-row">
        <span class="repo-name">2. Pair a phone</span>
        <template v-if="ticket">
          <!-- eslint-disable-next-line vue/no-v-html -- SVG generated by the qrcode crate from a validated URL -->
          <div class="qr" aria-label="Pairing QR code" v-html="ticket.qrSvg" />
          <div class="code" data-testid="remote-pair-code">{{ ticket.code }}</div>
          <div class="repo-meta">
            Scan with the phone camera, or open {{ ticket.publicUrl }} and type the code. Expires in
            {{ formatCountdown(remainingMs) }}.
          </div>
          <div class="repo-actions">
            <button type="button" class="mini-btn" @click="cancelPairing">Cancel</button>
          </div>
        </template>
        <div v-else class="repo-actions">
          <button
            type="button"
            class="mini-btn"
            data-testid="remote-pair"
            :disabled="busy || !running"
            @click="startPairing"
          >
            Pair a phone
          </button>
        </div>
      </div>

      <div class="repo-row">
        <span class="repo-name">Paired devices</span>
        <div v-if="status.devices.length === 0" class="repo-meta">None yet.</div>
        <div v-for="d in status.devices" :key="d.id" class="device">
          <div class="device-top">
            <span class="device-name">{{ d.name }}</span>
            <span class="state">{{ d.scope === 'control' ? 'control' : 'view only' }}</span>
          </div>
          <div class="repo-meta">Last seen {{ formatLastSeen(d.lastSeenMs, now) }}</div>
          <label class="toggle small">
            <input
              type="checkbox"
              :data-testid="`remote-control-${d.id}`"
              :checked="d.scope === 'control'"
              :disabled="busy"
              @change="setControl(d.id, ($event.target as HTMLInputElement).checked)"
            />
            <span>Can send messages, stop turns and approve tool calls in shared chats</span>
          </label>
          <div class="repo-actions">
            <button
              v-if="confirmRemove !== d.id"
              type="button"
              class="mini-btn danger"
              :aria-label="`Remove ${d.name}`"
              @click="confirmRemove = d.id"
            >
              Remove
            </button>
            <template v-else>
              <button type="button" class="mini-btn danger" @click="revoke(d.id)">Remove now</button>
              <button type="button" class="mini-btn" @click="confirmRemove = null">Keep</button>
            </template>
          </div>
        </div>
      </div>

      <div v-if="status.recentActions.length > 0" class="repo-row" data-testid="remote-actions">
        <span class="repo-name">Recent phone actions</span>
        <div v-for="a in status.recentActions" :key="a.id" class="action-row">
          <span class="action-what">{{ formatRemoteAction(a) }}</span>
          <span class="repo-meta">{{ a.deviceName }} · {{ formatLastSeen(a.createdMs, now) }}</span>
        </div>
      </div>
    </template>

    <div v-if="notice" class="repo-msg" role="status">{{ notice }}</div>
    <div v-if="error" class="err-line" role="alert">{{ error }}</div>
  </section>
</template>

<style scoped>
.section {
  padding: 10px;
  border-bottom: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.header-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.section-title {
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.05em;
  color: var(--text-muted);
}

.muted {
  margin: 0;
  font-size: 11px;
  color: var(--text-muted);
}

.state {
  flex-shrink: 0;
  font-size: 10px;
  color: var(--text-secondary);
}

.state.on {
  color: var(--success, var(--accent));
}

.toggle {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-primary);
}

.toggle.small {
  align-items: flex-start;
  font-size: 11px;
  color: var(--text-secondary);
}

.action-row {
  display: flex;
  flex-direction: column;
  gap: 1px;
  padding: 2px 0;
  min-width: 0;
}

.action-what {
  font-size: 11px;
  color: var(--text-primary);
  overflow-wrap: anywhere;
}

.field-row {
  display: flex;
  gap: 6px;
}

.field {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 10px;
  color: var(--text-muted);
  width: 64px;
}

.field.grow {
  flex: 1;
  width: auto;
  min-width: 0;
}

.field input {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  border-radius: 3px;
  padding: 3px 5px;
  font-size: 11px;
  font-family: var(--font-mono);
  min-width: 0;
}

.repo-row {
  padding: 6px 2px;
  border-top: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.repo-name {
  font-size: 12px;
  color: var(--text-primary);
}

.repo-meta {
  font-size: 10px;
  font-family: var(--font-mono);
  color: var(--text-muted);
  overflow-wrap: anywhere;
}

.repo-msg {
  font-size: 10px;
  color: var(--text-secondary);
  overflow-wrap: anywhere;
}

.err-line {
  font-size: 11px;
  color: var(--danger);
  overflow-wrap: anywhere;
}

.warn-line {
  font-size: 11px;
  color: var(--warn);
}

.cmd {
  display: block;
  padding: 4px 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  background: var(--bg-base, var(--bg-surface));
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-primary);
  overflow-wrap: anywhere;
  user-select: all;
}

.qr {
  align-self: center;
  width: 180px;
  max-width: 100%;
  background: #fff;
  border-radius: 6px;
  line-height: 0;
}

.qr :deep(svg) {
  width: 100%;
  height: auto;
}

.code {
  align-self: center;
  font-family: var(--font-mono);
  font-size: 20px;
  letter-spacing: 0.25em;
  color: var(--text-primary);
}

.device {
  display: flex;
  flex-direction: column;
  gap: 3px;
  padding: 4px 0;
}

.device-top {
  display: flex;
  justify-content: space-between;
  gap: 6px;
}

.device-name {
  font-size: 12px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.repo-actions {
  display: flex;
  gap: 5px;
  flex-wrap: wrap;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  border-radius: 3px;
  padding: 1px 6px;
  font-size: 10px;
  cursor: pointer;
}

.mini-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.mini-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.mini-btn.danger:hover:not(:disabled) {
  color: var(--danger);
}
</style>
