<script lang="ts">
import type { AgentProviderId } from '../../ipc/types';

export interface SlashCommandOption {
  cmd: string;
  label: string;
  prompt?: string;
  native?: boolean;
}

export interface AiOptionItem {
  id: string;
  provider: AgentProviderId;
  model: string;
  label: string;
  group: string;
}
</script>

<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type {
  AgentApprovalMode,
  AgentSessionState,
  AgentWorkflowConfig,
  PromptAttachment,
  ProviderDescriptor,
} from '../../ipc/types';
import { useAgentsStore, type QueuedPrompt } from '../../stores/agents';
import ProviderIcon from '../../components/ProviderIcon.vue';
import ExecutionStrategyPicker from '../../components/ExecutionStrategyPicker.vue';
import { attachmentSrc, isImageAttachment } from '../../utils/attachments';
import { requestConfirm } from '../../utils/confirm';
import { useChatAttachments } from './useChatAttachments';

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
  /** Reasoning efforts the picked Codex model supports (empty = hide selector). */
  codexEffortOptions?: string[];
  workflowConfig?: AgentWorkflowConfig;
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
const plusMenuOpen = ref(false);
const plusMenuRef = ref<HTMLElement | null>(null);
const promptTextareaRef = ref<HTMLTextAreaElement | null>(null);
const attachInputRef = ref<HTMLInputElement | null>(null);
const aiMenuOpen = ref(false);
const aiSearchQuery = ref('');
const aiSearchInputRef = ref<HTMLInputElement | null>(null);
const accountMenuOpen = ref(false);
const newAccountLabel = ref('');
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
  buildPrompt,
} = useChatAttachments();

let resizeRafId: number | null = null;
watch(promptText, () => {
  if (resizeRafId !== null) return;
  resizeRafId = requestAnimationFrame(() => {
    resizeRafId = null;
    resizeComposer();
  });
});

onMounted(() => {
  window.addEventListener('mousedown', onPlusOutsideClick);
});

onBeforeUnmount(() => {
  window.removeEventListener('mousedown', onPlusOutsideClick);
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

const filteredAiOptions = computed(() => {
  const q = aiSearchQuery.value.trim().toLowerCase();
  if (!q) return props.aiOptionItems;
  return props.aiOptionItems.filter(
    (item) => item.label.toLowerCase().includes(q) || item.model.toLowerCase().includes(q),
  );
});

const currentProviderProfiles = computed(() => {
  const provider = props.activeChatProvider?.provider;
  if (!provider) return [];
  return (
    agents.profilesByProvider[provider] ?? [
      { id: 'default', provider, label: 'Default', configDir: null, isDefault: true },
    ]
  );
});

/** The open chat the account picker acts on (a chat of the picked provider). */
const accountChatId = computed(() => {
  const provider = props.activeChatProvider?.provider;
  const sid = agents.activeSessionId;
  if (!provider || !sid) return null;
  return agents.sessions.some((s) => s.id === sid && s.provider === provider) ? sid : null;
});

const currentProfileId = computed(() => {
  const provider = props.activeChatProvider?.provider;
  if (!provider) return 'default';
  return accountChatId.value
    ? agents.sessionProfileId(accountChatId.value)
    : agents.getActiveProfileId(provider);
});

/** Moving an open chat between accounts is supported for Claude Code only. */
const canMoveChat = computed(
  () => accountChatId.value !== null && props.activeChatProvider?.provider === 'claude-terminal',
);

const currentProfileLabel = computed(() => {
  const found = currentProviderProfiles.value.find((p) => p.id === currentProfileId.value);
  return found ? found.label : 'Default';
});

watch(
  () => props.activeChatProvider?.provider,
  (provider) => {
    accountMenuOpen.value = false;
    aiMenuOpen.value = false;
    if (provider) {
      void agents.loadProfiles(provider);
    }
  },
  { immediate: true },
);

function resizeComposer(): void {
  const el = promptTextareaRef.value;
  if (!el) return;
  el.style.height = 'auto';
  el.style.height = `${Math.min(el.scrollHeight, 240)}px`;
}

function onPromptInput(): void {
  const startsWithSlash = promptText.value.startsWith('/');
  if (showSlashMenu.value !== startsWithSlash) {
    showSlashMenu.value = startsWithSlash;
  }
  if (startsWithSlash) {
    slashSelectedIndex.value = 0;
  }
}

function onSlashArrow(delta: number, event: KeyboardEvent): void {
  if (!showSlashMenu.value || filteredSlashOptions.value.length === 0) return;
  event.preventDefault();
  const len = filteredSlashOptions.value.length;
  slashSelectedIndex.value = (slashSelectedIndex.value + delta + len) % len;
  void nextTick(() => {
    document.querySelector('.slash-menu .slash-item.active')?.scrollIntoView({
      block: 'nearest',
    });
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

function togglePlusMenu(): void {
  plusMenuOpen.value = !plusMenuOpen.value;
  if (plusMenuOpen.value) {
    accountMenuOpen.value = false;
    aiMenuOpen.value = false;
  }
}

function onPlusOutsideClick(ev: MouseEvent): void {
  if (!plusMenuOpen.value) return;
  const root = plusMenuRef.value;
  if (root && !root.contains(ev.target as Node)) {
    plusMenuOpen.value = false;
  }
}

function openSlashCommandsFromPlus(): void {
  plusMenuOpen.value = false;
  showSlashMenu.value = true;
  slashSelectedIndex.value = 0;
  void nextTick(() => promptTextareaRef.value?.focus());
}

function triggerAttachFile(): void {
  plusMenuOpen.value = false;
  attachInputRef.value?.click();
}

function submitPrompt(preset?: string): void {
  const raw = (preset ?? promptText.value).trim();
  if (!raw || !props.canSendPrompt) return;

  const matchedSlash = props.slashCommandPool.find((item) => item.cmd === raw && item.prompt && !item.native);
  const baseText = matchedSlash?.prompt ?? raw;
  const built = buildPrompt(baseText);
  const text = built.text;
  const binaryAttachments = preset ? [] : built.binary;

  if (!preset) {
    promptText.value = '';
    clearAttachments();
  }
  showSlashMenu.value = false;
  plusMenuOpen.value = false;

  emit('send', text, binaryAttachments);
}

function onApprovalSelectChange(event: Event): void {
  const mode = (event.target as HTMLSelectElement).value as AgentApprovalMode;
  emit('approval-mode-change', mode);
}

function toggleAccountMenu(): void {
  accountMenuOpen.value = !accountMenuOpen.value;
  if (accountMenuOpen.value) {
    aiMenuOpen.value = false;
    plusMenuOpen.value = false;
    const provider = props.activeChatProvider?.provider;
    if (provider) void agents.loadProfiles(provider);
  }
}

async function chooseAccountProfile(profileId: string): Promise<void> {
  const provider = props.activeChatProvider?.provider;
  if (!provider) return;
  accountMenuOpen.value = false;
  if (canMoveChat.value && accountChatId.value) {
    await agents.continueOnProfile(accountChatId.value, profileId);
  } else {
    await agents.selectProfile(provider, profileId);
  }
}

async function onAddAccount(): Promise<void> {
  const provider = props.activeChatProvider?.provider;
  const label = newAccountLabel.value.trim();
  if (!provider || !label) return;
  newAccountLabel.value = '';
  const created = await agents.createProfile(provider, label, true);
  if (created) {
    accountMenuOpen.value = false;
    emit('open-terminal');
  }
}

function onSignInProfile(profileId: string, label: string): void {
  const provider = props.activeChatProvider?.provider;
  if (!provider) return;
  if (agents.signInProfile(provider, profileId, label)) {
    accountMenuOpen.value = false;
    emit('open-terminal');
  }
}

async function onDeleteProfile(profileId: string, label: string): Promise<void> {
  const provider = props.activeChatProvider?.provider;
  if (!provider) return;
  const ok = await requestConfirm({
    title: 'Remove Subscription Account',
    message: `Remove account profile "${label}" and its isolated CLI config directory?`,
    confirmLabel: 'Remove',
    danger: true,
  });
  if (!ok) return;
  await agents.deleteProfile(provider, profileId);
}

function toggleAiMenu(): void {
  aiMenuOpen.value = !aiMenuOpen.value;
  if (aiMenuOpen.value) {
    accountMenuOpen.value = false;
    plusMenuOpen.value = false;
    aiSearchQuery.value = '';
    void nextTick(() => aiSearchInputRef.value?.focus());
  }
}

function selectAiOption(item: AiOptionItem): void {
  aiMenuOpen.value = false;
  emit('choose-ai', item);
}

const executionStatus = computed<{
  visible: boolean;
  tone: 'run' | 'warn' | 'danger' | 'idle';
  label: string;
}>(() => {
  if (props.hasPendingApproval || props.sessionState === 'awaiting-approval') {
    return { visible: true, tone: 'warn', label: 'Awaiting approval' };
  }
  if (agents.loading || props.sessionState === 'running') {
    return {
      visible: true,
      tone: 'run',
      label: props.statusLabel || 'Agent running',
    };
  }
  if (props.sessionState === 'auth-required') {
    return { visible: true, tone: 'warn', label: 'Sign-in required' };
  }
  if (props.sessionState === 'failed') {
    return { visible: true, tone: 'danger', label: 'Agent error' };
  }
  if (props.queuedPrompts.length > 0) {
    return { visible: true, tone: 'idle', label: 'Ready' };
  }
  return { visible: false, tone: 'idle', label: 'Ready' };
});

const isStopping = computed(
  () => Boolean(agents.activeSessionId && agents.stoppingSessionIds.includes(agents.activeSessionId)),
);

const dismissedCompactSessionId = ref<string | null>(null);
watch(
  () => agents.activeSessionId,
  () => {
    dismissedCompactSessionId.value = null;
  },
);

const adaptiveEffortActive = computed(() =>
  Boolean(props.workflowConfig?.enabled && props.workflowConfig?.adaptiveEffort),
);

const showCompactSuggestion = computed(
  () =>
    props.compactSuggestionPct != null &&
    agents.activeSessionId !== dismissedCompactSessionId.value,
);

const compactActionLabel = computed(() => {
  const provider = props.activeChatProvider?.provider;
  return provider === 'claude-terminal' || provider === 'antigravity'
    ? 'Compact (/compact)'
    : 'New clean chat';
});

function onComposerEscape(): void {
  if (showSlashMenu.value) {
    showSlashMenu.value = false;
    return;
  }
  if (plusMenuOpen.value) {
    plusMenuOpen.value = false;
    return;
  }
  if (agents.loading) {
    emit('interrupt');
  }
}

function setDraftAndFocus(text: string): void {
  promptText.value = text;
  void nextTick(() => {
    resizeComposer();
    promptTextareaRef.value?.focus();
  });
}

defineExpose({ setDraftAndFocus });
</script>

<template>
  <div class="composer-wrap">
    <div v-if="showJumpToBottom" class="jump-bottom-row">
      <button
        type="button"
        class="jump-bottom-btn"
        title="Scroll to latest message"
        @click="emit('jump-to-bottom')"
      >
        ↓ Jump to latest
      </button>
    </div>

    <div v-if="queuedPrompts.length > 0" class="queued-list">
      <div v-for="(q, idx) in queuedPrompts" :key="q.id" class="queued-item">
        <span class="queued-badge">{{ idx === 0 ? 'Next' : `Queued #${idx + 1}` }}</span>
        <div class="queued-body">
          <span class="queued-text">{{ q.text }}</span>
          <div v-if="q.attachments.length > 0" class="queued-attachments">
            <button
              v-for="(att, aIdx) in q.attachments"
              :key="aIdx"
              type="button"
              class="file-chip file-chip-view queued-att"
              :title="`View ${att.name}`"
              @click="emit('view-attachment', att)"
            >
              <img
                v-if="isImageAttachment(att)"
                class="file-chip-thumb"
                :src="attachmentSrc(att)"
                :alt="att.name"
              />
              <span v-else class="file-chip-badge">PDF</span>
              <span class="file-chip-label">{{ att.name }}</span>
            </button>
          </div>
        </div>
        <button
          type="button"
          class="queued-remove"
          title="Remove queued message"
          aria-label="Remove queued message"
          @click="agents.removeQueuedPrompt(q.id)"
        >
          ×
        </button>
      </div>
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

    <div v-if="executionStatus.visible" class="composer-status-bar">
      <span class="composer-status-left" :class="executionStatus.tone">
        <span class="composer-status-dot" />
        <span>{{ executionStatus.label }}</span>
      </span>
      <span v-if="queuedPrompts.length > 0" class="composer-status-queue">
        {{ queuedPrompts.length }} {{ queuedPrompts.length === 1 ? 'message' : 'messages' }} queued
      </span>
    </div>

    <div v-if="showCompactSuggestion" class="compact-suggest-bar" role="status">
      <span class="compact-suggest-text">
        Context at {{ compactSuggestionPct }}% — compact to save tokens
      </span>
      <div class="compact-suggest-actions">
        <button
          type="button"
          class="compact-suggest-btn"
          @click="emit('compact-session')"
        >
          {{ compactActionLabel }}
        </button>
        <button
          type="button"
          class="queued-remove"
          title="Dismiss compact suggestion"
          aria-label="Dismiss compact suggestion"
          @click="dismissedCompactSessionId = agents.activeSessionId"
        >
          ×
        </button>
      </div>
    </div>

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
      <div
        v-if="visibleActiveChip || chatAttachments.length > 0"
        class="composer-attachments"
      >
        <span v-if="visibleActiveChip" class="file-chip">
          <button
            type="button"
            class="file-chip-open"
            :title="`Open ${visibleActiveChip.relativePath} in Split Editor`"
            @click="emit('open-file', visibleActiveChip.relativePath)"
          >
            {{ visibleActiveChip.name }}
          </button>
          <button
            type="button"
            class="file-chip-remove"
            title="Dismiss file chip"
            aria-label="Dismiss file chip"
            @click="dismissedChipPath = visibleActiveChip.relativePath"
          >
            ×
          </button>
        </span>
        <span
          v-for="att in chatAttachments"
          :key="att.id"
          class="file-chip"
        >
          <button
            v-if="att.kind === 'binary'"
            type="button"
            class="file-chip-open file-chip-view"
            :title="`View ${att.name}`"
            @click="emit('view-attachment', att.file)"
          >
            <img
              v-if="isImageAttachment(att.file)"
              class="file-chip-thumb"
              :src="attachmentSrc(att.file)"
              :alt="att.name"
            />
            <span v-else class="file-chip-badge">PDF</span>
            <span class="file-chip-label">{{ att.name }}</span>
          </button>
          <span v-else class="file-chip-open">{{ att.name }}</span>
          <button
            type="button"
            class="file-chip-remove"
            title="Remove attachment"
            aria-label="Remove attachment"
            @click="removeAttachmentChip(att.id)"
          >
            ×
          </button>
        </span>
      </div>
      <div v-if="attachNotice" class="attach-notice">{{ attachNotice }}</div>
      <textarea
        ref="promptTextareaRef"
        v-model="promptText"
        rows="1"
        class="composer-textarea"
        :placeholder="
          agents.loading
            ? 'Send a follow-up or queue another task...'
            : 'Ask anything about this project...'
        "
        :disabled="!canSendPrompt"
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
      <div class="composer-footer">
        <div class="composer-meta">
          <div ref="plusMenuRef" class="plus-menu-wrap">
            <button
              type="button"
              class="plus-btn"
              :class="{ active: plusMenuOpen }"
              :aria-expanded="plusMenuOpen"
              aria-haspopup="menu"
              title="Slash commands, images, or files"
              @click="togglePlusMenu"
            >
              +
            </button>
            <div
              v-if="plusMenuOpen"
              class="plus-menu"
              role="menu"
              aria-label="Insert into prompt"
              @keydown.escape.stop="plusMenuOpen = false"
            >
              <button
                type="button"
                role="menuitem"
                class="plus-menu-item"
                @click="openSlashCommandsFromPlus"
              >
                <span class="plus-menu-badge">/</span>
                <span class="plus-menu-copy">
                  <span class="plus-menu-title">Slash commands</span>
                  <span class="plus-menu-sub">Browse quick &amp; provider commands</span>
                </span>
              </button>
              <button
                type="button"
                role="menuitem"
                class="plus-menu-item"
                @click="triggerAttachFile"
              >
                <span class="plus-menu-badge" aria-hidden="true">
                  <svg
                    viewBox="0 0 24 24"
                    width="13"
                    height="13"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="2"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  >
                    <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z" />
                    <polyline points="14 2 14 8 20 8" />
                  </svg>
                </span>
                <span class="plus-menu-copy">
                  <span class="plus-menu-title">Attach images or files</span>
                  <span class="plus-menu-sub">Images, PDF, DOCX, code, text</span>
                </span>
              </button>
            </div>
          </div>
          <input
            ref="attachInputRef"
            type="file"
            multiple
            class="sr-file-input"
            @change="onAttachFilesSelected"
          />
        </div>
        <div class="composer-actions">
          <select
            :value="currentApprovalMode"
            class="composer-select"
            :class="{ 'auto-mode-select': currentApprovalMode === 'auto' }"
            title="Tool approval mode: Ask for approval or Auto-allow"
            aria-label="Approval mode"
            @change="onApprovalSelectChange"
          >
            <option value="ask">Ask for approval</option>
            <option value="auto">Auto-allow</option>
          </select>
          <div
            v-if="activeChatProvider && activeChatProvider.billingMode === 'subscription'"
            class="ai-picker-wrap"
          >
            <button
              type="button"
              class="composer-select ai-picker-trigger"
              title="Switch subscription account or add another for this AI"
              @click="toggleAccountMenu"
            >
              <span>Subs: {{ currentProfileLabel }}</span>
              <svg
                class="caret"
                :class="{ open: accountMenuOpen }"
                viewBox="0 0 16 16"
                width="12"
                height="12"
                aria-hidden="true"
              >
                <path
                  d="M4 6l4 4 4-4"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.75"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
            <div
              v-if="accountMenuOpen"
              class="ai-picker-menu account-picker-menu"
              @keydown.escape.stop="accountMenuOpen = false"
            >
              <div class="account-menu-head">
                {{ activeChatProvider.displayName }} Accounts
              </div>
              <p class="account-menu-hint">
                {{
                  canMoveChat
                    ? 'Pick an account to continue this chat on it, history included. New chats use it too.'
                    : accountChatId
                      ? 'Applies to new chats. This chat keeps its account.'
                      : 'New chats use the account you pick.'
                }}
              </p>
              <div class="ai-picker-list">
                <div
                  v-for="prof in currentProviderProfiles"
                  :key="prof.id"
                  class="account-picker-row"
                >
                  <button
                    type="button"
                    class="ai-picker-item account-select-btn"
                    :class="{ active: currentProfileId === prof.id }"
                    @click="chooseAccountProfile(prof.id)"
                  >
                    <span>{{ prof.label }}</span>
                    <span v-if="currentProfileId === prof.id" class="ai-picker-group">{{
                      accountChatId ? 'This chat' : 'Active'
                    }}</span>
                  </button>
                  <button
                    v-if="!prof.isDefault"
                    type="button"
                    class="account-mini-btn"
                    title="Open terminal to sign in to this subscription"
                    @click.stop="onSignInProfile(prof.id, prof.label)"
                  >
                    Sign in
                  </button>
                  <button
                    v-if="!prof.isDefault"
                    type="button"
                    class="account-mini-btn danger"
                    title="Remove account profile"
                    @click.stop="onDeleteProfile(prof.id, prof.label)"
                  >
                    ×
                  </button>
                </div>
              </div>
              <div v-if="showCompactSuggestion" class="compact-suggest-bar" role="status">
      <span class="compact-suggest-text">
        Context at {{ compactSuggestionPct }}% — compact to save tokens
      </span>
      <div class="compact-suggest-actions">
        <button
          type="button"
          class="compact-suggest-btn"
          @click="emit('compact-session')"
        >
          {{ compactActionLabel }}
        </button>
        <button
          type="button"
          class="queued-remove"
          title="Dismiss compact suggestion"
          aria-label="Dismiss compact suggestion"
          @click="dismissedCompactSessionId = agents.activeSessionId"
        >
          ×
        </button>
      </div>
    </div>

    <form class="account-add-form" @submit.prevent="onAddAccount">
                <input
                  v-model="newAccountLabel"
                  type="text"
                  class="ai-picker-search"
                  placeholder="Add Subs (e.g. Work Pro)..."
                />
                <button
                  type="submit"
                  class="btn"
                  :disabled="!newAccountLabel.trim()"
                >
                  + Add
                </button>
              </form>
            </div>
          </div>
          <div v-if="aiOptionItems.length > 0" class="ai-picker-wrap">
            <button
              type="button"
              class="composer-select ai-picker-trigger"
              title="Search & select AI provider or Claude model"
              @click="toggleAiMenu"
            >
              <ProviderIcon
                v-if="activeChatProvider"
                :provider="activeChatProvider.provider"
                :size="13"
              />
              <span class="ai-picker-label">{{ currentAiOptionLabel }}</span>
              <svg
                class="caret"
                :class="{ open: aiMenuOpen }"
                viewBox="0 0 16 16"
                width="12"
                height="12"
                aria-hidden="true"
              >
                <path
                  d="M4 6l4 4 4-4"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.75"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
            <div
              v-if="aiMenuOpen"
              class="ai-picker-menu"
              @keydown.escape.stop="aiMenuOpen = false"
            >
              <input
                ref="aiSearchInputRef"
                v-model="aiSearchQuery"
                type="text"
                class="ai-picker-search"
                placeholder="Search model or provider..."
                @keydown.enter.prevent="
                  filteredAiOptions[0] && selectAiOption(filteredAiOptions[0])
                "
              />
              <div class="ai-picker-list">
                <button
                  v-for="item in filteredAiOptions"
                  :key="item.id"
                  type="button"
                  class="ai-picker-item"
                  :class="{
                    active:
                      activeChatProvider?.provider === item.provider &&
                      (item.provider === 'claude-terminal'
                        ? agents.claudeModel === item.model
                        : item.provider === 'codex'
                          ? agents.codexModel === item.model
                          : item.provider === 'antigravity'
                            ? agents.antigravityModel === item.model
                            : (agents.httpModelsByProvider[item.provider] ??
                                filteredAiOptions[0]?.model) === item.model),
                  }"
                  @click="selectAiOption(item)"
                >
                  <span class="ai-picker-item-main">
                    <ProviderIcon :provider="item.provider" :size="14" />
                    <span>{{ item.label }}</span>
                  </span>
                  <span class="ai-picker-group">{{ item.group }}</span>
                </button>
                <div v-if="filteredAiOptions.length === 0" class="ai-picker-empty">
                  No matching options
                </div>
              </div>
            </div>
          </div>
          <ExecutionStrategyPicker :provider="activeChatProvider?.provider ?? null" />
          <select
            v-if="activeChatProvider?.provider === 'claude-terminal'"
            v-model="agents.claudeEffort"
            class="composer-select"
            :title="
              adaptiveEffortActive
                ? 'Adaptive reasoning effort (Auto scales low/medium/high by prompt complexity)'
                : 'Claude Code reasoning effort (--effort)'
            "
            aria-label="Claude Code effort"
          >
            <option value="default">
              {{ adaptiveEffortActive ? 'Effort: Auto' : 'Effort: Default' }}
            </option>
            <option value="low">Low</option>
            <option value="medium">Medium</option>
            <option value="high">High</option>
            <option value="xhigh">XHigh</option>
            <option value="max">Max</option>
          </select>
          <select
            v-else-if="
              activeChatProvider?.provider === 'codex' && (codexEffortOptions?.length ?? 0) > 0
            "
            v-model="agents.codexEffort"
            class="composer-select"
            :title="
              adaptiveEffortActive
                ? 'Adaptive reasoning effort (Auto scales low/medium/high by prompt complexity)'
                : 'Codex reasoning effort'
            "
            aria-label="Codex reasoning effort"
          >
            <option value="default">
              {{ adaptiveEffortActive ? 'Effort: Auto' : 'Effort: Default' }}
            </option>
            <option v-for="e in codexEffortOptions" :key="e" :value="e">
              {{ e.charAt(0).toUpperCase() + e.slice(1) }}
            </option>
          </select>
          <span v-else-if="aiOptionItems.length === 0" class="mono-muted">
            No provider
          </span>
          <button
            v-if="agents.loading"
            type="button"
            class="btn stop-btn"
            :disabled="isStopping"
            :title="isStopping ? 'Stopping…' : 'Stop the reply (Esc). The conversation is kept.'"
            :aria-label="isStopping ? 'Stopping' : 'Stop reply'"
            @click="emit('interrupt')"
          >
            <svg viewBox="0 0 16 16" width="11" height="11" aria-hidden="true">
              <rect
                x="3.5"
                y="3.5"
                width="9"
                height="9"
                rx="1.5"
                fill="none"
                stroke="currentColor"
                stroke-width="1.6"
              />
            </svg>
          </button>
          <button
            type="submit"
            class="btn primary-send"
            :disabled="!canSendPrompt || !promptText.trim()"
            :title="agents.loading ? 'Queue follow-up message' : 'Send message'"
          >
            ↑
          </button>
        </div>
      </div>
    </form>

    <div class="composer-hints">
      <template v-if="hasPendingApproval">
        <span>⌘↵ Allow once · ⇧⌘↵ Always allow</span>
      </template>
      <template v-else-if="agents.loading">
        <span>↵ Queue message · Esc Stop reply</span>
      </template>
      <template v-else>
        <span>↵ Send · ⇧↵ New line · / Commands</span>
      </template>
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

.composer-status-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 0 4px 6px;
  font-size: 11.5px;
}

.composer-status-left {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  font-weight: 500;
  color: var(--text-secondary);
}

.composer-status-left.run {
  color: var(--accent);
}

.composer-status-left.warn {
  color: var(--warn);
}

.composer-status-left.danger {
  color: var(--danger);
}

.composer-status-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: currentColor;
}

.composer-status-queue {
  color: var(--text-muted);
  font-size: 11px;
}

.compact-suggest-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 5px 10px;
  margin-bottom: 6px;
  border: 1px solid var(--border);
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
  border-radius: 5px;
  border: 1px solid var(--border-strong);
  background: var(--bg-app);
  color: var(--text-primary);
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
}

.compact-suggest-btn:hover {
  border-color: var(--accent);
}

.composer-hints {
  padding: 6px 4px 0;
  font-size: 11px;
  color: var(--text-muted);
}




.stop-btn {
  width: 28px;
  height: 28px;
  padding: 0;
  display: grid;
  place-items: center;
  border-radius: 7px;
  border: 1px solid var(--border-strong);
  background: var(--bg-elevated);
  color: var(--text-primary);
  cursor: pointer;
}

.stop-btn:hover {
  border-color: var(--danger);
  color: var(--danger);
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
  border-radius: 999px;
  border: 1px solid var(--border-strong);
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 500;
  cursor: pointer;
  box-shadow: 0 4px 14px rgba(0, 0, 0, 0.28);
}

.jump-bottom-btn:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}

.queued-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  margin-bottom: 6px;
}

.queued-item {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 5px 8px;
  border: 1px solid var(--border);
  border-radius: 8px;
  background: var(--bg-elevated);
  font-size: 11px;
}

.queued-badge {
  flex-shrink: 0;
  font-size: 10px;
  font-weight: 600;
  color: var(--text-muted);
  text-transform: uppercase;
  letter-spacing: 0.04em;
}

.queued-body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.queued-attachments {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.queued-att {
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 11px;
  cursor: pointer;
}

.queued-att:hover {
  color: var(--text-primary);
}

.queued-text {
  flex: 1;
  min-width: 0;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
  color: var(--text-primary);
}

.queued-remove {
  border: none;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  padding: 0 4px;
  font-size: 13px;
  line-height: 1;
}

.queued-remove:hover {
  color: var(--text-primary);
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
  max-height: 240px;
  overflow-y: auto;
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

.composer-box {
  position: relative;
  padding: 10px 12px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.composer-box:focus-within {
  border-color: var(--accent-border);
}

.composer-attachments {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  padding-bottom: 6px;
  border-bottom: 1px solid var(--border-subtle);
}

.composer-textarea::placeholder,
.ai-picker-search::placeholder {
  color: var(--text-muted);
  opacity: 1;
}

.composer-textarea {
  width: 100%;
  min-height: 24px;
  max-height: 240px;
  overflow-y: auto;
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
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.composer-meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.composer-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 8px;
  margin-left: auto;
  max-width: 100%;
}

.composer-select {
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  color: var(--text-secondary);
  font-size: 12px;
  font-family: var(--font-sans);
  font-weight: 500;
  padding: 3px 6px;
  cursor: pointer;
  outline: none;
  max-width: 170px;
}

.composer-select:hover,
.composer-select:focus {
  color: var(--text-primary);
  border-color: var(--border-strong);
}

/* Auto-allow grants unrestricted tool use: amber, not a success colour. */
.auto-mode-select {
  color: var(--warn);
  border-color: color-mix(in srgb, var(--warn) 55%, transparent);
  background-color: color-mix(in srgb, var(--warn) 10%, var(--bg-elevated));
}

.ai-picker-wrap {
  position: relative;
  min-width: 0;
  max-width: 100%;
}

.ai-picker-trigger {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  white-space: nowrap;
  max-width: 100%;
}

.ai-picker-trigger > .ai-picker-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 190px;
}

.ai-picker-trigger .caret {
  display: block;
  flex-shrink: 0;
  color: var(--text-secondary);
  transition: transform 120ms ease, color 120ms ease;
}

.ai-picker-trigger:hover .caret,
.ai-picker-trigger .caret.open {
  color: var(--text-primary);
}

.ai-picker-trigger .caret.open {
  transform: rotate(180deg);
}

.ai-picker-menu {
  position: absolute;
  bottom: calc(100% + 6px);
  left: 0;
  right: auto;
  width: min(250px, 82vw);
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  box-shadow: 0 12px 28px rgba(0, 0, 0, 0.45);
  padding: 6px;
  z-index: 25;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.ai-picker-search {
  width: 100%;
  box-sizing: border-box;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  color: var(--text-primary);
  font-size: 12px;
  padding: 5px 8px;
  outline: none;
}

.ai-picker-search:focus {
  border-color: var(--border-strong);
}

.ai-picker-list {
  max-height: 190px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.ai-picker-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  background: transparent;
  border: none;
  border-radius: 5px;
  padding: 5px 8px;
  color: var(--text-secondary);
  font-size: 12px;
  cursor: pointer;
  text-align: left;
}

.ai-picker-item:hover,
.ai-picker-item.active {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.ai-picker-item-main {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}

.ai-picker-group {
  font-size: 10px;
  color: var(--text-muted);
}

.ai-picker-empty {
  padding: 8px;
  font-size: 11px;
  color: var(--text-muted);
  text-align: center;
}

.account-picker-menu {
  width: min(290px, 88vw);
}

.account-menu-hint {
  margin: 0;
  padding: 0 10px 6px;
  font-size: 11px;
  line-height: 1.4;
  color: var(--text-muted, #888);
}

.account-menu-head {
  font-size: 10px;
  font-weight: 600;
  color: var(--text-muted);
  text-transform: uppercase;
  letter-spacing: 0.04em;
  padding: 2px 4px;
}

.account-picker-row {
  display: flex;
  align-items: center;
  gap: 4px;
}

.account-select-btn {
  flex: 1;
  min-width: 0;
}

.account-mini-btn {
  border: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-secondary);
  border-radius: 5px;
  padding: 3px 6px;
  font-size: 10px;
  cursor: pointer;
  white-space: nowrap;
}

.account-mini-btn:hover {
  border-color: var(--border-strong);
  color: var(--text-primary);
}

.account-mini-btn.danger:hover {
  border-color: var(--danger);
  color: var(--danger);
}

.account-add-form {
  display: flex;
  align-items: center;
  gap: 6px;
  padding-top: 4px;
  border-top: 1px solid var(--border-subtle);
}

.account-add-form .ai-picker-search {
  flex: 1;
  min-width: 0;
}

.plus-menu-wrap {
  position: relative;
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

.plus-btn:hover,
.plus-btn.active {
  color: var(--text-primary);
  border-color: var(--border-strong);
  background: var(--bg-hover);
}

.plus-menu {
  position: absolute;
  bottom: calc(100% + 6px);
  left: 0;
  width: 230px;
  padding: 5px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-elevated);
  box-shadow: 0 12px 28px rgba(0, 0, 0, 0.45);
  z-index: 25;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.plus-menu-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
}

.plus-menu-item:hover {
  background: var(--bg-hover);
}

.plus-menu-badge {
  flex-shrink: 0;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 22px;
  border-radius: 5px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--accent);
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 600;
}

.plus-menu-copy {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.plus-menu-title {
  font-size: 12px;
  font-weight: 500;
  color: var(--text-primary);
}

.plus-menu-sub {
  font-size: 10.5px;
  color: var(--text-muted);
}

.sr-file-input {
  display: none;
}

.file-chip {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 2px 6px 2px 8px;
  border-radius: 5px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  max-width: 200px;
}

.file-chip-thumb {
  width: 18px;
  height: 18px;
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

.composer-box.drop-active {
  border-color: var(--accent);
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
  font-size: 11px;
  color: var(--warn);
  padding: 2px 2px 4px;
}

.file-chip-open {
  background: transparent;
  border: none;
  padding: 0;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 11px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  cursor: pointer;
}

.file-chip-view {
  display: inline-flex;
  align-items: center;
  gap: 5px;
}

.file-chip-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.file-chip-open:hover {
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

.btn {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  padding: 5px 10px;
  font-size: 12px;
  cursor: pointer;
}

.primary-send {
  min-width: 28px;
  height: 26px;
  padding: 0 10px;
  border-radius: 7px;
  background: var(--brand-accent);
  border-color: transparent;
  color: var(--on-brand);
  font-weight: 700;
}

.mono-muted {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}
</style>
