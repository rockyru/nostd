<script setup lang="ts">
import { onMounted } from 'vue';
import type { ProviderDescriptor } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';

const agents = useAgentsStore();
const workspace = useWorkspaceStore();

onMounted(() => {
  if (agents.providers.length === 0) {
    void agents.refreshProviders();
  }
});

function onLaunchProvider(desc: ProviderDescriptor): void {
  if (!desc.enabled) return;
  if (desc.transport === 'acp-v1') {
    void agents.startAcpSession(desc.provider);
  } else if (desc.transport === 'interactive-pty') {
    agents.launchInteractivePtyProvider(desc.provider);
  }
}
</script>

<template>
  <aside class="panel">
    <div class="panel-header">
      <span>AI AGENTS</span>
      <button type="button" class="mini-btn" @click="agents.refreshProviders()">
        Refresh
      </button>
    </div>

    <div class="scroll-body">
      <div v-if="agents.error" class="error-box">
        {{ agents.error }}
      </div>

      <div class="section-label">PROVIDERS</div>
      <div v-for="p in agents.providers" :key="p.provider" class="card">
        <div class="card-top">
          <strong>{{ p.displayName }}</strong>
          <span class="badge" :class="p.enabled ? 'ok' : 'warn'">
            {{ p.enabled ? 'READY' : 'DISABLED' }}
          </span>
        </div>

        <div class="meta-row">
          <span class="mono-muted">{{ p.transport }}</span>
          <span class="mono-muted">{{ p.billingMode }}</span>
        </div>

        <p v-if="p.disabledReason" class="hint warn-text">
          {{ p.disabledReason }}
        </p>
        <p class="hint">{{ p.complianceNote }}</p>

        <button
          type="button"
          class="primary-btn"
          :disabled="!p.enabled || !workspace.workspace || agents.loading"
          :title="p.disabledReason ?? 'Start session in workspace'"
          @click="onLaunchProvider(p)"
        >
          {{
            p.transport === 'acp-v1'
              ? 'Start ACP Session'
              : p.transport === 'interactive-pty'
                ? 'Open Interactive PTY'
                : 'Disabled'
          }}
        </button>
      </div>

      <div v-if="agents.sessions.length > 0" class="section-label">ACP SESSIONS</div>
      <div
        v-for="s in agents.sessions"
        :key="s.id"
        class="card session-card"
        :class="{ active: s.id === agents.activeSessionId && agents.showDashboard }"
        @click="agents.openSession(s.id)"
      >
        <div class="card-top">
          <span class="mono">{{ s.agentName ?? s.provider }}</span>
          <span class="badge" :class="s.state === 'ready' ? 'ok' : s.state === 'awaiting-approval' ? 'warn' : ''">
            {{ s.state }}
          </span>
        </div>
        <div class="meta-row">
          <span class="mono-muted">{{ s.id.slice(0, 8) }}</span>
          <button
            type="button"
            class="mini-btn"
            @click.stop="agents.closeSession(s.id)"
          >
            Close
          </button>
        </div>
      </div>
    </div>
  </aside>
</template>

<style scoped>
.panel {
  width: 270px;
  min-width: 240px;
  display: flex;
  flex-direction: column;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.panel-header {
  height: 32px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 10px;
  font-size: 11px;
  letter-spacing: 0.08em;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
}

.scroll-body {
  flex: 1;
  overflow-y: auto;
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.section-label {
  font-size: 10px;
  letter-spacing: 0.08em;
  color: var(--text-muted);
  margin-top: 4px;
}

.card {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.session-card {
  cursor: pointer;
}

.session-card.active {
  background: var(--accent-muted);
  border-color: transparent;
}

.card-top,
.meta-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  font-size: 12px;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: transparent;
  color: var(--text-secondary);
  padding: 2px 7px;
  font-size: 11px;
  cursor: pointer;
}

.primary-btn {
  border: 1px solid var(--accent);
  border-radius: 4px;
  background: var(--accent);
  color: var(--on-accent);
  padding: 5px 8px;
  font-size: 11px;
  font-weight: 600;
  cursor: pointer;
}

.primary-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
  border-color: var(--border-subtle);
  background: var(--bg-canvas);
  color: var(--text-muted);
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

.mono {
  font-family: var(--font-mono);
}

.mono-muted {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}

.hint {
  margin: 0;
  font-size: 11px;
  color: var(--text-muted);
  line-height: 1.35;
}

.warn-text {
  color: var(--warn);
}

.error-box {
  border: 1px solid var(--danger);
  border-radius: 6px;
  padding: 8px;
  font-size: 11px;
  color: var(--danger);
  word-break: break-word;
}
</style>
