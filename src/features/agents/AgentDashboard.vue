<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import type { AgentEvent } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import AgentDiagnosticsBox from './AgentDiagnosticsBox.vue';

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const promptText = ref('');
const showInspector = ref(true);
const showSlashMenu = ref(false);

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

const slashCommands = [
  {
    cmd: '/review',
    label: 'Review Diff',
    prompt: 'Review current git diff and summarize risks.',
  },
  {
    cmd: '/explain',
    label: 'Explain Active File',
    prompt: 'Explain the active file and suggest improvements.',
  },
  {
    cmd: '/inspect',
    label: 'Inspect Repo',
    prompt: 'Inspect the repository structure and recent errors.',
  },
  {
    cmd: '/fix',
    label: 'Fix Diagnostics',
    prompt: 'Analyze the current workspace errors and propose minimal fixes.',
  },
];

onMounted(() => {
  if (workspace.workspace && !workspace.gitSummary) {
    void workspace.refreshGit();
  }
});

function extractEventText(ev: AgentEvent): string | null {
  const payload = ev.payload;
  if (typeof payload === 'string') return payload;
  if (!payload || typeof payload !== 'object') return null;
  const obj = payload as Record<string, unknown>;
  for (const key of ['text', 'message', 'content', 'delta', 'prompt']) {
    if (typeof obj[key] === 'string' && obj[key].trim()) {
      return obj[key] as string;
    }
  }
  return null;
}

function eventSummaryTitle(ev: AgentEvent): string {
  const payload = ev.payload as Record<string, unknown> | null;
  if (payload && typeof payload === 'object') {
    const title = payload.title ?? payload.toolName ?? payload.name;
    if (typeof title === 'string' && title.trim()) {
      return title;
    }
  }
  return ev.method;
}

function isConversationalEvent(ev: AgentEvent): boolean {
  return extractEventText(ev) !== null;
}

function onPromptInput(): void {
  showSlashMenu.value = promptText.value === '/';
}

async function onSendPrompt(preset?: string): Promise<void> {
  const raw = (preset ?? promptText.value).trim();
  if (!raw || !workspace.workspace) return;

  const matchedSlash = slashCommands.find((item) => item.cmd === raw);
  const text = matchedSlash ? matchedSlash.prompt : raw;

  if (!preset) {
    promptText.value = '';
  }
  showSlashMenu.value = false;

  if (!agents.activeSession) {
    if (!acpProvider.value) return;
    await agents.startAcpSession(acpProvider.value.provider);
  }
  await agents.sendPrompt(text);
}

async function openFileInSplit(relativePath: string): Promise<void> {
  await workspace.openFile(relativePath);
  agents.splitEditor = true;
}

async function openChangeDiffInSplit(
  relativePath: string,
  staged: boolean,
  unstaged: boolean,
): Promise<void> {
  await workspace.openGitDiff(relativePath, staged && !unstaged);
  agents.splitEditor = true;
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
              : workspace.workspace?.name ?? 'nostd AI'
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
        <div class="mode-switch" role="group" aria-label="Workspace view mode">
          <button
            type="button"
            class="seg-btn"
            :class="{ active: !agents.splitEditor }"
            @click="agents.splitEditor = false"
          >
            Chat
          </button>
          <button
            type="button"
            class="seg-btn"
            :class="{ active: agents.splitEditor }"
            title="Show AI Chat and Monaco Editor side by side"
            @click="agents.splitEditor = true"
          >
            Split Editor
          </button>
        </div>

        <button
          type="button"
          class="btn"
          :class="{ toggled: showInspector }"
          title="Toggle Environment, Context & Changes sidebar"
          @click="showInspector = !showInspector"
        >
          Context
        </button>

        <button type="button" class="btn" @click="agents.startNewChat()">
          + New
        </button>

        <button
          v-if="agents.activeSession"
          type="button"
          class="btn danger-btn"
          @click="agents.closeSession(agents.activeSession.id)"
        >
          Close
        </button>

        <button
          type="button"
          class="btn"
          title="Switch to full Monaco Editor"
          @click="agents.closeDashboard()"
        >
          &lt;/&gt; Editor
        </button>
      </div>
    </header>

    <div class="dash-body">
      <div class="chat-pane">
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
              <h3>{{ workspace.workspace ? workspace.workspace.name : 'Ask nostd AI' }}</h3>
              <p class="welcome-sub">
                Claude-Code-style AI workspace paired with your project files and Monaco editor.
                <span v-if="!workspace.workspace">Open a project folder first to begin.</span>
                <span v-else-if="!acpProvider">
                  No `acp-v1` provider (`agy`) detected in allowlisted paths.
                </span>
              </p>
              <div class="quick-chips">
                <button
                  v-for="item in slashCommands"
                  :key="item.cmd"
                  type="button"
                  class="btn"
                  :disabled="!canSendPrompt"
                  @click="onSendPrompt(item.prompt)"
                >
                  {{ item.label }}
                </button>
              </div>
            </div>

            <div
              v-else-if="!agents.activeDetail || agents.activeDetail.events.length === 0"
              class="empty"
            >
              Session ready. Type a prompt below or use <code>/review</code>, <code>/explain</code>, <code>/inspect</code>.
            </div>

            <template v-for="ev in agents.activeDetail?.events ?? []" :key="ev.sequence">
              <div v-if="isConversationalEvent(ev)" class="chat-msg">
                <div class="msg-meta">
                  <span class="msg-role">{{ ev.method }}</span>
                  <span class="mono-muted">#{{ ev.sequence }}</span>
                </div>
                <div class="msg-text">{{ extractEventText(ev) }}</div>
              </div>

              <details v-else class="step-row">
                <summary class="step-summary">
                  <span class="step-title">{{ eventSummaryTitle(ev) }}</span>
                  <span class="mono-muted">#{{ ev.sequence }}</span>
                </summary>
                <pre class="event-pre">{{ JSON.stringify(ev.payload, null, 2) }}</pre>
              </details>
            </template>

            <div v-if="agents.activeDetail?.stderrPreview" class="stderr-box">
              <div class="mono-muted">Redacted stderr (bounded):</div>
              <pre class="event-pre">{{ agents.activeDetail.stderrPreview }}</pre>
            </div>
          </div>

          <div class="composer-wrap">
            <div v-if="showSlashMenu" class="slash-menu">
              <button
                v-for="item in slashCommands"
                :key="item.cmd"
                type="button"
                class="slash-item"
                @click="onSendPrompt(item.prompt)"
              >
                <span class="slash-cmd">{{ item.cmd }}</span>
                <span class="slash-label">{{ item.label }}</span>
              </button>
            </div>

            <form class="composer-box" @submit.prevent="onSendPrompt()">
              <textarea
                v-model="promptText"
                rows="2"
                class="composer-textarea"
                placeholder="Type / for commands or ask about this project..."
                :disabled="!canSendPrompt"
                @input="onPromptInput"
                @keydown.meta.enter="onSendPrompt()"
                @keydown.ctrl.enter="onSendPrompt()"
              />
              <div class="composer-footer">
                <div class="composer-meta">
                  <button
                    type="button"
                    class="plus-btn"
                    title="Quick slash commands"
                    @click="showSlashMenu = !showSlashMenu"
                  >
                    +
                  </button>
                  <button
                    v-if="workspace.activeTab"
                    type="button"
                    class="file-chip"
                    :title="`Open ${workspace.activeTab.relativePath} in Split Editor`"
                    @click="openFileInSplit(workspace.activeTab.relativePath)"
                  >
                    {{ workspace.activeTab.name }}
                  </button>
                </div>
                <div class="composer-actions">
                  <span class="mono-muted">
                    {{ agents.activeSession ? 'ACP Auto' : acpProvider ? 'Auto-starts ACP' : 'ACP unavailable' }}
                  </span>
                  <button
                    type="submit"
                    class="btn primary-send"
                    :disabled="!canSendPrompt || !promptText.trim()"
                    title="Send prompt (Cmd/Ctrl+Enter)"
                  >
                    {{ agents.loading ? '...' : '↑' }}
                  </button>
                </div>
              </div>
            </form>
          </div>

          <AgentDiagnosticsBox v-if="agents.activeSession" />
        </div>
      </div>

      <aside v-if="showInspector && !agents.splitEditor" class="inspector-rail">
        <section class="insp-section">
          <div class="insp-title">Environment</div>
          <div class="insp-row">
            <span class="insp-key">Host</span>
            <span class="insp-val">This computer</span>
          </div>
          <div v-if="workspace.workspace" class="insp-row">
            <span class="insp-key">Folder</span>
            <span class="insp-val mono" :title="workspace.workspace.canonicalPath">
              {{ workspace.workspace.name }}
            </span>
          </div>
          <div v-if="workspace.gitSummary?.isRepo" class="insp-row">
            <span class="insp-key">Branch</span>
            <span class="insp-val mono">{{ workspace.gitSummary.branch ?? 'detached' }}</span>
          </div>
          <div class="insp-row">
            <span class="insp-key">Provider</span>
            <span class="insp-val mono">
              {{ agents.activeSession?.provider ?? acpProvider?.provider ?? 'none' }}
            </span>
          </div>
        </section>

        <section class="insp-section">
          <div class="insp-title">Context ({{ workspace.openTabs.length }})</div>
          <div v-if="workspace.openTabs.length === 0" class="insp-empty">
            Click any file on the left to add context or edit.
          </div>
          <button
            v-for="tab in workspace.openTabs"
            :key="tab.relativePath"
            type="button"
            class="insp-link"
            :class="{ active: tab.relativePath === workspace.activeTabPath }"
            :title="`Open ${tab.relativePath} in Split Editor`"
            @click="openFileInSplit(tab.relativePath)"
          >
            <span class="insp-link-name">{{ tab.name }}</span>
            <span v-if="tab.dirty" class="dirty-dot">●</span>
          </button>
        </section>

        <section class="insp-section insp-changes">
          <div class="insp-title-row">
            <span class="insp-title">
              Changes ({{ workspace.gitSummary?.entries.length ?? 0 }})
            </span>
            <button
              type="button"
              class="mini-refresh"
              :disabled="!workspace.workspace || workspace.gitLoading"
              title="Refresh git changes"
              @click="workspace.refreshGit()"
            >
              ↻
            </button>
          </div>
          <div v-if="!workspace.gitSummary?.entries.length" class="insp-empty">
            Working tree clean.
          </div>
          <button
            v-for="entry in workspace.gitSummary?.entries ?? []"
            :key="entry.relativePath"
            type="button"
            class="insp-link"
            :title="`Inspect diff for ${entry.relativePath}`"
            @click="openChangeDiffInSplit(entry.relativePath, entry.staged, entry.unstaged)"
          >
            <span class="git-code">{{ entry.indexStatus }}{{ entry.worktreeStatus }}</span>
            <span class="insp-link-name mono">{{ entry.relativePath }}</span>
          </button>
        </section>
      </aside>
    </div>
  </div>
</template>

<style scoped>
.agent-dashboard {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  background: var(--bg-canvas);
  color: var(--text-primary);
}

.dash-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 10px 16px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.title-block {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.title-block h2 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.header-actions {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.mode-switch {
  display: inline-flex;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  overflow: hidden;
  background: var(--bg-canvas);
}

.seg-btn {
  border: none;
  background: transparent;
  color: var(--text-secondary);
  padding: 4px 10px;
  font-size: 11px;
  cursor: pointer;
}

.seg-btn.active {
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-weight: 600;
}

.dash-body {
  flex: 1;
  min-height: 0;
  display: flex;
  overflow: hidden;
}

.chat-pane {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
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

.events-pane {
  flex: 1;
  overflow-y: auto;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.welcome-card {
  margin: auto 0;
  padding: 28px 24px;
  border: 1px solid var(--border-subtle);
  border-radius: 12px;
  background: var(--bg-surface);
  text-align: center;
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 10px;
}

.welcome-card h3 {
  margin: 0;
  font-size: 17px;
  font-weight: 600;
}

.welcome-sub {
  margin: 0;
  font-size: 12px;
  color: var(--text-muted);
  max-width: 460px;
}

.quick-chips {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: 8px;
  margin-top: 6px;
}

.chat-msg {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 10px 12px;
  border-radius: 8px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
}

.msg-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
}

.msg-role {
  font-weight: 600;
  color: var(--text-secondary);
}

.msg-text {
  font-size: 13px;
  line-height: 1.55;
  white-space: pre-wrap;
  word-break: break-word;
}

.step-row {
  border-left: 2px solid var(--border-subtle);
  padding: 4px 10px;
}

.step-summary {
  display: flex;
  align-items: center;
  justify-content: space-between;
  cursor: pointer;
  font-size: 12px;
  color: var(--text-secondary);
}

.step-title {
  font-weight: 500;
}

.stderr-box {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  padding: 8px;
}

.event-pre {
  margin: 6px 0 0;
  font-family: var(--font-mono);
  font-size: 11px;
  white-space: pre-wrap;
  word-break: break-word;
}

.composer-wrap {
  position: relative;
  width: 100%;
  max-width: 680px;
  margin: 0 auto 8px;
  padding: 0 16px;
  box-sizing: border-box;
}

.slash-menu {
  margin-bottom: 6px;
  padding: 6px;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  background: var(--bg-elevated);
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.slash-item {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  text-align: left;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  padding: 6px 8px;
  font-size: 12px;
  cursor: pointer;
}

.slash-item:hover {
  background: var(--bg-hover);
}

.slash-cmd {
  font-family: var(--font-mono);
  color: var(--accent);
}

.slash-label {
  color: var(--text-secondary);
}

.composer-box {
  padding: 10px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 14px;
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  gap: 8px;
  box-shadow: 0 10px 26px rgba(0, 0, 0, 0.3);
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

.composer-meta,
.composer-actions {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.plus-btn {
  width: 24px;
  height: 24px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 14px;
  line-height: 1;
}

.file-chip {
  font-family: var(--font-mono);
  font-size: 11px;
  padding: 2px 8px;
  border-radius: 5px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  cursor: pointer;
}

.primary-send {
  min-width: 28px;
  height: 26px;
  padding: 0 10px;
  border-radius: 7px;
  background: var(--accent-muted);
  border-color: transparent;
  font-weight: 700;
}

.inspector-rail {
  width: 256px;
  flex-shrink: 0;
  border-left: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  overflow-y: auto;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.insp-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.insp-title-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
}

.insp-title {
  font-size: 11px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.insp-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
}

.insp-key {
  color: var(--text-muted);
}

.insp-val {
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.insp-val.mono,
.mono {
  font-family: var(--font-mono);
  font-size: 11px;
}

.insp-empty {
  font-size: 11px;
  color: var(--text-muted);
}

.insp-link {
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  text-align: left;
  border: 1px solid transparent;
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  padding: 5px 6px;
  font-size: 12px;
  cursor: pointer;
}

.insp-link:hover,
.insp-link.active {
  background: var(--bg-elevated);
  color: var(--text-primary);
}

.insp-link-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.git-code {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--warn);
  width: 18px;
  flex-shrink: 0;
}

.dirty-dot {
  color: var(--warn);
  font-size: 10px;
}

.mini-refresh {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 11px;
  padding: 1px 6px;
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

.btn {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  padding: 5px 10px;
  font-size: 12px;
  cursor: pointer;
}

.btn.toggled {
  border-color: var(--accent);
  color: var(--accent);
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
