<script lang="ts">
export type { AiOptionItem, SlashCommandOption } from '../../utils/composerControls';
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue';
import type {
  AgentApprovalMode,
  AgentSessionEnvironment,
  AgentSessionState,
  PromptAttachment,
  ProviderDescriptor,
} from '../../ipc/types';
import { useAgentsStore, type QueuedPrompt } from '../../stores/agents';
import {
  composerExecutionStatus,
  type AiOptionItem,
  type SlashCommandOption,
} from '../../utils/composerControls';
import { useChatAttachments } from './useChatAttachments';
import ExecutionStatus from './composer/ExecutionStatus.vue';
import MessageQueue from './composer/MessageQueue.vue';
import ContextChips from './composer/ContextChips.vue';
import AttachmentMenu from './composer/AttachmentMenu.vue';
import ProviderModelPicker from './composer/ProviderModelPicker.vue';
import PermissionSelector from './composer/PermissionSelector.vue';
import ExecutionSettings from './composer/ExecutionSettings.vue';
import KeyboardHints from './composer/KeyboardHints.vue';
import { closeAllPopovers } from './composer/usePopover';
import { insertIntoDraft } from '../../utils/composerHandoff';
import './composer/composer.css';

const props = defineProps<{
  canSendPrompt: boolean;
  showJumpToBottom: boolean;
  queuedPrompts: QueuedPrompt[];
  activeTab: { name: string; relativePath: string } | null;
  activeChatProvider?: ProviderDescriptor;
  currentApprovalMode: AgentApprovalMode;
  aiOptionItems: AiOptionItem[];
  currentAiOptionLabel: string;
  slashCommandPool: SlashCommandOption[];
  sessionState?: AgentSessionState | null;
  hasPendingApproval?: boolean;
  statusLabel?: string;
  /** How long the running turn has taken, e.g. "01:24" (null when idle). */
  elapsedLabel?: string | null;
  /** Where the open chat runs (repository, branch, worktree). */
  sessionEnv?: AgentSessionEnvironment | null;
  /** Reasoning efforts the picked Codex model supports (empty = no effort setting). */
  codexEffortOptions?: string[];
  compactSuggestionPct?: number | null;
}>();

const emit = defineEmits<{
  (e: 'send', text: string, binary: PromptAttachment[]): void;
  (e: 'jump-to-bottom'): void;
  (e: 'open-file', relativePath: string): void;
  (e: 'view-attachment', attachment: PromptAttachment): void;
  (e: 'approval-mode-change', mode: AgentApprovalMode): void;
  (e: 'choose-ai', item: AiOptionItem): void;
  (e: 'open-terminal'): void;
  (e: 'interrupt'): void;
  (e: 'compact-session'): void;
}>();

const agents = useAgentsStore();

const promptText = ref('');
const showSlashMenu = ref(false);
const slashSelectedIndex = ref(0);
const queueOpen = ref(false);
const promptTextareaRef = ref<HTMLTextAreaElement | null>(null);
const dismissedChipPath = ref<string | null>(null);

const {
  attachments: chatAttachments,
  notice: attachNotice,
  dragDepth: attachDragDepth,
  onFilesSelected: onAttachFilesSelected,
  onDragEnter: onComposerDragEnter,
  onDragOver: onComposerDragOver,
  onDragLeave: onComposerDragLeave,
  onDrop: onComposerDrop,
  onPaste: onComposerPaste,
  remove: removeAttachmentChip,
  clear: clearAttachments,
  moveTo: moveAttachmentsTo,
  buildPrompt,
} = useChatAttachments(() => agents.activeSessionId);

// One composer serves every chat: each chat keeps its own unsent draft.
const drafts = new Map<string, string>();
// Chats that existed before the current switch. A chat that is not in here
// when it becomes active was just started from the new-chat view.
const knownSessionIds = new Set<string>();
watch(
  () => agents.sessions.map((s) => s.id),
  (ids) => {
    for (const id of ids) knownSessionIds.add(id);
    for (const id of [...drafts.keys()]) if (id && !ids.includes(id)) drafts.delete(id);
  },
  { immediate: true },
);
watch(
  () => agents.activeSessionId,
  (next, prev) => {
    const text = promptText.value;
    // What was typed or attached in the new-chat view belongs to the chat it starts.
    if (prev === null && next && !knownSessionIds.has(next)) {
      knownSessionIds.add(next);
      moveAttachmentsTo('', next);
      return;
    }
    if (text) drafts.set(prev ?? '', text);
    else drafts.delete(prev ?? '');
    promptText.value = drafts.get(next ?? '') ?? '';
    showSlashMenu.value = promptText.value.startsWith('/');
    slashSelectedIndex.value = 0;
  },
  { flush: 'sync' },
);

let resizeRafId: number | null = null;
watch(promptText, () => {
  if (resizeRafId !== null) return;
  resizeRafId = requestAnimationFrame(() => {
    resizeRafId = null;
    resizeComposer();
  });
});

onBeforeUnmount(() => {
  if (resizeRafId !== null) {
    cancelAnimationFrame(resizeRafId);
    resizeRafId = null;
  }
});

watch(
  () => props.activeTab?.relativePath,
  () => {
    dismissedChipPath.value = null;
  },
);

watch(
  () => props.activeChatProvider?.provider,
  (provider) => {
    if (provider) void agents.loadProfiles(provider);
  },
  { immediate: true },
);

// Nothing left to show: fold the queue so the next one starts collapsed.
watch(
  () => props.queuedPrompts.length,
  (n) => {
    if (n === 0) queueOpen.value = false;
  },
);

const visibleActiveChip = computed(() => {
  const tab = props.activeTab;
  if (!tab || tab.relativePath === dismissedChipPath.value) return null;
  return tab;
});

const filteredSlashOptions = computed<SlashCommandOption[]>(() => {
  if (!showSlashMenu.value) return [];
  const all = props.slashCommandPool;
  const q = promptText.value.trim().toLowerCase();
  if (!q.startsWith('/') || q === '/') return all;
  return all.filter((item) => item.cmd.toLowerCase().includes(q));
});

const executionStatus = computed(() =>
  composerExecutionStatus({
    hasPendingApproval: props.hasPendingApproval,
    sessionState: props.sessionState,
    loading: agents.loading,
    statusLabel: props.statusLabel,
    queuedCount: props.queuedPrompts.length,
  }),
);

const isStopping = computed(() =>
  Boolean(agents.activeSessionId && agents.stoppingSessionIds.includes(agents.activeSessionId)),
);

const dismissedCompactSessionId = ref<string | null>(null);
watch(
  () => agents.activeSessionId,
  () => {
    dismissedCompactSessionId.value = null;
  },
);

const showCompactSuggestion = computed(
  () => props.compactSuggestionPct != null && agents.activeSessionId !== dismissedCompactSessionId.value,
);

const compactActionLabel = computed(() => {
  const provider = props.activeChatProvider?.provider;
  return provider === 'claude-terminal' || provider === 'antigravity' ? 'Compact (/compact)' : 'New clean chat';
});

function resizeComposer(): void {
  const el = promptTextareaRef.value;
  if (!el) return;
  el.style.height = 'auto';
  el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
}

function onPromptInput(): void {
  const startsWithSlash = promptText.value.startsWith('/');
  if (showSlashMenu.value !== startsWithSlash) showSlashMenu.value = startsWithSlash;
  if (startsWithSlash) slashSelectedIndex.value = 0;
}

function onSlashArrow(delta: number, event: KeyboardEvent): void {
  if (!showSlashMenu.value || filteredSlashOptions.value.length === 0) return;
  event.preventDefault();
  const len = filteredSlashOptions.value.length;
  slashSelectedIndex.value = (slashSelectedIndex.value + delta + len) % len;
  void nextTick(() => {
    document.querySelector('.slash-menu .slash-item.active')?.scrollIntoView({ block: 'nearest' });
  });
}

function onSlashTab(event: KeyboardEvent): void {
  if (!showSlashMenu.value || filteredSlashOptions.value.length === 0) return;
  event.preventDefault();
  const item = filteredSlashOptions.value[slashSelectedIndex.value];
  if (item) selectSlashOption(item);
}

function onComposerEnter(): void {
  if (showSlashMenu.value && filteredSlashOptions.value.length > 0) {
    const selected = filteredSlashOptions.value[slashSelectedIndex.value];
    if (selected) {
      if (selected.native && promptText.value.trim() === selected.cmd) {
        showSlashMenu.value = false;
        submitPrompt();
        return;
      }
      selectSlashOption(selected);
      return;
    }
  }
  submitPrompt();
}

function selectSlashOption(item: SlashCommandOption): void {
  showSlashMenu.value = false;
  if (item.prompt && !item.native) {
    submitPrompt(item.prompt);
    return;
  }
  promptText.value = `${item.cmd} `;
  void nextTick(() => {
    resizeComposer();
    promptTextareaRef.value?.focus();
  });
}

function openSlashCommands(): void {
  showSlashMenu.value = true;
  slashSelectedIndex.value = 0;
  void nextTick(() => promptTextareaRef.value?.focus());
}

function submitPrompt(preset?: string): void {
  const raw = (preset ?? promptText.value).trim();
  if (!raw || !props.canSendPrompt) return;

  const matchedSlash = props.slashCommandPool.find((item) => item.cmd === raw && item.prompt && !item.native);
  const built = buildPrompt(matchedSlash?.prompt ?? raw);
  const binaryAttachments = preset ? [] : built.binary;

  if (!preset) {
    promptText.value = '';
    clearAttachments();
  }
  showSlashMenu.value = false;
  closeAllPopovers();
  emit('send', built.text, binaryAttachments);
}

function onComposerEscape(): void {
  if (showSlashMenu.value) {
    showSlashMenu.value = false;
    return;
  }
  if (closeAllPopovers()) return;
  if (agents.loading) emit('interrupt');
}

function setDraftAndFocus(text: string): void {
  promptText.value = text;
  void nextTick(() => {
    resizeComposer();
    promptTextareaRef.value?.focus();
  });
}

/**
 * Adds (or replaces, by name) a text attachment, e.g. a rendered nostd
 * context package. It is only sent with the next prompt the user sends.
 */
function addTextAttachment(name: string, content: string): void {
  const id = `${name}-${Date.now()}-${Math.random().toString(36).slice(2, 6)}`;
  chatAttachments.value = [
    ...chatAttachments.value.filter((a) => a.name !== name),
    { id, kind: 'text', name, content },
  ];
}

/** Inserts text into the current draft (SC-13); the user still presses Send. */
function insertDraftText(text: string): void {
  setDraftAndFocus(insertIntoDraft(promptText.value, text));
}

defineExpose({ setDraftAndFocus, addTextAttachment, insertDraftText });
</script>

<template>
  <div class="composer-wrap">
    <div v-if="showJumpToBottom" class="jump-bottom-row">
      <button type="button" class="jump-bottom-btn" title="Scroll to latest message" @click="emit('jump-to-bottom')">
        ↓ Jump to latest
      </button>
    </div>

    <div v-if="showSlashMenu && filteredSlashOptions.length > 0" class="slash-menu">
      <button
        v-for="(item, idx) in filteredSlashOptions"
        :key="item.cmd"
        type="button"
        class="slash-item"
        :class="{ active: idx === slashSelectedIndex }"
        @mouseenter="slashSelectedIndex = idx"
        @click="selectSlashOption(item)"
      >
        <span class="slash-cmd">{{ item.cmd }}</span>
        <span class="slash-label">{{ item.label }}</span>
      </button>
    </div>

    <div v-if="showCompactSuggestion" class="compact-suggest-bar" role="status">
      <span class="compact-suggest-text">Context at {{ compactSuggestionPct }}% — compact to save tokens</span>
      <div class="compact-suggest-actions">
        <button type="button" class="compact-suggest-btn" @click="emit('compact-session')">
          {{ compactActionLabel }}
        </button>
        <button
          type="button"
          class="compact-dismiss"
          title="Dismiss compact suggestion"
          aria-label="Dismiss compact suggestion"
          @click="dismissedCompactSessionId = agents.activeSessionId"
        >
          ×
        </button>
      </div>
    </div>

    <div class="composer-shell">
      <ExecutionStatus
        v-if="executionStatus.visible"
        :status="executionStatus"
        :elapsed="elapsedLabel ?? null"
        :queued-count="queuedPrompts.length"
        :queue-open="queueOpen"
        @toggle-queue="queueOpen = !queueOpen"
      />

      <MessageQueue
        v-if="queueOpen && queuedPrompts.length > 0"
        :queued-prompts="queuedPrompts"
        @view-attachment="emit('view-attachment', $event)"
        @remove="agents.removeQueuedPrompt($event)"
      />

      <form
        class="composer-box"
        :class="{ 'drop-active': attachDragDepth > 0 }"
        @submit.prevent="submitPrompt()"
        @dragenter.prevent="onComposerDragEnter"
        @dragover.prevent="onComposerDragOver"
        @dragleave="onComposerDragLeave"
        @drop.prevent="onComposerDrop"
      >
        <div v-if="attachDragDepth > 0" class="drop-overlay">
          Drop files to attach (images, PDF, DOCX, CSV, JSON, text)
        </div>

        <ContextChips
          :session-env="sessionEnv ?? null"
          :has-session="Boolean(agents.activeSessionId)"
          :active-file="visibleActiveChip"
          :attachments="chatAttachments"
          @open-file="emit('open-file', $event)"
          @dismiss-file="dismissedChipPath = $event"
          @view-attachment="emit('view-attachment', $event)"
          @remove-attachment="removeAttachmentChip"
        />

        <div v-if="attachNotice" class="attach-notice">{{ attachNotice }}</div>

        <textarea
          ref="promptTextareaRef"
          v-model="promptText"
          rows="1"
          class="composer-textarea"
          :placeholder="agents.loading ? 'Send a follow-up or queue another task...' : 'Ask anything about this project...'"
          :disabled="!canSendPrompt"
          aria-label="Message"
          @input="onPromptInput"
          @paste="onComposerPaste"
          @keydown.down="onSlashArrow(1, $event)"
          @keydown.up="onSlashArrow(-1, $event)"
          @keydown.tab="onSlashTab($event)"
          @keydown.escape="onComposerEscape"
          @keydown.enter.exact.prevent="onComposerEnter()"
          @keydown.meta.enter.prevent="submitPrompt()"
          @keydown.ctrl.enter.prevent="submitPrompt()"
        />

        <div class="composer-toolbar">
          <div class="composer-toolbar-left">
            <AttachmentMenu @slash-commands="openSlashCommands" @files-selected="onAttachFilesSelected" />
            <ProviderModelPicker
              :items="aiOptionItems"
              :current-label="currentAiOptionLabel"
              :active-provider="activeChatProvider"
              @choose="emit('choose-ai', $event)"
            />
            <PermissionSelector :mode="currentApprovalMode" @change="emit('approval-mode-change', $event)" />
          </div>
          <div class="composer-toolbar-right">
            <ExecutionSettings
              :provider="activeChatProvider"
              :codex-effort-options="codexEffortOptions"
              @open-terminal="emit('open-terminal')"
            />
            <button
              v-if="agents.loading"
              type="button"
              class="cmp-icon-btn stop-btn"
              :disabled="isStopping"
              :title="isStopping ? 'Stopping…' : 'Stop the reply (Esc). The conversation is kept.'"
              :aria-label="isStopping ? 'Stopping' : 'Stop reply'"
              @click="emit('interrupt')"
            >
              <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
                <rect x="3.5" y="3.5" width="9" height="9" rx="1.5" fill="none" stroke="currentColor" stroke-width="1.6" />
              </svg>
            </button>
            <button
              type="submit"
              class="send-btn"
              :disabled="!canSendPrompt || !promptText.trim()"
              :title="agents.loading ? 'Queue this message (Enter)' : 'Send (Enter)'"
              aria-label="Send"
            >
              <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                <path
                  d="M8 13V3M3.5 7.5 8 3l4.5 4.5"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.8"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
          </div>
        </div>
      </form>

      <KeyboardHints :has-pending-approval="Boolean(hasPendingApproval)" :running="agents.loading" />
    </div>
  </div>
</template>

<style scoped>
.composer-wrap {
  position: relative;
  width: 100%;
  max-width: 900px;
  margin: 0 auto 6px;
  padding: 0 16px;
  box-sizing: border-box;
}

.composer-shell {
  container: composer / inline-size;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-sidebar);
}

.composer-box {
  position: relative;
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px;
  border-radius: 8px;
  background: var(--bg-surface);
}

.composer-textarea {
  width: 100%;
  min-height: 40px;
  max-height: 240px;
  padding: 2px 2px 0;
  overflow-y: auto;
  box-sizing: border-box;
  resize: none;
  border: none;
  outline: none;
  background: transparent;
  color: var(--text-primary);
  font-family: inherit;
  font-size: 13px;
  line-height: 1.45;
}

.composer-textarea::placeholder {
  color: var(--text-muted);
  opacity: 1;
}

.composer-toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.composer-toolbar-left,
.composer-toolbar-right {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.composer-toolbar-right {
  margin-left: auto;
}

.stop-btn:hover:not(:disabled) {
  border-color: var(--danger);
  color: var(--danger);
}

.send-btn {
  display: grid;
  place-items: center;
  width: 30px;
  height: 30px;
  padding: 0;
  border: none;
  border-radius: 7px;
  background: var(--brand-accent);
  color: var(--on-brand);
  cursor: pointer;
}

.send-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.send-btn:focus-visible {
  outline: 2px solid var(--accent-border);
  outline-offset: 2px;
}

.drop-overlay {
  position: absolute;
  inset: 0;
  z-index: 5;
  display: flex;
  align-items: center;
  justify-content: center;
  border: 1px dashed var(--accent);
  border-radius: inherit;
  background: color-mix(in srgb, var(--bg-elevated) 88%, transparent);
  color: var(--text-primary);
  font-size: 12px;
  pointer-events: none;
}

.attach-notice {
  padding: 0 2px;
  font-size: 11px;
  color: var(--warn);
}

.jump-bottom-row {
  display: flex;
  justify-content: center;
  margin-bottom: 8px;
}

.jump-bottom-btn {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 12px;
  border: 1px solid var(--border-strong);
  border-radius: 999px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
}

.jump-bottom-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.slash-menu {
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: 240px;
  margin-bottom: 6px;
  padding: 6px;
  overflow-y: auto;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-elevated);
}

.slash-item {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  padding: 6px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.slash-item:hover,
.slash-item.active {
  background: var(--bg-hover);
}

.slash-cmd {
  font-family: var(--font-mono);
  color: var(--accent);
}

.slash-label {
  color: var(--text-secondary);
}

.compact-suggest-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 6px;
  padding: 5px 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
  background: var(--bg-elevated);
  font-size: 11px;
}

.compact-suggest-text {
  color: var(--text-secondary);
}

.compact-suggest-actions {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.compact-suggest-btn {
  padding: 2px 8px;
  border: 1px solid var(--border-strong);
  border-radius: 5px;
  background: var(--bg-app);
  color: var(--text-primary);
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
}

.compact-suggest-btn:hover {
  border-color: var(--accent);
}

.compact-dismiss {
  padding: 0 4px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: 13px;
  line-height: 1;
  cursor: pointer;
}

.compact-dismiss:hover {
  color: var(--text-primary);
}
</style>
