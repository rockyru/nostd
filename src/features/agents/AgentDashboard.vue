<script setup lang="ts">
import { computed, ref } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import AgentDiagnosticsBox from './AgentDiagnosticsBox.vue';

const agents = useAgentsStore();
const promptText = ref('');

const sessionPermissions = computed(() =>
  agents.pendingPermissions.filter((p) => p.sessionId === agents.activeSessionId),
);

async function onSendPrompt(): Promise<void> {
  const text = promptText.value.trim();
  if (!text) return;
  promptText.value = '';
  await agents.sendPrompt(text);
}
</script>

<template>
  <div v-if="agents.activeSession" class="agent-dashboard">
    <header class="dash-header">
      <div class="title-block">
        <h2>{{ agents.activeSession.agentName ?? agents.activeSession.provider }}</h2>
        <span class="badge">{{ agents.activeSession.billingMode }}</span>
        <span
          class="badge"
          :class="
            agents.activeSession.state === 'ready'
              ? 'ok'
              : agents.activeSession.state === 'awaiting-approval'
                ? 'warn'
                : ''
          "
        >
          {{ agents.activeSession.state }}
        </span>
      </div>

      <div class="header-actions">
        <button type="button" class="btn" @click="agents.refreshActiveSession()">
          Refresh
        </button>
        <button
          type="button"
          class="btn danger-btn"
          @click="agents.closeSession(agents.activeSession.id)"
        >
          Close Session
        </button>
        <button type="button" class="btn" @click="agents.closeDashboard()">Hide</button>
      </div>
    </header>

    <div
      v-if="agents.activeSession.state === 'auth-required'"
      class="banner warn-banner"
    >
      Provider authentication required. Sign in with the official CLI (`agy`) and start a new session.
      No automatic metered API fallback is ever used.
    </div>

    <div v-if="agents.error" class="banner danger-banner">
      {{ agents.error }}
    </div>

    <div
      v-for="perm in sessionPermissions"
      :key="JSON.stringify(perm.requestId)"
      class="approval-card"
    >
      <div class="approval-info">
        <strong>Approval Required: {{ perm.toolName }}</strong>
        <span>{{ perm.title }}</span>
      </div>
      <div class="approval-actions">
        <button
          type="button"
          class="btn ok-btn"
          @click="agents.respondPermission(perm.sessionId, perm.requestId, 'allow-once')"
        >
          Allow Once
        </button>
        <button
          type="button"
          class="btn danger-btn"
          @click="agents.respondPermission(perm.sessionId, perm.requestId, 'deny')"
        >
          Deny
        </button>
      </div>
    </div>

    <div class="events-pane">
      <div v-if="!agents.activeDetail || agents.activeDetail.events.length === 0" class="empty">
        No ACP events yet. Send a prompt below or inspect session state.
      </div>
      <div
        v-for="ev in agents.activeDetail?.events ?? []"
        :key="ev.sequence"
        class="event-row"
      >
        <span class="mono-muted">#{{ ev.sequence }} {{ ev.method }}</span>
        <pre class="event-pre">{{ JSON.stringify(ev.payload, null, 2) }}</pre>
      </div>

      <div v-if="agents.activeDetail?.stderrPreview" class="stderr-box">
        <div class="mono-muted">Redacted stderr (bounded):</div>
        <pre class="event-pre">{{ agents.activeDetail.stderrPreview }}</pre>
      </div>
    </div>

    <form class="prompt-bar" @submit.prevent="onSendPrompt">
      <input
        v-model="promptText"
        type="text"
        class="prompt-input"
        placeholder="Send prompt to ACP session..."
        :disabled="agents.loading || agents.activeSession.state === 'auth-required'"
      />
      <button
        type="submit"
        class="btn"
        :disabled="agents.loading || !promptText.trim() || agents.activeSession.state === 'auth-required'"
      >
        {{ agents.loading ? 'Running...' : 'Send' }}
      </button>
    </form>

    <AgentDiagnosticsBox />
  </div>
</template>

<style scoped>
.agent-dashboard {
  flex: 1;
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--bg-canvas);
  color: var(--text-primary);
}

.dash-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 12px 16px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.title-block {
  display: flex;
  align-items: center;
  gap: 8px;
}

.title-block h2 {
  margin: 0;
  font-size: 15px;
}

.header-actions {
  display: flex;
  gap: 8px;
}

.banner {
  margin: 10px 16px 0;
  padding: 8px 12px;
  border-radius: 6px;
  font-size: 12px;
}

.warn-banner {
  border: 1px solid var(--warn);
  color: var(--warn);
}

.danger-banner {
  border: 1px solid var(--danger);
  color: var(--danger);
}

.approval-card {
  margin: 10px 16px 0;
  padding: 10px 12px;
  border: 1px solid var(--warn);
  border-radius: 6px;
  background: var(--bg-elevated);
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
}

.approval-info {
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
}

.approval-actions {
  display: flex;
  gap: 8px;
}

.events-pane {
  flex: 1;
  overflow-y: auto;
  padding: 12px 16px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.event-row,
.stderr-box {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  padding: 8px;
}

.event-pre {
  margin: 4px 0 0;
  font-family: var(--font-mono);
  font-size: 11px;
  white-space: pre-wrap;
  word-break: break-word;
}

.prompt-bar {
  display: flex;
  gap: 8px;
  padding: 10px 16px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.prompt-input {
  flex: 1;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  color: var(--text-primary);
  padding: 6px 10px;
  font-size: 12px;
}

.btn {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  padding: 5px 10px;
  font-size: 12px;
  cursor: pointer;
}

.ok-btn {
  border-color: var(--ok);
  color: var(--ok);
}

.danger-btn {
  border-color: var(--danger);
  color: var(--danger);
}

.badge {
  font-size: 10px;
  font-family: var(--font-mono);
  padding: 1px 5px;
  border-radius: 4px;
  border: 1px solid var(--border-strong);
}

.badge.ok {
  border-color: var(--ok);
  color: var(--ok);
}

.badge.warn {
  border-color: var(--warn);
  color: var(--warn);
}

.mono-muted {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}

.empty {
  color: var(--text-muted);
  font-size: 12px;
}
</style>
