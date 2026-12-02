<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { useAgentsStore } from '../stores/agents';
import { remoteGetStatus } from '../ipc/client';

const agents = useAgentsStore();
const menuOpen = ref(false);
const menuRef = ref<HTMLElement | null>(null);
const renaming = ref(false);
const renameDraft = ref('');
const renameInputRef = ref<HTMLInputElement | null>(null);
const exportNotice = ref<string | null>(null);

function toggleMenu(): void {
  menuOpen.value = !menuOpen.value;
}

function onOutsideClick(ev: MouseEvent): void {
  if (!menuOpen.value) return;
  const root = menuRef.value;
  if (root && !root.contains(ev.target as Node)) {
    menuOpen.value = false;
  }
}

function beginRename(): void {
  const sess = agents.activeSession;
  if (!sess) return;
  menuOpen.value = false;
  renameDraft.value = agents.getSessionTitle(sess.id) ?? '';
  renaming.value = true;
  void nextTick(() => {
    renameInputRef.value?.focus();
    renameInputRef.value?.select();
  });
}

function commitRename(): void {
  const sess = agents.activeSession;
  if (sess && renameDraft.value.trim()) {
    agents.renameSession(sess.id, renameDraft.value);
  }
  renaming.value = false;
}

function cancelRename(): void {
  renaming.value = false;
}

function extractTextFromEventPayload(payload: unknown): string {
  if (!payload || typeof payload !== 'object') return '';
  const p = payload as Record<string, unknown>;
  const upd = (p.update && typeof p.update === 'object' ? p.update : p) as Record<string, unknown>;
  const kind = String(upd.sessionUpdate ?? upd.type ?? '');
  if (
    kind !== 'agent_message_chunk' &&
    kind !== 'agent_message' &&
    kind !== 'assistant_message'
  ) {
    return '';
  }
  const content = upd.content;
  if (typeof content === 'string') return content;
  if (content && typeof content === 'object' && !Array.isArray(content)) {
    const txt = (content as Record<string, unknown>).text;
    if (typeof txt === 'string') return txt;
  }
  if (typeof upd.text === 'string') return upd.text;
  return '';
}

function exportSession(): void {
  menuOpen.value = false;
  const sess = agents.activeSession;
  if (!sess) return;
  const title = agents.getSessionTitle(sess.id) ?? sess.agentName ?? sess.provider;
  const prompts = agents.userPrompts.filter((p) => p.sessionId === sess.id);
  const events = agents.activeDetail?.summary.id === sess.id ? agents.activeDetail.events : [];

  const lines: string[] = [`# ${title}`, ''];
  let promptIdx = 0;
  let assistantBuf = '';
  const flushAssistant = () => {
    if (assistantBuf.trim()) {
      lines.push('## Assistant', '', assistantBuf.trim(), '');
      assistantBuf = '';
    }
  };
  const flushPromptsUpTo = (seq: number) => {
    while (promptIdx < prompts.length && prompts[promptIdx].afterSequence <= seq) {
      flushAssistant();
      lines.push('## User', '', prompts[promptIdx].text, '');
      promptIdx += 1;
    }
  };

  flushPromptsUpTo(0);
  for (const ev of events) {
    flushPromptsUpTo(ev.sequence - 1);
    const txt = extractTextFromEventPayload(ev.payload);
    if (txt) assistantBuf += txt;
  }
  flushAssistant();
  flushPromptsUpTo(Number.MAX_SAFE_INTEGER);

  const md = lines.join('\n');
  try {
    const blob = new Blob([md], { type: 'text/markdown;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    const safeName =
      title
        .toLowerCase()
        .replace(/[^a-z0-9]+/g, '-')
        .replace(/^-|-$/g, '') || 'session';
    a.href = url;
    a.download = `${safeName}.md`;
    document.body.appendChild(a);
    a.click();
    a.remove();
    URL.revokeObjectURL(url);
    exportNotice.value = 'Exported';
    window.setTimeout(() => {
      exportNotice.value = null;
    }, 2200);
  } catch {
    void navigator.clipboard?.writeText(md);
    exportNotice.value = 'Copied';
    window.setTimeout(() => {
      exportNotice.value = null;
    }, 2200);
  }
}

const sharedToPhone = computed(() => agents.activeSession?.remoteShared === true);

function flashNotice(text: string): void {
  exportNotice.value = text;
  window.setTimeout(() => {
    if (exportNotice.value === text) exportNotice.value = null;
  }, 3200);
}

// RC-2: say so when a paired phone sent a message or answered an approval.
watch(
  () => agents.lastRemoteAction,
  (action) => {
    if (action && action.sessionId === agents.activeSession?.id) flashNotice(action.text);
  },
);

// ADR 0004: a chat reaches paired phones only after the user shares it.
async function toggleShareToPhone(): Promise<void> {
  menuOpen.value = false;
  const sess = agents.activeSession;
  if (!sess) return;
  const share = !sharedToPhone.value;
  if (!(await agents.setRemoteShared(sess.id, share))) return;
  if (!share) {
    flashNotice('Hidden from phone');
    return;
  }
  let running = false;
  try {
    running = (await remoteGetStatus()).listeningPort != null;
  } catch {
    // Status is only used for the hint below.
  }
  flashNotice(running ? 'Shared to phone' : 'Shared. Turn on Settings → Remote control');
}

async function restartAgent(): Promise<void> {
  menuOpen.value = false;
  if (!agents.activeSession) return;
  await agents.restartSession(agents.activeSession.id);
}

async function endSession(): Promise<void> {
  menuOpen.value = false;
  if (!agents.activeSession) return;
  await agents.closeSession(agents.activeSession.id);
}

onMounted(() => {
  window.addEventListener('mousedown', onOutsideClick);
});

onBeforeUnmount(() => {
  window.removeEventListener('mousedown', onOutsideClick);
});
</script>

<template>
  <div v-if="agents.activeSession" ref="menuRef" class="session-menu-wrap">
    <form v-if="renaming" class="rename-inline-form" @submit.prevent="commitRename">
      <input
        ref="renameInputRef"
        v-model="renameDraft"
        type="text"
        class="rename-inline-input"
        placeholder="Session name..."
        @keydown.escape.prevent="cancelRename"
        @blur="commitRename"
      />
    </form>

    <span v-if="exportNotice" class="export-toast">{{ exportNotice }}</span>
    <span
      v-else-if="sharedToPhone"
      class="phone-chip"
      title="Paired phones can follow this chat"
      data-testid="shared-to-phone"
    >
      On phone
    </span>

    <button
      type="button"
      class="dots-btn"
      :class="{ active: menuOpen }"
      :aria-expanded="menuOpen"
      aria-haspopup="menu"
      title="Session actions"
      aria-label="Session actions"
      @click="toggleMenu"
    >
      <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
        <circle cx="3.5" cy="8" r="1.25" fill="currentColor" />
        <circle cx="8" cy="8" r="1.25" fill="currentColor" />
        <circle cx="12.5" cy="8" r="1.25" fill="currentColor" />
      </svg>
    </button>

    <div
      v-if="menuOpen"
      class="session-overflow-menu"
      role="menu"
      aria-label="Session actions"
      @keydown.escape.stop="menuOpen = false"
    >
      <button type="button" role="menuitem" class="session-menu-item" @click="beginRename">
        Rename Session
      </button>
      <button type="button" role="menuitem" class="session-menu-item" @click="exportSession">
        Export Session
      </button>
      <button type="button" role="menuitem" class="session-menu-item" @click="restartAgent">
        Restart Agent
      </button>
      <button
        type="button"
        role="menuitem"
        class="session-menu-item"
        data-testid="share-to-phone"
        @click="toggleShareToPhone"
      >
        {{ sharedToPhone ? 'Stop Sharing to Phone' : 'Share to Phone' }}
      </button>
      <div class="session-menu-sep" />
      <button type="button" role="menuitem" class="session-menu-item danger" @click="endSession">
        End Session
      </button>
    </div>
  </div>
</template>

<style scoped>
.session-menu-wrap {
  position: relative;
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.dots-btn {
  width: 28px;
  height: 28px;
  padding: 0;
  margin: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  color: var(--text-secondary);
  cursor: pointer;
  flex-shrink: 0;
  transition: background-color 120ms ease, border-color 120ms ease, color 120ms ease;
}

.dots-btn:hover,
.dots-btn.active {
  background: var(--bg-elevated);
  border-color: var(--border-strong);
  color: var(--text-primary);
}

.session-overflow-menu {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  z-index: 80;
  min-width: 170px;
  padding: 4px;
  border-radius: 8px;
  border: 1px solid var(--border-strong);
  background: var(--bg-elevated);
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.session-menu-item {
  width: 100%;
  text-align: left;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-primary);
  padding: 6px 9px;
  font-size: 12px;
  cursor: pointer;
}

.session-menu-item:hover {
  background: var(--bg-hover);
}

.session-menu-item.danger {
  color: #f87171;
}

.session-menu-sep {
  height: 1px;
  margin: 3px 4px;
  background: var(--border-subtle);
}

.rename-inline-form {
  display: inline-flex;
  align-items: center;
}

.rename-inline-input {
  width: 160px;
  height: 28px;
  padding: 0 8px;
  border-radius: 6px;
  border: 1px solid var(--accent);
  background: var(--bg-input);
  color: var(--text-primary);
  font-size: 12px;
  outline: none;
}

.export-toast {
  font-size: 11px;
  color: var(--ok);
  white-space: nowrap;
}
.phone-chip {
  font-size: 10px;
  padding: 1px 6px;
  border-radius: 999px;
  background: var(--bg-hover);
  color: var(--text-secondary);
  white-space: nowrap;
}
</style>
