<script setup lang="ts">
import { computed, ref } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import AgentDiagnosticsBox from './AgentDiagnosticsBox.vue';

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const promptText = ref('');

const acpProvider = computed(() =>
  agents.providers.find((p) => p.transport === 'acp-v1' && p.enabled),
);

const canSendPrompt = computed(() => {
  if (!workspace.workspace || agents.loading) return false;
  if (agents.activeSession) {
    return agents.activeSession.state !== 'auth-required';
  }
  return Boolean(acpProvider.value);
});

const sessionPermissions = computed(() =>
  agents.pendingPermissions.filter((p) => p.sessionId === agents.activeSessionId),
);

async function onSendPrompt(preset?: string): Promise<void> {
  const text = (preset ?? promptText.value).trim();
  if (!text || !workspace.workspace) return;
  if (!preset) {
    promptText.value = '';
  }
  if (!agents.activeSession) {
    if (!acpProvider.value) return;
    await agents.startAcpSession(acpProvider.value.provider);
  }
  await agents.sendPrompt(text);
}
</script>

<template>
  <div class="agent-dashboard">
    <header class="dash-header">
      <div class="title-block">
        <h2>
          {{
            agents.activeSession
              ? (agents.activeSession.agentName ?? agents.activeSession.provider)
              : 'nostd AI'
          }}
        </h2>
        <span v-if="agents.activeSession" class="badge">{{
          agents.activeSession.billingMode
        }}</span>
        <span
          v-if="agents.activeSession"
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
        <span v-else class="badge">
          {{ acpProvider ? 'acp-v1 ready' : 'cli not installed' }}
        </span>
      </div>

      <div class="header-actions">
        <button
          v-if="agents.activeSession"
          type="button"
          class="btn"
          @click="agents.refreshActiveSession()"
        >
          Refresh
        </button>
        <button
          v-if="agents.activeSession"
          type="button"
          class="btn danger-btn"
          @click="agents.closeSession(agents.activeSession.id)"
        >
          Close Session
        </button>
        <button type="button" class="btn" @click="agents.closeDashboard()">
          Back to Editor
        </button>
      </div>
    </header>

    <div class="center-column">
      <div
        v-if="agents.activeSession?.state === 'auth-required'"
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
        <div v-if="!agents.activeSession" class="welcome-card">
          <h3>Ask nostd AI about your workspace</h3>
          <p class="welcome-sub">
            Works directly in the center pane without opening the terminal drawer.
            <span v-if="!workspace.workspace">Open a project folder first to begin.</span>
            <span v-else-if="!acpProvider">
              No `acp-v1` provider (`agy`) detected in allowlisted paths.
            </span>
          </p>
          <div class="quick-chips">
            <button
              type="button"
              class="btn"
              :disabled="!canSendPrompt"
              @click="onSendPrompt('Review current git diff and summarize risks.')"
            >
              Review Diff
            </button>
            <button
              type="button"
              class="btn"
              :disabled="!canSendPrompt"
              @click="onSendPrompt('Inspect the repository structure and recent errors.')"
            >
              Inspect Repo
            </button>
            <button
              type="button"
              class="btn"
              :disabled="!canSendPrompt"
              @click="onSendPrompt('Explain the active file and suggest improvements.')"
            >
              Explain Active File
            </button>
          </div>
        </div>

        <div
          v-else-if="!agents.activeDetail || agents.activeDetail.events.length === 0"
          class="empty"
        >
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

      <form class="composer-box" @submit.prevent="onSendPrompt()">
        <textarea
          v-model="promptText"
          rows="2"
          class="composer-textarea"
          placeholder="Ask about this project (Cmd/Ctrl+Enter to send)..."
          :disabled="!canSendPrompt"
          @keydown.meta.enter="onSendPrompt()"
          @keydown.ctrl.enter="onSendPrompt()"
        />
        <div class="composer-footer">
          <div class="composer-meta">
            <span v-if="workspace.activeTab" class="file-chip" :title="workspace.activeTab.relativePath">
              {{ workspace.activeTab.name }}
            </span>
            <span class="mono-muted">
              {{ agents.activeSession ? 'ACP active' : acpProvider ? 'Auto-starts ACP' : 'ACP unavailable' }}
            </span>
          </div>
          <button
            type="submit"
            class="btn primary-send"
            :disabled="!canSendPrompt || !promptText.trim()"
            title="Send prompt"
          >
            {{ agents.loading ? '...' : '↑' }}
          </button>
        </div>
      </form>

      <AgentDiagnosticsBox v-if="agents.activeSession" />
    </div>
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

.center-column {
  flex: 1;
  min-height: 0;
  width: 100%;
  max-width: 780px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  padding-bottom: 14px;
}

.welcome-card {
  margin: auto 0;
  padding: 24px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
  text-align: center;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
}

.welcome-card h3 {
  margin: 0;
  font-size: 16px;
}

.welcome-sub {
  margin: 0;
  font-size: 12px;
  color: var(--text-muted);
}

.quick-chips {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 8px;
  margin-top: 4px;
}

.composer-box {
  width: 100%;
  max-width: 680px;
  margin: 0 auto 12px;
  padding: 10px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 12px;
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  gap: 8px;
  box-shadow: 0 8px 24px rgba(0, 0, 0, 0.28);
}

.composer-box:focus-within {
  border-color: var(--accent);
}

.composer-textarea {
  width: 100%;
  box-sizing: border-box;
  resize: none;
  border: none;
  outline: none;
  background: transparent;
  color: var(--text-primary);
  font-size: 13px;
  font-family: inherit;
  line-height: 1.45;
}

.composer-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.composer-meta {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.file-chip {
  font-family: var(--font-mono);
  font-size: 11px;
  padding: 2px 7px;
  border-radius: 5px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.primary-send {
  min-width: 28px;
  height: 26px;
  padding: 0 10px;
  border-radius: 6px;
  background: var(--accent-muted);
  border-color: transparent;
  font-weight: 700;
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
