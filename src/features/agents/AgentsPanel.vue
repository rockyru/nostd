<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import type { PromptAttachment, ProviderDescriptor } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import { attachmentSrc, isImageAttachment } from '../../utils/attachments';
import { useChatAttachments } from './useChatAttachments';
import AttachmentViewer from './AttachmentViewer.vue';

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const quickPrompt = ref('');
const attachInputRef = ref<HTMLInputElement | null>(null);
const {
  attachments,
  notice: attachNotice,
  dragDepth,
  onFilesSelected,
  onDragEnter,
  onDragOver,
  onDragLeave,
  onDrop,
  remove: removeAttachment,
  clear: clearAttachments,
  buildPrompt,
} = useChatAttachments();
const viewingAttachment = ref<PromptAttachment | null>(null);

const promptEnabled = computed(
  () => !!workspace.workspace && canDirectPrompt.value && !agents.loading,
);

const canDirectPrompt = computed(() => {
  if (agents.activeSession) return true;
  return agents.providers.some((p) => p.transport === 'acp-v1' && p.enabled);
});

const latestReply = computed(() => {
  const events = agents.activeDetail?.events ?? [];
  if (events.length === 0) return null;
  const last = events[events.length - 1];
  return {
    role: last.method,
    text:
      typeof last.payload === 'string' ? last.payload : JSON.stringify(last.payload, null, 2),
  };
});

onMounted(() => {
  if (agents.providers.length === 0) {
    void agents.refreshProviders();
  }
  if (workspace.workspace) {
    void agents.loadSavedConversations();
  }
});

/** Saved conversations that aren't already open as live sessions. */
const resumableConversations = computed(() =>
  agents.savedConversations.filter((c) => !agents.sessions.some((s) => s.id === c.id)),
);

function providerLabel(provider: string): string {
  if (provider === 'claude-terminal') return 'Claude Code';
  if (provider === 'antigravity') return 'Antigravity';
  return provider;
}

function relativeTime(ms: number): string {
  const diff = Date.now() - ms;
  const mins = Math.round(diff / 60_000);
  if (mins < 1) return 'just now';
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.round(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.round(hours / 24);
  if (days < 30) return `${days}d ago`;
  return new Date(ms).toLocaleDateString();
}

function onLaunchProvider(desc: ProviderDescriptor): void {
  if (!desc.enabled) return;
  if (desc.transport === 'acp-v1') {
    void agents.startAcpSession(desc.provider);
  } else if (desc.transport === 'interactive-pty') {
    agents.launchInteractivePtyProvider(desc.provider);
  }
}

async function onSendDirectPrompt(preset?: string): Promise<void> {
  const raw = (preset ?? quickPrompt.value).trim();
  if (!raw || !workspace.workspace) return;
  // Presets (Review Diff / Inspect Repo) leave pending attachments untouched.
  const { text, binary } = preset ? { text: raw, binary: [] } : buildPrompt(raw);
  if (!preset) {
    quickPrompt.value = '';
    clearAttachments();
  }
  if (!agents.activeSession) {
    const acp = agents.providers.find((p) => p.transport === 'acp-v1' && p.enabled);
    if (!acp) return;
    await agents.startAcpSession(acp.provider);
  }
  await agents.sendPrompt(text, binary);
}

function onPanelDrop(ev: DragEvent): void {
  if (!promptEnabled.value) {
    dragDepth.value = 0;
    return;
  }
  void onDrop(ev);
}
</script>

<template>
  <aside
    class="panel"
    :class="{ 'drop-active': dragDepth > 0 }"
    @dragenter.prevent="onDragEnter"
    @dragover.prevent="onDragOver"
    @dragleave="onDragLeave"
    @drop.prevent="onPanelDrop"
  >
    <div v-if="dragDepth > 0" class="drop-overlay">
      {{
        promptEnabled
          ? 'Drop files to attach to the prompt (images, PDF, DOCX, CSV, JSON, text)'
          : 'Open a workspace with an ACP provider to attach files'
      }}
    </div>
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

      <div class="section-label">CENTERED AI VIEW</div>
      <div class="card">
        <button
          type="button"
          class="primary-btn"
          @click="agents.showDashboard = true"
        >
          {{ agents.showDashboard ? 'AI Chat Open in Center' : 'Open Centered AI Chat' }}
        </button>
      </div>

      <div class="section-label">PROMPT BOX (NO TERMINAL NEEDED)</div>
      <div class="card">
        <textarea
          v-model="quickPrompt"
          class="prompt-input"
          rows="3"
          placeholder="Ask the agent about this workspace (Cmd/Ctrl+Enter to send)..."
          :disabled="!promptEnabled"
          @keydown.meta.enter="onSendDirectPrompt()"
          @keydown.ctrl.enter="onSendDirectPrompt()"
        />
        <div v-if="attachNotice" class="attach-notice">{{ attachNotice }}</div>
        <div v-if="attachments.length > 0" class="chip-row">
          <span v-for="att in attachments" :key="att.id" class="file-chip">
            <button
              v-if="att.kind === 'binary'"
              type="button"
              class="file-chip-view"
              :title="`View ${att.name}`"
              @click="viewingAttachment = att.file"
            >
              <img
                v-if="isImageAttachment(att.file)"
                class="file-chip-thumb"
                :src="attachmentSrc(att.file)"
                :alt="att.name"
              />
              <span v-else class="file-chip-badge">PDF</span>
              <span class="file-chip-name">{{ att.name }}</span>
            </button>
            <span v-else class="file-chip-name" :title="att.name">{{ att.name }}</span>
            <button
              type="button"
              class="file-chip-remove"
              title="Remove attachment"
              aria-label="Remove attachment"
              @click="removeAttachment(att.id)"
            >
              ×
            </button>
          </span>
        </div>
        <div class="meta-row">
          <button
            type="button"
            class="mini-btn"
            :disabled="!promptEnabled"
            title="Attach files (images, PDF, DOCX, CSV, JSON, text) — or drag & drop"
            @click="attachInputRef?.click()"
          >
            Attach
          </button>
          <input
            ref="attachInputRef"
            type="file"
            multiple
            class="sr-file-input"
            @change="onFilesSelected"
          />
        </div>
        <div class="meta-row">
          <button
            type="button"
            class="mini-btn"
            :disabled="!workspace.workspace || !canDirectPrompt || agents.loading"
            @click="onSendDirectPrompt('Review current git diff and summarize risks.')"
          >
            Review Diff
          </button>
          <button
            type="button"
            class="mini-btn"
            :disabled="!workspace.workspace || !canDirectPrompt || agents.loading"
            @click="onSendDirectPrompt('Inspect the repository structure and recent errors.')"
          >
            Inspect Repo
          </button>
          <button
            type="button"
            class="mini-btn primary-mini"
            :disabled="!workspace.workspace || !canDirectPrompt || agents.loading || !quickPrompt.trim()"
            @click="onSendDirectPrompt()"
          >
            Send
          </button>
        </div>
        <div v-if="latestReply" class="reply-preview">
          <div class="mono-muted">{{ latestReply.role.toUpperCase() }}</div>
          <div class="reply-body">{{ latestReply.text }}</div>
        </div>
        <div
          v-for="perm in agents.pendingPermissions"
          :key="JSON.stringify(perm.requestId)"
          class="inline-perm"
        >
          <span class="hint">Approve {{ perm.toolName }}: {{ perm.title }}</span>
          <div class="meta-row">
            <button
              type="button"
              class="mini-btn"
              @click="agents.respondPermission(perm.sessionId, perm.requestId, 'allow-once')"
            >
              Allow Once
            </button>
            <button
              type="button"
              class="mini-btn"
              @click="agents.respondPermission(perm.sessionId, perm.requestId, 'allow-always')"
            >
              Allow
            </button>
            <button
              type="button"
              class="mini-btn"
              @click="agents.respondPermission(perm.sessionId, perm.requestId, 'deny')"
            >
              Deny
            </button>
          </div>
        </div>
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

      <div v-if="resumableConversations.length > 0" class="section-label">
        SAVED CONVERSATIONS
      </div>
      <div
        v-for="c in resumableConversations"
        :key="c.id"
        class="card session-card"
        :title="`Resume “${c.title}”`"
        @click="agents.resumeConversation(c.id)"
      >
        <div class="conv-title">{{ c.title }}</div>
        <div class="meta-row">
          <span class="mono-muted">{{ providerLabel(c.provider) }} · {{ relativeTime(c.updatedAtMs) }}</span>
          <span class="conv-actions">
            <button
              type="button"
              class="mini-btn"
              :disabled="agents.loading || !workspace.workspace"
              @click.stop="agents.resumeConversation(c.id)"
            >
              Resume
            </button>
            <button
              type="button"
              class="mini-btn"
              title="Delete saved conversation"
              aria-label="Delete saved conversation"
              @click.stop="agents.deleteConversation(c.id)"
            >
              ×
            </button>
          </span>
        </div>
      </div>
    </div>
    <AttachmentViewer :attachment="viewingAttachment" @close="viewingAttachment = null" />
  </aside>
</template>

<style scoped>
.panel {
  position: relative;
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
  overflow-wrap: anywhere;
  word-break: break-word;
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

.prompt-input {
  width: 100%;
  box-sizing: border-box;
  resize: vertical;
  padding: 6px 8px;
  border-radius: 4px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  color: var(--text-primary);
  font-size: 11px;
  font-family: inherit;
}

.primary-mini {
  background: var(--accent-muted);
  color: var(--text-primary);
  font-weight: 600;
}

.reply-preview {
  padding-top: 4px;
  border-top: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.reply-body {
  font-size: 11px;
  line-height: 1.35;
  max-height: 120px;
  overflow-y: auto;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.drop-overlay {
  position: absolute;
  inset: 4px;
  z-index: 5;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 16px;
  text-align: center;
  border: 1px dashed var(--accent);
  border-radius: 6px;
  background: color-mix(in srgb, var(--bg-elevated) 88%, transparent);
  color: var(--text-primary);
  font-size: 12px;
  pointer-events: none;
}

.sr-file-input {
  display: none;
}

.attach-notice {
  font-size: 11px;
  color: var(--warn);
}

.chip-row {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.file-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 4px 2px 6px;
  border-radius: 5px;
  background: var(--bg-canvas);
  border: 1px solid var(--border-subtle);
  max-width: 100%;
  min-width: 0;
}

.file-chip-thumb {
  width: 16px;
  height: 16px;
  border-radius: 3px;
  object-fit: cover;
  flex-shrink: 0;
}

.file-chip-badge {
  font-size: 9px;
  font-weight: 600;
  padding: 1px 3px;
  border-radius: 3px;
  background: var(--accent-muted);
  color: var(--text-primary);
  flex-shrink: 0;
}

.file-chip-name {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.file-chip-view {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  padding: 0;
  border: none;
  background: transparent;
  cursor: zoom-in;
}

.file-chip-view:hover .file-chip-name {
  color: var(--text-primary);
}

.file-chip-remove {
  background: transparent;
  border: none;
  padding: 0 2px;
  color: var(--text-muted);
  font-size: 12px;
  line-height: 1;
  cursor: pointer;
  border-radius: 3px;
}

.file-chip-remove:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}

.conv-title {
  font-size: 12px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.conv-actions {
  display: inline-flex;
  gap: 4px;
  flex-shrink: 0;
}

.mini-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.inline-perm {
  padding-top: 4px;
  border-top: 1px dashed var(--warn);
  display: flex;
  flex-direction: column;
  gap: 4px;
}
</style>
