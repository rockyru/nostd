<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import NostdLogo from '../../components/NostdLogo.vue';
import type { AgentApprovalMode, AgentEvent, AgentProviderId, PromptAttachment } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import { requestConfirm } from '../../utils/confirm';
import { attachmentSrc, isImageAttachment } from '../../utils/attachments';
import { renderMarkdownHtml } from '../../utils/markdown';
import TerminalPanel from '../terminal/TerminalPanel.vue';
import AgentDiagnosticsBox from './AgentDiagnosticsBox.vue';
import { useChatAttachments } from './useChatAttachments';
import ToolDiffView from './ToolDiffView.vue';
import AttachmentViewer from './AttachmentViewer.vue';
import QuestionCard from './QuestionCard.vue';
import {
  extractQuestions,
  extractQuickReplyPanel,
  type AgentQuestion,
} from '../../utils/agentQuestions';
import { extractToolDiffs, type ToolDiff } from '../../utils/toolDiff';

const props = defineProps<{
  compact?: boolean;
}>();

const emit = defineEmits<{
  (e: 'close'): void;
}>();

interface ChatTimelineItem {
  id: string;
  kind: 'user' | 'assistant' | 'thought' | 'tool' | 'notice';
  text: string;
  title?: string;
  status?: string;
  raw?: unknown;
  attachments?: PromptAttachment[];
  diffs?: ToolDiff[];
  questions?: AgentQuestion[];
}

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const promptText = ref('');

/** Emitted by the backend when a restored agent could not reopen its context. */
const CONTEXT_RESET_METHOD = 'nostd/context-reset';

/** Events since the agent's current context began (after the last reset marker). */
function eventsInCurrentContext(events: AgentEvent[]): AgentEvent[] {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    if (events[i].method === CONTEXT_RESET_METHOD) return events.slice(i + 1);
  }
  return events;
}
const showInspector = ref(true);
const inspectorTab = ref<'context' | 'terminal'>('context');
const inspectorWidth = ref(310);
let inspectorResizeCleanup: (() => void) | null = null;

function startInspectorResize(ev: MouseEvent): void {
  ev.preventDefault();
  inspectorResizeCleanup?.();
  const startX = ev.clientX;
  const startW = inspectorWidth.value;
  const onMove = (moveEv: MouseEvent) => {
    const delta = startX - moveEv.clientX;
    inspectorWidth.value = Math.max(240, Math.min(640, startW + delta));
  };
  const onUp = () => {
    window.removeEventListener('mousemove', onMove);
    window.removeEventListener('mouseup', onUp);
    inspectorResizeCleanup = null;
  };
  window.addEventListener('mousemove', onMove);
  window.addEventListener('mouseup', onUp);
  inspectorResizeCleanup = onUp;
}

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onApprovalKeydown);
  inspectorResizeCleanup?.();
  if (resizeRafId !== null) {
    cancelAnimationFrame(resizeRafId);
    resizeRafId = null;
  }
});
const showSlashMenu = ref(false);
const slashSelectedIndex = ref(0);
const chatScrollRef = ref<HTMLElement | null>(null);
const stickToBottom = ref(true);
const STICKY_BOTTOM_THRESHOLD_PX = 48;

function isNearBottom(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight <= STICKY_BOTTOM_THRESHOLD_PX;
}

function onChatScroll(): void {
  const el = chatScrollRef.value;
  if (!el) return;
  stickToBottom.value = isNearBottom(el);
}

function scrollToBottom(force = false): void {
  if (!force && !stickToBottom.value) return;
  if (force) {
    stickToBottom.value = true;
  }
  void nextTick(() => {
    const el = chatScrollRef.value;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
  });
}
const promptTextareaRef = ref<HTMLTextAreaElement | null>(null);
const attachInputRef = ref<HTMLInputElement | null>(null);
const aiMenuOpen = ref(false);
const aiSearchQuery = ref('');
const aiSearchInputRef = ref<HTMLInputElement | null>(null);
const dismissedChipPath = ref<string | null>(null);

const visibleActiveChip = computed(() => {
  const tab = workspace.activeTab;
  if (!tab || tab.relativePath === dismissedChipPath.value) return null;
  return tab;
});

const preferredProvider = ref<AgentProviderId>('claude-terminal');

const chatProviders = computed(() =>
  agents.providers.filter(
    (p) => (p.provider === 'claude-terminal' || p.transport === 'acp-v1') && p.enabled,
  ),
);

const activeChatProvider = computed(() => {
  if (agents.activeSession) {
    return agents.providers.find((p) => p.provider === agents.activeSession?.provider);
  }
  return (
    chatProviders.value.find((p) => p.provider === preferredProvider.value) ??
    chatProviders.value[0]
  );
});

const canSendPrompt = computed(() => {
  if (!workspace.workspace) return false;
  if (agents.activeSession) {
    return agents.activeSession.state !== 'auth-required';
  }
  return !agents.loading && Boolean(activeChatProvider.value);
});

const sessionQueuedPrompts = computed(() =>
  agents.queuedPrompts.filter((q) => q.sessionId === agents.activeSessionId),
);

const dismissedQuickReplyItemId = ref<string | null>(null);

const latestQuickReplyPrompt = computed<{
  itemId: string;
  questions: AgentQuestion[];
  replyMap: Record<string, string>;
} | null>(() => {
  if (agents.loading || sessionPermissions.value.length > 0 || !canSendPrompt.value) {
    return null;
  }
  const items = chatTimeline.value;
  if (items.length === 0) return null;
  const last = items[items.length - 1];
  if (last.kind !== 'assistant' || last.id === dismissedQuickReplyItemId.value) {
    return null;
  }
  const panel = extractQuickReplyPanel(last.text);
  if (!panel) return null;
  const replyMap: Record<string, string> = {};
  for (const opt of panel.options) {
    replyMap[opt.label] = opt.reply;
  }
  return {
    itemId: last.id,
    questions: [
      {
        question: panel.question,
        multiSelect: false,
        options: panel.options.map((o) => ({ label: o.label, description: o.description })),
      },
    ],
    replyMap,
  };
});

function onSubmitQuickReply(text: string): void {
  if (latestQuickReplyPrompt.value) {
    dismissedQuickReplyItemId.value = latestQuickReplyPrompt.value.itemId;
  }
  if (text.endsWith(':')) {
    promptText.value = `${text} `;
    void nextTick(() => promptTextareaRef.value?.focus());
    return;
  }
  void onSendPrompt(text);
}

function onSkipQuickReply(): void {
  if (latestQuickReplyPrompt.value) {
    dismissedQuickReplyItemId.value = latestQuickReplyPrompt.value.itemId;
  }
}

const sessionPermissions = computed(() =>
  agents.pendingPermissions.filter((p) => p.sessionId === agents.activeSessionId),
);

const openApprovalMenuKey = ref<string | null>(null);

const approvalAgentDisplayName = computed(() => {
  const provider = agents.activeSession?.provider ?? activeChatProvider.value?.provider;
  if (provider === 'claude-terminal') return 'Claude';
  if (provider === 'antigravity') return 'Antigravity';
  if (provider === 'codex') return 'Codex';
  return agents.activeSession?.agentName ?? 'Agent';
});

function isShellApprovalTool(toolName: string): boolean {
  const lower = toolName.toLowerCase();
  return (
    lower === 'execute' ||
    lower === 'bash' ||
    lower === 'shell' ||
    lower.includes('command') ||
    lower.includes('terminal')
  );
}

function approvalHeadline(toolName: string): string {
  if (isShellApprovalTool(toolName)) {
    return `Allow ${approvalAgentDisplayName.value} to run this command?`;
  }
  return `Allow ${approvalAgentDisplayName.value} to use ${toolName}?`;
}

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function highlightShellCommand(raw: string): string {
  const tokens = raw.match(/(\s+|&&|\|\||[|><;]+|"[^"]*"|'[^']*'|\S+)/g) ?? [raw];
  let expectCmd = true;
  return tokens
    .map((tok) => {
      if (/^\s+$/.test(tok)) return tok;
      if (/^(&&|\|\||[|><;]+)$/.test(tok)) {
        expectCmd = /^(&&|\|\||[|;]+)$/.test(tok);
        return `<span class="cmd-op">${escapeHtml(tok)}</span>`;
      }
      if (expectCmd) {
        expectCmd = false;
        return `<span class="cmd-bin">${escapeHtml(tok)}</span>`;
      }
      if (tok.startsWith('"') || tok.startsWith("'") || tok.includes('/') || tok.startsWith('-')) {
        return `<span class="cmd-arg">${escapeHtml(tok)}</span>`;
      }
      return `<span class="cmd-arg">${escapeHtml(tok)}</span>`;
    })
    .join('');
}

function toggleApprovalMenu(key: string): void {
  openApprovalMenuKey.value = openApprovalMenuKey.value === key ? null : key;
}

function respondAndCloseApproval(
  sessionId: string,
  requestId: unknown,
  decision: 'allow-once' | 'allow-always' | 'deny',
): void {
  openApprovalMenuKey.value = null;
  void agents.respondPermission(sessionId, requestId, decision);
}

function onApprovalKeydown(ev: KeyboardEvent): void {
  if (sessionPermissions.value.length === 0) return;
  if (!(ev.metaKey || ev.ctrlKey) || ev.key !== 'Enter') return;
  const activeTag = (document.activeElement as HTMLElement | null)?.tagName;
  if (activeTag === 'TEXTAREA' && promptText.value.trim().length > 0) return;
  const first = sessionPermissions.value[0];
  if (!first) return;
  ev.preventDefault();
  respondAndCloseApproval(
    first.sessionId,
    first.requestId,
    ev.shiftKey ? 'allow-always' : 'allow-once',
  );
}

watch(
  () => sessionPermissions.value.length,
  (len, prev) => {
    if (len > prev) {
      scrollToBottom(true);
    }
    if (len === 0) {
      openApprovalMenuKey.value = null;
    }
  },
);

const currentApprovalMode = computed<AgentApprovalMode>(
  () => agents.activeSession?.approvalMode ?? agents.approvalMode,
);

function onApprovalModeChange(event: Event): void {
  const mode = (event.target as HTMLSelectElement).value as AgentApprovalMode;
  void agents.setApprovalMode(mode);
}

interface SlashCommandOption {
  cmd: string;
  label: string;
  prompt?: string;
  native?: boolean;
}

const slashCommands: SlashCommandOption[] = [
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

const BUILTIN_CLAUDE_COMMANDS: SlashCommandOption[] = [
  { cmd: '/compact', label: 'Claude: Compact conversation', native: true },
  { cmd: '/code-review', label: 'Claude: Code review', native: true },
  { cmd: '/security-review', label: 'Claude: Security review', native: true },
  { cmd: '/simplify', label: 'Claude: Simplify code', native: true },
  { cmd: '/verify', label: 'Claude: Verify changes', native: true },
  { cmd: '/debug', label: 'Claude: Debug issue', native: true },
  { cmd: '/ultrareview', label: 'Claude: Deep multi-agent review', native: true },
  { cmd: '/insights', label: 'Claude: Session insights', native: true },
  { cmd: '/context', label: 'Claude: Inspect context usage', native: true },
  { cmd: '/doctor', label: 'Claude: Run diagnostics', native: true },
  { cmd: '/init', label: 'Claude: Initialize CLAUDE.md', native: true },
  { cmd: '/model', label: 'Claude: Switch or inspect model', native: true },
  { cmd: '/effort', label: 'Claude: Set reasoning effort', native: true },
];

onMounted(() => {
  window.addEventListener('keydown', onApprovalKeydown);
  if (agents.providers.length === 0) {
    void agents.refreshProviders();
  }
  if (workspace.workspace && !workspace.gitSummary) {
    void workspace.refreshGit();
  }
});

function extractTextFromUpdate(u: Record<string, unknown>): string {
  const content = u.content;
  if (typeof content === 'string') return content;
  if (Array.isArray(content)) {
    return content
      .map((part) => {
        if (typeof part === 'string') return part;
        if (part && typeof part === 'object' && typeof (part as Record<string, unknown>).text === 'string') {
          return (part as Record<string, unknown>).text as string;
        }
        return '';
      })
      .join('');
  }
  if (content && typeof content === 'object') {
    const cObj = content as Record<string, unknown>;
    if (typeof cObj.text === 'string') return cObj.text;
  }
  for (const key of ['text', 'delta', 'message', 'prompt']) {
    if (typeof u[key] === 'string') {
      return u[key] as string;
    }
  }
  return '';
}

function formatToolTitle(u: Record<string, unknown>): string {
  if (typeof u.title === 'string' && u.title.trim()) return u.title.trim();
  if (typeof u.toolName === 'string' && u.toolName.trim()) return u.toolName.trim();
  if (typeof u.name === 'string' && u.name.trim()) return u.name.trim();
  const args = (u.args ?? u.rawInput) as Record<string, unknown> | undefined;
  if (args && typeof args === 'object') {
    const cmd = args.CommandLine ?? args.command ?? args.Path ?? args.path;
    if (typeof cmd === 'string' && cmd.trim()) {
      return cmd.trim().slice(0, 90);
    }
  }
  if (typeof u.kind === 'string' && u.kind.trim()) return u.kind.trim();
  return 'Tool step';
}

const chatTimeline = computed<ChatTimelineItem[]>(() => {
  const sid = agents.activeSessionId;
  if (!sid) return [];

  const events: AgentEvent[] = agents.activeDetail?.events ?? [];
  const prompts = agents.userPrompts.filter((p) => p.sessionId === sid);
  const items: ChatTimelineItem[] = [];
  let promptIdx = 0;

  const flushPromptsUpTo = (seq: number) => {
    while (promptIdx < prompts.length && prompts[promptIdx].afterSequence <= seq) {
      const p = prompts[promptIdx];
      items.push({
        id: p.id,
        kind: 'user',
        text: p.text,
        attachments: p.attachments,
      });
      promptIdx += 1;
    }
  };

  flushPromptsUpTo(0);

  for (const ev of events) {
    flushPromptsUpTo(ev.sequence - 1);
    if (ev.method === 'claude/usage' || ev.method === 'acp/models' || ev.method === 'acp/usage') {
      continue;
    }
    if (ev.method === CONTEXT_RESET_METHOD) {
      const reason = (ev.payload as Record<string, unknown> | null)?.reason;
      items.push({
        id: `notice-${ev.sequence}`,
        kind: 'notice',
        text: typeof reason === 'string' ? reason : 'The agent started a fresh context.',
      });
      continue;
    }

    const payload = ev.payload as Record<string, unknown> | null;
    const update =
      payload && typeof payload === 'object' && payload.update && typeof payload.update === 'object'
        ? (payload.update as Record<string, unknown>)
        : payload && typeof payload === 'object'
          ? payload
          : {};

    const updateType = String(update.sessionUpdate ?? update.type ?? ev.method ?? '');
    if (
      updateType === 'available_commands_update' ||
      updateType === 'usage_update' ||
      updateType === 'current_mode_update' ||
      updateType === 'config_option_update'
    ) {
      continue;
    }
    const text = extractTextFromUpdate(update);

    if (
      updateType === 'agent_message_chunk' ||
      updateType === 'agent_message' ||
      updateType === 'assistant_message'
    ) {
      if (!text) continue;
      const last = items[items.length - 1];
      if (last && last.kind === 'assistant') {
        last.text += text;
      } else {
        items.push({
          id: `msg-${ev.sequence}`,
          kind: 'assistant',
          text,
        });
      }
      continue;
    }

    if (updateType === 'agent_thought_chunk' || updateType === 'thought') {
      if (!text) continue;
      const last = items[items.length - 1];
      if (last && last.kind === 'thought') {
        last.text += text;
      } else {
        items.push({
          id: `thought-${ev.sequence}`,
          kind: 'thought',
          title: 'Thinking',
          text,
        });
      }
      continue;
    }

    if (updateType === 'user_message_chunk') {
      continue;
    }

    // Tool call / tool update / other protocol step
    const toolId = typeof update.toolCallId === 'string' ? update.toolCallId : null;
    const title = formatToolTitle(update);
    const status = typeof update.status === 'string' ? update.status : undefined;

    const diffs = extractToolDiffs(update);
    const questions = extractQuestions(update);

    if (toolId) {
      const existingTool = items.find((i) => i.kind === 'tool' && i.id === `tool-${toolId}`);
      if (existingTool) {
        if (title !== 'Tool step') existingTool.title = title;
        if (status) existingTool.status = status;
        // Status-only updates must not wipe the input/diff from the original call.
        existingTool.raw = { ...(existingTool.raw as Record<string, unknown>), ...update };
        if (diffs.length > 0) existingTool.diffs = diffs;
        if (questions.length > 0) existingTool.questions = questions;
        continue;
      }
    }

    items.push({
      id: toolId ? `tool-${toolId}` : `step-${ev.sequence}`,
      kind: 'tool',
      title,
      status,
      text: '',
      raw: update,
      diffs: diffs.length > 0 ? diffs : undefined,
      questions: questions.length > 0 ? questions : undefined,
    });
  }

  flushPromptsUpTo(Number.MAX_SAFE_INTEGER);
  return items;
});

type TimelineBlock =
  | { kind: 'item'; id: string; item: ChatTimelineItem }
  | { kind: 'tools'; id: string; items: ChatTimelineItem[] };

function isPlainToolStep(item: ChatTimelineItem): boolean {
  return item.kind === 'tool' && !item.questions?.length && !item.diffs?.length;
}

/** Consecutive plain tool steps collapse into one compact activity card. */
const timelineBlocks = computed<TimelineBlock[]>(() => {
  const blocks: TimelineBlock[] = [];
  for (const item of chatTimeline.value) {
    if (isPlainToolStep(item)) {
      const last = blocks[blocks.length - 1];
      if (last && last.kind === 'tools') {
        last.items.push(item);
      } else {
        blocks.push({ kind: 'tools', id: `tools-${item.id}`, items: [item] });
      }
    } else {
      blocks.push({ kind: 'item', id: item.id, item });
    }
  }
  return blocks;
});

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function toolInput(item: ChatTimelineItem): Record<string, unknown> | null {
  const raw = asRecord(item.raw);
  return asRecord(raw?.rawInput) ?? asRecord(raw?.args) ?? asRecord(raw?.input);
}

/** One-line preview of what the tool acted on (command, path, pattern...). */
function toolDetail(item: ChatTimelineItem): string {
  const input = toolInput(item);
  if (!input) return '';
  for (const key of ['command', 'CommandLine', 'file_path', 'path', 'Path', 'pattern', 'url', 'query', 'description']) {
    const v = input[key];
    if (typeof v === 'string' && v.trim()) {
      const oneLine = v.trim().replace(/\s+/g, ' ');
      // Skip echoing the title (some agents put the command in both).
      if (oneLine !== item.title) return oneLine;
    }
  }
  return '';
}

/** Text output of a tool call, if the agent reported any. */
function toolOutput(item: ChatTimelineItem): string {
  const raw = asRecord(item.raw);
  if (!raw) return '';
  const parts: string[] = [];
  if (Array.isArray(raw.content)) {
    for (const c of raw.content) {
      const block = asRecord(asRecord(c)?.content) ?? asRecord(c);
      if (block && typeof block.text === 'string') parts.push(block.text);
    }
  }
  if (parts.length === 0) {
    const out = raw.rawOutput;
    if (typeof out === 'string') parts.push(out);
    else if (asRecord(out) && typeof asRecord(out)?.output === 'string') {
      parts.push(asRecord(out)?.output as string);
    }
  }
  return parts.join('\n').trim();
}

function toolStatusClass(status: string | undefined): string {
  if (status === 'completed') return 'ok';
  if (status === 'failed' || status === 'error' || status === 'canceled') return 'fail';
  return 'run';
}

function toolGroupSummary(items: ChatTimelineItem[]): string {
  const counts = new Map<string, number>();
  for (const i of items) {
    const name = i.title ?? 'Tool';
    counts.set(name, (counts.get(name) ?? 0) + 1);
  }
  const names = [...counts.entries()].map(([n, c]) => (c > 1 ? `${n} ×${c}` : n));
  return names.slice(0, 3).join(', ') + (names.length > 3 ? ', …' : '');
}

watch(
  () => [
    chatTimeline.value.length,
    chatTimeline.value[chatTimeline.value.length - 1]?.text,
    chatTimeline.value[chatTimeline.value.length - 1]?.status,
    agents.loading,
  ],
  () => {
    scrollToBottom(false);
  },
);

watch(
  () => agents.activeSessionId,
  () => {
    scrollToBottom(true);
  },
);

watch(
  () => workspace.activeTab?.relativePath,
  () => {
    dismissedChipPath.value = null;
  },
);

const markdownCache = new Map<string, string>();
function cachedMarkdownHtml(text: string): string {
  const hit = markdownCache.get(text);
  if (hit !== undefined) return hit;
  const html = renderMarkdownHtml(text);
  if (markdownCache.size >= 200) {
    const oldest = markdownCache.keys().next().value;
    if (oldest !== undefined) markdownCache.delete(oldest);
  }
  markdownCache.set(text, html);
  return html;
}

const openRawEvents = ref<Record<string, boolean>>({});
function onToggleRawEvent(id: string, ev: Event): void {
  const isOpen = (ev.target as HTMLDetailsElement | null)?.open ?? false;
  if (isOpen) {
    openRawEvents.value = { ...openRawEvents.value, [id]: true };
  }
}

let resizeRafId: number | null = null;
watch(promptText, () => {
  if (resizeRafId !== null) return;
  resizeRafId = requestAnimationFrame(() => {
    resizeRafId = null;
    resizeComposer();
  });
});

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
        void onSendPrompt();
        return;
      }
      selectSlashOption(selected);
      return;
    }
  }
  void onSendPrompt();
}

function selectSlashOption(item: SlashCommandOption): void {
  showSlashMenu.value = false;
  if (item.prompt && !item.native) {
    void onSendPrompt(item.prompt);
    return;
  }
  promptText.value = `${item.cmd} `;
  void nextTick(() => {
    resizeComposer();
    promptTextareaRef.value?.focus();
  });
}

function selectChatProvider(provider: AgentProviderId): void {
  preferredProvider.value = provider;
  if (agents.activeSession?.provider === provider) return;
  const existing = [...agents.sessions]
    .reverse()
    .find((s) => s.provider === provider && s.state !== 'closed');
  if (existing) {
    agents.openSession(existing.id);
  } else {
    agents.startNewChat();
  }
}

function startNewChatForActiveProvider(): void {
  if (agents.activeSession) {
    preferredProvider.value = agents.activeSession.provider;
  }
  agents.startNewChat();
}

function sessionTabLabel(sessionId: string, provider: AgentProviderId, idx: number): string {
  const firstPrompt = agents.userPrompts.find((p) => p.sessionId === sessionId)?.text;
  const prefix = providerShortLabel(provider);
  if (firstPrompt) {
    const clean = firstPrompt.replace(/\s+/g, ' ').trim();
    const short = clean.length > 26 ? `${clean.slice(0, 26)}…` : clean;
    return `${prefix}: ${short}`;
  }
  return `${prefix} #${idx + 1}`;
}

function providerShortLabel(provider: AgentProviderId): string {
  if (provider === 'claude-terminal') return 'Claude Code';
  if (provider === 'antigravity') return 'Antigravity';
  return provider;
}

function triggerAttachFile(): void {
  attachInputRef.value?.click();
}

const {
  attachments: chatAttachments,
  notice: attachNotice,
  dragDepth: attachDragDepth,
  onFilesSelected: onAttachFilesSelected,
  onDragEnter: onComposerDragEnter,
  onDragOver: onComposerDragOver,
  onDragLeave: onComposerDragLeave,
  onDrop: onComposerDrop,
  remove: removeAttachmentChip,
  clear: clearAttachments,
  buildPrompt,
} = useChatAttachments();

const viewingAttachment = ref<PromptAttachment | null>(null);

/** Question cards followed by any later user message count as answered. */
const answeredQuestionIds = computed(() => {
  const ids = new Set<string>();
  let userSeen = false;
  for (let i = chatTimeline.value.length - 1; i >= 0; i -= 1) {
    const item = chatTimeline.value[i];
    if (item.kind === 'user') userSeen = true;
    else if (userSeen && item.questions?.length) ids.add(item.id);
  }
  return ids;
});

async function onAnswerQuestions(text: string): Promise<void> {
  scrollToBottom(true);
  // Queued by the store if the agent is still mid-turn.
  await agents.sendPrompt(text);
}

async function onSendPrompt(preset?: string): Promise<void> {
  const raw = (preset ?? promptText.value).trim();
  if (!raw || !workspace.workspace) return;

  const matchedSlash = slashCommands.find((item) => item.cmd === raw);
  const baseText = matchedSlash?.prompt ?? raw;
  const built = buildPrompt(baseText);
  const text = built.text;
  const binaryAttachments = preset ? [] : built.binary;

  if (!preset) {
    promptText.value = '';
    clearAttachments();
  }
  showSlashMenu.value = false;

  if (!agents.activeSession) {
    if (!activeChatProvider.value) return;
    await agents.startAcpSession(activeChatProvider.value.provider);
  }
  scrollToBottom(true);
  await agents.sendPrompt(text, binaryAttachments);
}

interface AiOptionItem {
  id: string;
  provider: AgentProviderId;
  model: string;
  label: string;
  group: string;
}

const DEFAULT_AGY_MODELS: Array<{ modelId: string; name: string }> = [
  { modelId: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' },
  { modelId: 'gemini-4-carbon-high', name: 'Gemini 4 Carbon (High)' },
  { modelId: 'gemini-4-argon-high', name: 'Gemini 4 Argon (High)' },
  { modelId: 'gemini-4-hydrogen-high', name: 'Gemini 4 Hydrogen (High)' },
  { modelId: 'gemini-4-hydrogen-xhigh', name: 'Gemini 4 Hydrogen (XHigh)' },
  { modelId: 'gemini-3.8-flash-high', name: 'Gemini 3.8 Flash (High)' },
  { modelId: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)' },
  { modelId: 'claude-opus-5-5-high', name: 'Claude Opus 5.5 (High)' },
  { modelId: 'claude-sonnet-5-5-high', name: 'Claude Sonnet 5.5 (High)' },
  { modelId: 'gpt-oss-120b-medium', name: 'GPT-OSS 120B (Medium)' },
];

const acpAvailableModels = computed(() => {
  const events = agents.activeDetail?.events ?? [];
  const modelEv = [...events].reverse().find((e) => e.method === 'acp/models');
  const p = modelEv?.payload as Record<string, unknown> | undefined;
  if (p && Array.isArray(p.availableModels)) {
    return p.availableModels
      .filter((m): m is Record<string, unknown> => Boolean(m && typeof m === 'object'))
      .map((m) => ({
        modelId: String(m.modelId ?? ''),
        name: String(m.name ?? m.modelId ?? ''),
      }))
      .filter((m) => m.modelId);
  }
  return DEFAULT_AGY_MODELS;
});

const aiOptionItems = computed<AiOptionItem[]>(() => {
  const active = activeChatProvider.value?.provider;
  if (active === 'claude-terminal') {
    return [
      {
        id: 'claude:default',
        provider: 'claude-terminal',
        model: 'default',
        label: claudeUsage.value?.model
          ? `Claude · ${claudeUsage.value.model}`
          : 'Claude · Default',
        group: 'Claude Code',
      },
      { id: 'claude:sonnet', provider: 'claude-terminal', model: 'sonnet', label: 'Claude · Sonnet', group: 'Claude Code' },
      { id: 'claude:opus', provider: 'claude-terminal', model: 'opus', label: 'Claude · Opus', group: 'Claude Code' },
      { id: 'claude:haiku', provider: 'claude-terminal', model: 'haiku', label: 'Claude · Haiku', group: 'Claude Code' },
      { id: 'claude:fable', provider: 'claude-terminal', model: 'fable', label: 'Claude · Fable', group: 'Claude Code' },
    ];
  }
  if (active === 'antigravity') {
    return acpAvailableModels.value.map((m) => ({
      id: `antigravity:${m.modelId}`,
      provider: 'antigravity',
      model: m.modelId,
      label: m.name,
      group: 'Antigravity',
    }));
  }
  return [];
});

const accountMenuOpen = ref(false);
const newAccountLabel = ref('');

const currentProviderProfiles = computed(() => {
  const provider = activeChatProvider.value?.provider;
  if (!provider) return [];
  return (
    agents.profilesByProvider[provider] ?? [
      { id: 'default', provider, label: 'Default', configDir: null, isDefault: true },
    ]
  );
});

const currentProfileId = computed(() => {
  const provider = activeChatProvider.value?.provider;
  return provider ? agents.getActiveProfileId(provider) : 'default';
});

const currentProfileLabel = computed(() => {
  const found = currentProviderProfiles.value.find((p) => p.id === currentProfileId.value);
  return found ? found.label : 'Default';
});

watch(
  () => activeChatProvider.value?.provider,
  (provider) => {
    accountMenuOpen.value = false;
    aiMenuOpen.value = false;
    if (provider) {
      void agents.loadProfiles(provider);
    }
  },
  { immediate: true },
);

function toggleAccountMenu(): void {
  accountMenuOpen.value = !accountMenuOpen.value;
  if (accountMenuOpen.value) {
    aiMenuOpen.value = false;
    const provider = activeChatProvider.value?.provider;
    if (provider) void agents.loadProfiles(provider);
  }
}

async function chooseAccountProfile(profileId: string): Promise<void> {
  const provider = activeChatProvider.value?.provider;
  if (!provider) return;
  await agents.selectProfile(provider, profileId);
  accountMenuOpen.value = false;
}

async function onAddAccount(): Promise<void> {
  const provider = activeChatProvider.value?.provider;
  const label = newAccountLabel.value.trim();
  if (!provider || !label) return;
  newAccountLabel.value = '';
  const created = await agents.createProfile(provider, label, true);
  if (created) {
    accountMenuOpen.value = false;
    if (!props.compact) {
      showInspector.value = true;
      inspectorTab.value = 'terminal';
    } else {
      void workspace.updateSettings({ showTerminal: true });
    }
  }
}

function onSignInProfile(profileId: string, label: string): void {
  const provider = activeChatProvider.value?.provider;
  if (!provider) return;
  if (agents.signInProfile(provider, profileId, label)) {
    accountMenuOpen.value = false;
    if (!props.compact) {
      showInspector.value = true;
      inspectorTab.value = 'terminal';
    } else {
      void workspace.updateSettings({ showTerminal: true });
    }
  }
}

async function onDeleteProfile(profileId: string, label: string): Promise<void> {
  const provider = activeChatProvider.value?.provider;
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

const filteredAiOptions = computed(() => {
  const q = aiSearchQuery.value.trim().toLowerCase();
  if (!q) return aiOptionItems.value;
  return aiOptionItems.value.filter(
    (item) => item.label.toLowerCase().includes(q) || item.model.toLowerCase().includes(q),
  );
});

const currentAiOptionLabel = computed(() => {
  if (activeChatProvider.value?.provider === 'antigravity') {
    const picked = acpAvailableModels.value.find((m) => m.modelId === agents.antigravityModel);
    return picked ? picked.name : 'Antigravity (ACP)';
  }
  if (activeChatProvider.value?.provider === 'claude-terminal') {
    if (agents.claudeModel !== 'default') return `Claude · ${agents.claudeModel}`;
    return claudeUsage.value?.model ? `Claude · ${claudeUsage.value.model}` : 'Claude · Default';
  }
  return 'Select AI';
});

function toggleAiMenu(): void {
  aiMenuOpen.value = !aiMenuOpen.value;
  if (aiMenuOpen.value) {
    aiSearchQuery.value = '';
    void nextTick(() => aiSearchInputRef.value?.focus());
  }
}

async function chooseAiOption(item: AiOptionItem): Promise<void> {
  if (item.provider !== activeChatProvider.value?.provider) {
    selectChatProvider(item.provider);
  }
  if (item.provider === 'claude-terminal') {
    agents.claudeModel = item.model;
  } else if (item.provider === 'antigravity') {
    agents.antigravityModel = item.model;
    if (agents.activeSession && agents.activeSession.provider === 'antigravity') {
      await agents.setSessionModel(agents.activeSession.id, item.model);
    }
  }
  aiMenuOpen.value = false;
}

function formatTokens(count: number): string {
  if (count >= 1_000_000) return `${(count / 1_000_000).toFixed(count % 1_000_000 === 0 ? 0 : 1)}M`;
  if (count >= 1_000) return `${(count / 1_000).toFixed(1)}k`;
  return String(count);
}

function formatResetTime(epochSeconds: unknown): string | null {
  if (typeof epochSeconds !== 'number' || !Number.isFinite(epochSeconds) || epochSeconds <= 0) {
    return null;
  }
  const diffMs = epochSeconds * 1000 - Date.now();
  if (diffMs <= 0) return 'Resets soon';
  const totalMins = Math.round(diffMs / 60_000);
  if (totalMins < 60) return `Resets in ${totalMins}m`;
  const hours = Math.floor(totalMins / 60);
  const mins = totalMins % 60;
  if (hours < 24) {
    return mins > 0 ? `Resets in ${hours}h ${mins}m` : `Resets in ${hours}h`;
  }
  const dt = new Date(epochSeconds * 1000);
  return `Resets ${dt.toLocaleString(undefined, {
    month: 'short',
    day: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })}`;
}

const acpUsage = computed(() => {
  const events = eventsInCurrentContext(agents.activeDetail?.events ?? []);
  let used = 0;
  let size = 0;
  let inputTokens = 0;
  let outputTokens = 0;
  let cachedReadTokens = 0;
  let cachedWriteTokens = 0;
  let thoughtTokens = 0;
  let totalTokens = 0;
  let hasAny = false;

  for (const ev of events) {
    const p = ev.payload as Record<string, unknown> | null;
    if (!p) continue;
    const upd = (p.update ?? p) as Record<string, unknown>;
    if (upd?.sessionUpdate === 'usage_update') {
      hasAny = true;
      if (typeof upd.used === 'number') used = upd.used;
      if (typeof upd.size === 'number') size = upd.size;
    }
    if (ev.method === 'acp/usage' && p.usage && typeof p.usage === 'object') {
      hasAny = true;
      const u = p.usage as Record<string, unknown>;
      inputTokens = Number(u.inputTokens ?? inputTokens);
      outputTokens = Number(u.outputTokens ?? outputTokens);
      cachedReadTokens = Number(u.cachedReadTokens ?? cachedReadTokens);
      cachedWriteTokens = Number(u.cachedWriteTokens ?? cachedWriteTokens);
      thoughtTokens = Number(u.thoughtTokens ?? thoughtTokens);
      totalTokens = Number(u.totalTokens ?? inputTokens + outputTokens);
      if (used === 0 && totalTokens > 0) used = totalTokens;
    }
  }

  if (!hasAny) return null;
  const effectiveWindow = size > 0 ? size : 1_048_576;
  const contextUsed = used > 0 ? used : totalTokens;
  const contextPct = Math.min(100, Math.round((contextUsed / effectiveWindow) * 1000) / 10);

  return {
    model: currentAiOptionLabel.value,
    contextUsed,
    contextWindow: effectiveWindow,
    contextPct,
    inputTokens,
    outputTokens,
    cachedReadTokens,
    cachedWriteTokens,
    thoughtTokens,
  };
});

const claudeUsage = computed(() => {
  const events = eventsInCurrentContext(agents.activeDetail?.events ?? []);
  const usageEvents = events.filter((e) => e.method === 'claude/usage');
  if (usageEvents.length === 0) return null;

  let model = '';
  let version = '';
  let inputTokens = 0;
  let outputTokens = 0;
  let cacheReadTokens = 0;
  let cacheCreationTokens = 0;
  let contextWindow = 0;
  let fiveHourPct: number | null = null;
  let sevenDayPct: number | null = null;
  let fiveHourReset: string | null = null;
  let sevenDayReset: string | null = null;
  let numTurns = 0;
  const discoveredCommands: string[] = [];

  for (const ev of usageEvents) {
    const p = (ev.payload ?? {}) as Record<string, unknown>;
    if (typeof p.model === 'string' && p.model) model = p.model;
    if (typeof p.version === 'string' && p.version) version = p.version;
    if (typeof p.numTurns === 'number') numTurns += p.numTurns;
    if (Array.isArray(p.slashCommands)) {
      for (const c of p.slashCommands) {
        if (typeof c === 'string' && c.trim() && !c.startsWith('__')) {
          discoveredCommands.push(c.startsWith('/') ? c : `/${c}`);
        }
      }
    }

    const u = p.usage as Record<string, unknown> | undefined;
    if (u && typeof u === 'object') {
      inputTokens = Number(u.input_tokens ?? inputTokens);
      outputTokens = Number(u.output_tokens ?? outputTokens);
      cacheReadTokens = Number(u.cache_read_input_tokens ?? cacheReadTokens);
      cacheCreationTokens = Number(u.cache_creation_input_tokens ?? cacheCreationTokens);
    }

    const mu = p.modelUsage as Record<string, Record<string, unknown>> | undefined;
    if (mu && typeof mu === 'object') {
      const entry = (model && mu[model]) || Object.values(mu)[0];
      if (entry && typeof entry.contextWindow === 'number') {
        contextWindow = entry.contextWindow;
      }
    }

    const rl = p.rateLimit as Record<string, unknown> | undefined;
    const windows = rl?.unifiedWindows as Record<string, Record<string, unknown>> | undefined;
    if (windows) {
      const five = windows.five_hour?.utilization;
      const seven = windows.seven_day?.utilization;
      if (typeof five === 'number') fiveHourPct = Math.round(five * 100);
      if (typeof seven === 'number') sevenDayPct = Math.round(seven * 100);
      fiveHourReset = formatResetTime(windows.five_hour?.resetsAt) ?? fiveHourReset;
      sevenDayReset = formatResetTime(windows.seven_day?.resetsAt) ?? sevenDayReset;
    }
  }

  const contextTokens = inputTokens + cacheCreationTokens + cacheReadTokens + outputTokens;
  const effectiveWindow = contextWindow > 0 ? contextWindow : 200_000;
  const contextPct = Math.min(100, Math.round((contextTokens / effectiveWindow) * 1000) / 10);

  return {
    model,
    version,
    contextTokens,
    contextWindow: effectiveWindow,
    hasKnownWindow: contextWindow > 0,
    contextPct,
    inputTokens,
    outputTokens,
    cacheReadTokens,
    cacheCreationTokens,
    fiveHourPct,
    sevenDayPct,
    fiveHourReset,
    sevenDayReset,
    numTurns,
    discoveredCommands,
  };
});

const DEFAULT_AGY_COMMANDS: SlashCommandOption[] = [
  { cmd: '/swarm', label: 'Antigravity: Multi-agent swarm', native: true },
  { cmd: '/run-workflow', label: 'Antigravity: Dynamic workflow', native: true },
  { cmd: '/find-skills', label: 'Antigravity: Discover skills', native: true },
  { cmd: '/web-perf', label: 'Antigravity: Web performance audit', native: true },
  { cmd: '/workers-best-practices', label: 'Cloudflare Workers best practices', native: true },
  { cmd: '/workers-development', label: 'Cloudflare Workers local dev', native: true },
  { cmd: '/frameworks-on-cloudflare', label: 'Frameworks on Cloudflare', native: true },
  { cmd: '/nextjs-on-cloudflare', label: 'Next.js on Cloudflare', native: true },
  { cmd: '/sandbox-sdk', label: 'Cloudflare Sandbox SDK', native: true },
  { cmd: '/durable-objects', label: 'Cloudflare Durable Objects', native: true },
  { cmd: '/cf-cli', label: 'Cloudflare CLI', native: true },
  { cmd: '/wrangler', label: 'Wrangler CLI', native: true },
  { cmd: '/planetscale-safe-orchestrator', label: 'PlanetScale safe assessment', native: true },
];

const agySlashCommands = computed<SlashCommandOption[]>(() => {
  const events = agents.activeDetail?.events ?? [];
  const out: SlashCommandOption[] = [];
  for (const ev of events) {
    const p = ev.payload as Record<string, unknown> | null;
    const upd = (p?.update ?? p) as Record<string, unknown> | null;
    if (upd?.sessionUpdate === 'available_commands_update' && Array.isArray(upd.availableCommands)) {
      for (const entry of upd.availableCommands) {
        if (entry && typeof entry === 'object') {
          const item = entry as Record<string, unknown>;
          const rawName = String(item.name ?? '').trim();
          if (!rawName) continue;
          const cmd = rawName.startsWith('/') ? rawName : `/${rawName}`;
          const label = String(item.description ?? 'Antigravity command').trim();
          out.push({ cmd, label, native: true });
        }
      }
    }
  }
  return out.length > 0 ? out : DEFAULT_AGY_COMMANDS;
});

const filteredSlashOptions = computed<SlashCommandOption[]>(() => {
  if (!showSlashMenu.value) return [];
  const byCmd = new Map<string, SlashCommandOption>();
  for (const item of slashCommands) byCmd.set(item.cmd, item);
  if (activeChatProvider.value?.provider === 'claude-terminal') {
    for (const item of BUILTIN_CLAUDE_COMMANDS) {
      if (!byCmd.has(item.cmd)) byCmd.set(item.cmd, item);
    }
    for (const cmd of claudeUsage.value?.discoveredCommands ?? []) {
      if (!byCmd.has(cmd)) {
        byCmd.set(cmd, { cmd, label: 'Claude Code command', native: true });
      }
    }
  } else if (activeChatProvider.value?.provider === 'antigravity') {
    for (const item of agySlashCommands.value) {
      if (!byCmd.has(item.cmd)) {
        byCmd.set(item.cmd, item);
      }
    }
  }
  const all = Array.from(byCmd.values());
  const q = promptText.value.trim().toLowerCase();
  if (!q.startsWith('/') || q === '/') return all;
  return all.filter((item) => item.cmd.toLowerCase().includes(q));
});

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
          {{ activeChatProvider ? 'ready' : 'cli not installed' }}
        </span>
      </div>

      <div class="header-actions">
        <div
          v-if="chatProviders.length > 0"
          class="mode-switch"
          role="group"
          aria-label="Agent provider"
        >
          <button
            v-for="p in chatProviders"
            :key="p.provider"
            type="button"
            class="seg-btn"
            :class="{ active: activeChatProvider?.provider === p.provider }"
            :title="p.complianceNote"
            @click="selectChatProvider(p.provider)"
          >
            {{ providerShortLabel(p.provider) }}
          </button>
        </div>

        <div
          v-if="!props.compact && workspace.openTabs.length > 0"
          class="mode-switch"
          role="group"
          aria-label="Workspace view mode"
        >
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
          v-if="!props.compact"
          type="button"
          class="btn"
          :class="{ toggled: showInspector }"
          title="Toggle Environment, Context & Changes sidebar"
          @click="showInspector = !showInspector"
        >
          Context
        </button>

        <button
          v-if="agents.activeSession && !props.compact"
          type="button"
          class="btn danger-btn"
          @click="agents.closeSession(agents.activeSession.id)"
        >
          Close
        </button>

        <button
          v-if="props.compact"
          type="button"
          class="btn"
          title="Minimize right AI panel"
          @click="emit('close')"
        >
          ×
        </button>
      </div>
    </header>

    <div v-if="agents.sessions.length > 0" class="chat-sessions-bar">
      <div
        v-for="(sess, idx) in agents.sessions"
        :key="sess.id"
        class="chat-pill"
        :class="{ active: agents.activeSessionId === sess.id }"
      >
        <button
          type="button"
          class="chat-pill-open"
          @click="
            preferredProvider = sess.provider;
            agents.openSession(sess.id);
          "
        >
          {{ sessionTabLabel(sess.id, sess.provider, idx) }}
        </button>
        <button
          type="button"
          class="chat-pill-close"
          title="Close chat"
          aria-label="Close chat"
          @click.stop="agents.closeSession(sess.id)"
        >
          ×
        </button>
      </div>
      <button
        type="button"
        class="chat-pill-new"
        :class="{ active: !agents.activeSessionId }"
        @click="startNewChatForActiveProvider"
      >
        + New {{ activeChatProvider ? providerShortLabel(activeChatProvider.provider) : 'Chat' }}
      </button>
    </div>

    <div class="dash-body">
      <div class="chat-pane">
        <div class="center-column">
          <div
            v-if="agents.activeSession?.state === 'auth-required'"
            class="banner warn-banner"
          >
            Provider authentication required. Sign in with the official CLI (`agy`) and start a new session.
          </div>

          <div v-if="agents.error" class="banner danger-banner">
            {{ agents.error }}
          </div>

          <div ref="chatScrollRef" class="events-pane" @scroll.passive="onChatScroll">
            <div v-if="chatTimeline.length === 0 && !agents.loading" class="welcome-card">
              <NostdLogo :size="38" />
              <h3>{{ workspace.workspace ? `Ask about ${workspace.workspace.name}` : 'Ask nostd AI' }}</h3>
              <p class="welcome-sub">
                Project-aware chatbox connected to your open workspace.
                <span v-if="!workspace.workspace">Open a project folder first to begin.</span>
                <span v-else-if="!activeChatProvider">
                  No chat CLI (`claude` or `agy`) detected in allowlisted paths.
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
              v-for="block in timelineBlocks"
              :key="block.id"
              v-memo="[
                block.id,
                block.kind === 'tools'
                  ? `${block.items.length}:${block.items.map((s) => `${s.status ?? ''}:${Boolean(openRawEvents[s.id])}`).join(',')}`
                  : `${block.item.text.length}:${block.item.status ?? ''}:${answeredQuestionIds.has(block.item.id)}:${Boolean(openRawEvents[block.item.id])}:${canSendPrompt}`,
              ]"
              class="timeline-block"
            >
              <div v-if="block.kind === 'tools'" class="tool-group">
                <div v-if="block.items.length > 1" class="tool-group-head">
                  <span>{{ block.items.length }} steps</span>
                  <span class="tool-group-names">{{ toolGroupSummary(block.items) }}</span>
                </div>
                <details v-for="step in block.items" :key="step.id" class="tool-step">
                  <summary class="tool-step-row">
                    <span class="tool-step-inner">
                      <span
                        class="tool-status"
                        :class="toolStatusClass(step.status)"
                        :title="step.status ?? 'pending'"
                      >
                        <svg
                          v-if="toolStatusClass(step.status) === 'ok'"
                          viewBox="0 0 16 16"
                          width="10"
                          height="10"
                          aria-hidden="true"
                        >
                          <path
                            d="M3.5 8.5l3 3 6-7"
                            fill="none"
                            stroke="currentColor"
                            stroke-width="2"
                            stroke-linecap="round"
                            stroke-linejoin="round"
                          />
                        </svg>
                        <svg
                          v-else-if="toolStatusClass(step.status) === 'fail'"
                          viewBox="0 0 16 16"
                          width="10"
                          height="10"
                          aria-hidden="true"
                        >
                          <path
                            d="M4 4l8 8M12 4l-8 8"
                            stroke="currentColor"
                            stroke-width="2"
                            stroke-linecap="round"
                          />
                        </svg>
                      </span>
                      <span class="tool-main">
                        <span class="tool-name">{{ step.title }}</span>
                        <span v-if="toolDetail(step)" class="tool-detail">{{ toolDetail(step) }}</span>
                      </span>
                      <span class="tool-chevron" aria-hidden="true">
                        <svg viewBox="0 0 16 16" width="10" height="10">
                          <path
                            d="M6 3.5L10.5 8 6 12.5"
                            fill="none"
                            stroke="currentColor"
                            stroke-width="1.75"
                            stroke-linecap="round"
                            stroke-linejoin="round"
                          />
                        </svg>
                      </span>
                    </span>
                  </summary>
                  <div class="tool-body">
                    <pre v-if="toolDetail(step)" class="tool-pre tool-pre-input">{{ toolDetail(step) }}</pre>
                    <pre v-if="toolOutput(step)" class="tool-pre">{{ toolOutput(step) }}</pre>
                    <details class="tool-raw" @toggle="onToggleRawEvent(step.id, $event)">
                      <summary>Raw event</summary>
                      <pre v-if="openRawEvents[step.id]" class="tool-pre">{{ JSON.stringify(step.raw, null, 2) }}</pre>
                    </details>
                  </div>
                </details>
              </div>
              <template v-else>
              <template v-for="item in [block.item]" :key="item.id">
              <div v-if="item.kind === 'user'" class="user-bubble">
                <div v-if="item.attachments?.length" class="bubble-images">
                  <button
                    v-for="(att, idx) in item.attachments"
                    :key="idx"
                    type="button"
                    class="bubble-att-btn"
                    :title="`View ${att.name}`"
                    @click="viewingAttachment = att"
                  >
                    <img
                      v-if="isImageAttachment(att)"
                      class="bubble-image"
                      :src="attachmentSrc(att)"
                      :alt="att.name"
                    />
                    <span v-else class="bubble-file">PDF · {{ att.name }}</span>
                  </button>
                </div>
                <div class="bubble-text">{{ item.text }}</div>
              </div>

              <div v-else-if="item.kind === 'notice'" class="context-notice" role="note">
                <span class="context-notice-line" />
                <span class="context-notice-text">{{ item.text }}</span>
                <span class="context-notice-line" />
              </div>

              <div v-else-if="item.kind === 'assistant'" class="assistant-msg">
                <div class="assistant-text md-chat" v-html="cachedMarkdownHtml(item.text)" />
              </div>

              <details v-else-if="item.kind === 'thought'" class="thought-row">
                <summary class="step-summary">
                  <span class="step-title">Thought process</span>
                </summary>
                <div class="thought-text">{{ item.text }}</div>
              </details>

              <QuestionCard
                v-else-if="item.questions?.length"
                :questions="item.questions"
                :answered="answeredQuestionIds.has(item.id)"
                :disabled="!canSendPrompt"
                @submit="onAnswerQuestions"
                @skip="onAnswerQuestions('Skipped.')"
              />

              <div v-else-if="item.diffs?.length" class="diff-step">
                <ToolDiffView
                  v-for="(d, idx) in item.diffs"
                  :key="`${item.id}-${idx}`"
                  :diff="d"
                  :status="item.status"
                  @open="openFileInSplit"
                />
                <details class="diff-raw" @toggle="onToggleRawEvent(item.id, $event)">
                  <summary class="mono-muted">Raw event</summary>
                  <pre v-if="openRawEvents[item.id]" class="event-pre">{{ JSON.stringify(item.raw, null, 2) }}</pre>
                </details>
              </div>

              </template>
              </template>
            </div>

            <div
              v-for="perm in sessionPermissions"
              :key="`inline-perm-${JSON.stringify(perm.requestId)}`"
              class="approval-inline-card"
              role="region"
              aria-label="Tool approval request"
            >
              <div class="approval-inline-header">
                {{ approvalHeadline(perm.toolName) }}
              </div>
              <div class="approval-inline-body">
                <div class="approval-inline-desc">
                  Tool: <span class="approval-inline-toolname">{{ perm.toolName }}</span>
                </div>
                <div class="approval-cmd-box">
                  <span v-if="isShellApprovalTool(perm.toolName)" class="approval-cmd-prompt">$</span>
                  <!-- eslint-disable-next-line vue/no-v-html -->
                  <pre class="approval-cmd-code" v-html="highlightShellCommand(perm.title)" />
                </div>
                <div class="approval-inline-footer">
                  <button
                    type="button"
                    class="approval-deny-btn"
                    @click="respondAndCloseApproval(perm.sessionId, perm.requestId, 'deny')"
                  >
                    Deny
                  </button>
                  <div class="approval-split-wrap">
                    <div class="approval-split-btn">
                      <button
                        type="button"
                        class="approval-primary-main"
                        title="Allow once (⌘↵)"
                        @click="respondAndCloseApproval(perm.sessionId, perm.requestId, 'allow-once')"
                      >
                        <span>Allow</span>
                        <span class="approval-keys" aria-hidden="true">
                          <kbd>⌘</kbd><kbd>↵</kbd>
                        </span>
                      </button>
                      <span class="approval-split-sep" aria-hidden="true" />
                      <button
                        type="button"
                        class="approval-primary-caret"
                        aria-label="More allow options"
                        @click.stop="toggleApprovalMenu(JSON.stringify(perm.requestId))"
                      >
                        <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
                          <path
                            d="M4 6l4 4 4-4"
                            fill="none"
                            stroke="currentColor"
                            stroke-width="1.8"
                            stroke-linecap="round"
                            stroke-linejoin="round"
                          />
                        </svg>
                      </button>
                    </div>
                    <div
                      v-if="openApprovalMenuKey === JSON.stringify(perm.requestId)"
                      class="approval-split-menu"
                    >
                      <button
                        type="button"
                        class="approval-menu-item"
                        @click="respondAndCloseApproval(perm.sessionId, perm.requestId, 'allow-once')"
                      >
                        <span>Allow once</span>
                        <span class="approval-menu-kbd">⌘↵</span>
                      </button>
                      <button
                        type="button"
                        class="approval-menu-item"
                        @click="respondAndCloseApproval(perm.sessionId, perm.requestId, 'allow-always')"
                      >
                        <span>Always allow</span>
                        <span class="approval-menu-kbd">⇧⌘↵</span>
                      </button>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <QuestionCard
              v-if="latestQuickReplyPrompt"
              :key="`quick-${latestQuickReplyPrompt.itemId}`"
              :questions="latestQuickReplyPrompt.questions"
              :reply-map="latestQuickReplyPrompt.replyMap"
              :answered="false"
              :disabled="!canSendPrompt"
              @submit="onSubmitQuickReply"
              @skip="onSkipQuickReply"
            />

            <div v-if="agents.loading && sessionPermissions.length === 0" class="typing-indicator" role="status">
              <span class="typing-dots" aria-hidden="true"><i /><i /><i /></span>
              <span class="typing-label">Thinking</span>
            </div>
          </div>

          <div class="composer-wrap">
            <div v-if="!stickToBottom && chatTimeline.length > 0" class="jump-bottom-row">
              <button
                type="button"
                class="jump-bottom-btn"
                title="Scroll to latest message"
                @click="scrollToBottom(true)"
              >
                ↓ Jump to latest
              </button>
            </div>

            <div v-if="sessionQueuedPrompts.length > 0" class="queued-list">
              <div v-for="(q, idx) in sessionQueuedPrompts" :key="q.id" class="queued-item">
                <span class="queued-badge">{{ idx === 0 ? 'Next' : `Queued #${idx + 1}` }}</span>
                <span class="queued-text">{{ q.text }}</span>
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

            <form
              class="composer-box"
              :class="{ 'drop-active': attachDragDepth > 0 }"
              @submit.prevent="onSendPrompt()"
              @dragenter.prevent="onComposerDragEnter"
              @dragover.prevent="onComposerDragOver"
              @dragleave="onComposerDragLeave"
              @drop.prevent="onComposerDrop"
            >
              <div v-if="attachDragDepth > 0" class="drop-overlay">
                Drop files to attach (images, PDF, DOCX, CSV, JSON, text)
              </div>
              <textarea
                ref="promptTextareaRef"
                v-model="promptText"
                rows="1"
                class="composer-textarea"
                :placeholder="
                  agents.loading
                    ? 'Type a follow-up to queue... (Enter to queue)'
                    : 'Ask anything about this project... (Enter or Cmd+Enter to send)'
                "
                :disabled="!canSendPrompt"
                @input="onPromptInput"
                @keydown.down="onSlashArrow(1, $event)"
                @keydown.up="onSlashArrow(-1, $event)"
                @keydown.tab="onSlashTab($event)"
                @keydown.escape="showSlashMenu = false"
                @keydown.enter.exact.prevent="onComposerEnter()"
                @keydown.meta.enter.prevent="onSendPrompt()"
                @keydown.ctrl.enter.prevent="onSendPrompt()"
              />
              <div v-if="attachNotice" class="attach-notice">{{ attachNotice }}</div>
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
                    type="button"
                    class="attach-btn"
                    title="Attach files (images, PDF, DOCX, CSV, JSON, text) — or drag & drop"
                    @click="triggerAttachFile"
                  >
                    Attach
                  </button>
                  <input
                    ref="attachInputRef"
                    type="file"
                    multiple
                    class="sr-file-input"
                    @change="onAttachFilesSelected"
                  />
                  <span v-if="visibleActiveChip" class="file-chip">
                    <button
                      type="button"
                      class="file-chip-open"
                      :title="`Open ${visibleActiveChip.relativePath} in Split Editor`"
                      @click="openFileInSplit(visibleActiveChip.relativePath)"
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
                      @click="viewingAttachment = att.file"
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
                <div class="composer-actions">
                  <select
                    :value="currentApprovalMode"
                    class="composer-select"
                    :class="{ 'auto-mode-select': currentApprovalMode === 'auto' }"
                    title="Tool approval mode: Ask for approval or Auto-allow"
                    aria-label="Approval mode"
                    @change="onApprovalModeChange"
                  >
                    <option value="ask">Ask for approval</option>
                    <option value="auto">Auto-allow</option>
                  </select>
                  <div v-if="activeChatProvider" class="ai-picker-wrap">
                    <button
                      type="button"
                      class="composer-select ai-picker-trigger"
                      title="Switch subscription account or add another for this AI"
                      @click="toggleAccountMenu"
                    >
                      <span>Sub: {{ currentProfileLabel }}</span>
                      <span class="caret">▾</span>
                    </button>
                    <div
                      v-if="accountMenuOpen"
                      class="ai-picker-menu account-picker-menu"
                      @keydown.escape.stop="accountMenuOpen = false"
                    >
                      <div class="account-menu-head">
                        {{ activeChatProvider.displayName }} Accounts
                      </div>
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
                            <span v-if="currentProfileId === prof.id" class="ai-picker-group">Active</span>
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
                      <form class="account-add-form" @submit.prevent="onAddAccount">
                        <input
                          v-model="newAccountLabel"
                          type="text"
                          class="ai-picker-search"
                          placeholder="Add sub (e.g. Work Pro)..."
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
                      <span>{{ currentAiOptionLabel }}</span>
                      <span class="caret">▾</span>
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
                          filteredAiOptions[0] && chooseAiOption(filteredAiOptions[0])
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
                                : agents.antigravityModel === item.model),
                          }"
                          @click="chooseAiOption(item)"
                        >
                          <span>{{ item.label }}</span>
                          <span class="ai-picker-group">{{ item.group }}</span>
                        </button>
                        <div v-if="filteredAiOptions.length === 0" class="ai-picker-empty">
                          No matching options
                        </div>
                      </div>
                    </div>
                  </div>
                  <select
                    v-if="activeChatProvider?.provider === 'claude-terminal'"
                    v-model="agents.claudeEffort"
                    class="composer-select"
                    title="Claude Code reasoning effort (--effort)"
                    aria-label="Claude Code effort"
                  >
                    <option value="default">Effort: Default</option>
                    <option value="low">Low</option>
                    <option value="medium">Medium</option>
                    <option value="high">High</option>
                    <option value="xhigh">XHigh</option>
                    <option value="max">Max</option>
                  </select>
                  <span v-else-if="aiOptionItems.length === 0" class="mono-muted">
                    No provider
                  </span>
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
          </div>
        </div>
      </div>

      <div
        v-if="!props.compact && showInspector && !agents.splitEditor"
        class="v-resizer"
        title="Drag to resize right panel"
        @mousedown="startInspectorResize"
      />

      <aside
        v-if="!props.compact && showInspector && !agents.splitEditor"
        class="inspector-rail"
        :class="{ 'terminal-open': inspectorTab === 'terminal' }"
        :style="{ width: `${inspectorWidth}px` }"
      >
        <div class="insp-tabs" role="tablist" aria-label="Right panel tabs">
          <button
            type="button"
            role="tab"
            :aria-selected="inspectorTab === 'context'"
            class="insp-tab"
            :class="{ active: inspectorTab === 'context' }"
            @click="inspectorTab = 'context'"
          >
            Context
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="inspectorTab === 'terminal'"
            class="insp-tab"
            :class="{ active: inspectorTab === 'terminal' }"
            @click="inspectorTab = 'terminal'"
          >
            Terminal
          </button>
        </div>

        <div v-show="inspectorTab === 'context'" class="insp-scroll">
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
              {{ agents.activeSession?.provider ?? activeChatProvider?.provider ?? 'none' }}
            </span>
          </div>
        </section>

        <section
          v-if="activeChatProvider?.provider === 'antigravity' || acpUsage"
          v-show="activeChatProvider?.provider === 'antigravity'"
          class="insp-section"
        >
          <div class="insp-title">Antigravity Usage &amp; Context</div>
          <div v-if="!acpUsage" class="insp-empty">
            Send a prompt to measure Antigravity context &amp; token usage.
          </div>
          <template v-else>
            <div class="insp-row">
              <span class="insp-key">Model</span>
              <span class="insp-val mono">{{ acpUsage.model }}</span>
            </div>
            <div class="usage-meter">
              <div class="insp-row">
                <span class="insp-key">Context</span>
                <span class="insp-val mono">
                  {{ formatTokens(acpUsage.contextUsed) }} / {{ formatTokens(acpUsage.contextWindow) }} ({{ acpUsage.contextPct }}%)
                </span>
              </div>
              <div class="usage-bar-wrap">
                <div
                  class="usage-bar-fill"
                  :class="{
                    warn: acpUsage.contextPct >= 65 && acpUsage.contextPct < 85,
                    danger: acpUsage.contextPct >= 85,
                  }"
                  :style="{ width: `${Math.min(100, acpUsage.contextPct)}%` }"
                />
              </div>
            </div>
            <div class="insp-row">
              <span class="insp-key">In / Out</span>
              <span class="insp-val mono">
                {{ formatTokens(acpUsage.inputTokens) }} / {{ formatTokens(acpUsage.outputTokens) }}
              </span>
            </div>
            <div v-if="acpUsage.cachedReadTokens > 0 || acpUsage.cachedWriteTokens > 0" class="insp-row">
              <span class="insp-key">Cache R / W</span>
              <span class="insp-val mono">
                {{ formatTokens(acpUsage.cachedReadTokens) }} / {{ formatTokens(acpUsage.cachedWriteTokens) }}
              </span>
            </div>
            <div v-if="acpUsage.thoughtTokens > 0" class="insp-row">
              <span class="insp-key">Thought</span>
              <span class="insp-val mono">{{ formatTokens(acpUsage.thoughtTokens) }}</span>
            </div>
          </template>
        </section>

        <section
          v-if="activeChatProvider?.provider === 'claude-terminal' || claudeUsage"
          v-show="activeChatProvider?.provider === 'claude-terminal'"
          class="insp-section"
        >
          <div class="insp-title">Claude Usage &amp; Context</div>
          <div v-if="!claudeUsage" class="insp-empty">
            Send a prompt to measure context &amp; subscription limits.
          </div>
          <template v-else>
            <div v-if="claudeUsage.model" class="insp-row">
              <span class="insp-key">Model</span>
              <span class="insp-val mono">{{ claudeUsage.model }}</span>
            </div>
            <div class="usage-meter">
              <div class="insp-row">
                <span class="insp-key">Context</span>
                <span class="insp-val mono">
                  {{ formatTokens(claudeUsage.contextTokens) }}
                  <template v-if="claudeUsage.hasKnownWindow">
                    / {{ formatTokens(claudeUsage.contextWindow) }} ({{ claudeUsage.contextPct }}%)
                  </template>
                </span>
              </div>
              <div v-if="claudeUsage.hasKnownWindow" class="usage-bar-wrap">
                <div
                  class="usage-bar-fill"
                  :class="{
                    warn: claudeUsage.contextPct >= 65 && claudeUsage.contextPct < 85,
                    danger: claudeUsage.contextPct >= 85,
                  }"
                  :style="{ width: `${Math.min(100, claudeUsage.contextPct)}%` }"
                />
              </div>
            </div>
            <div class="insp-row">
              <span class="insp-key">In / Out</span>
              <span class="insp-val mono">
                {{ formatTokens(claudeUsage.inputTokens) }} / {{ formatTokens(claudeUsage.outputTokens) }}
              </span>
            </div>
            <div class="insp-row">
              <span class="insp-key">Cache R / W</span>
              <span class="insp-val mono">
                {{ formatTokens(claudeUsage.cacheReadTokens) }} / {{ formatTokens(claudeUsage.cacheCreationTokens) }}
              </span>
            </div>
            <div v-if="claudeUsage.fiveHourPct !== null" class="usage-meter">
              <div class="insp-row">
                <span class="insp-key">5h Window</span>
                <span class="insp-val mono">{{ claudeUsage.fiveHourPct }}%</span>
              </div>
              <div class="usage-bar-wrap">
                <div
                  class="usage-bar-fill"
                  :class="{
                    warn: claudeUsage.fiveHourPct >= 65 && claudeUsage.fiveHourPct < 85,
                    danger: claudeUsage.fiveHourPct >= 85,
                  }"
                  :style="{ width: `${Math.min(100, claudeUsage.fiveHourPct)}%` }"
                />
              </div>
              <div v-if="claudeUsage.fiveHourReset" class="usage-reset">
                {{ claudeUsage.fiveHourReset }}
              </div>
            </div>
            <div v-if="claudeUsage.sevenDayPct !== null" class="usage-meter">
              <div class="insp-row">
                <span class="insp-key">7d Window</span>
                <span class="insp-val mono">{{ claudeUsage.sevenDayPct }}%</span>
              </div>
              <div class="usage-bar-wrap">
                <div
                  class="usage-bar-fill"
                  :class="{
                    warn: claudeUsage.sevenDayPct >= 65 && claudeUsage.sevenDayPct < 85,
                    danger: claudeUsage.sevenDayPct >= 85,
                  }"
                  :style="{ width: `${Math.min(100, claudeUsage.sevenDayPct)}%` }"
                />
              </div>
              <div v-if="claudeUsage.sevenDayReset" class="usage-reset">
                {{ claudeUsage.sevenDayReset }}
              </div>
            </div>
          </template>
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

        <details v-if="agents.activeSession" class="insp-section insp-diag">
          <summary class="insp-title insp-summary">Diagnostics &amp; Attachments</summary>
          <div class="insp-diag-body">
            <AgentDiagnosticsBox />
          </div>
        </details>
        </div>

        <div v-show="inspectorTab === 'terminal'" class="insp-term-pane">
          <div v-if="!workspace.workspace" class="insp-term-empty">
            Open a project folder to launch a terminal in that directory.
          </div>
          <TerminalPanel
            v-else
            :workspace-path="workspace.workspace.canonicalPath"
            :visible="inspectorTab === 'terminal'"
            :theme="workspace.settings.theme"
            :font-size="workspace.settings.terminalFontSize"
            embedded
          />
        </div>
      </aside>
    </div>
    <AttachmentViewer :attachment="viewingAttachment" @close="viewingAttachment = null" />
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

.chat-sessions-bar {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 16px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  overflow-x: auto;
  flex-shrink: 0;
}

.chat-pill {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  padding: 3px 6px 3px 9px;
  border-radius: 6px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  max-width: 240px;
}

.chat-pill.active {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.chat-pill-open {
  background: transparent;
  border: none;
  padding: 0;
  color: var(--text-secondary);
  font-size: 11px;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
  cursor: pointer;
}

.chat-pill.active .chat-pill-open {
  color: var(--text-primary);
  font-weight: 500;
}

.chat-pill-close {
  background: transparent;
  border: none;
  padding: 0 3px;
  color: var(--text-muted);
  font-size: 12px;
  line-height: 1;
  border-radius: 3px;
  cursor: pointer;
}

.chat-pill-close:hover {
  background: var(--bg-surface);
  color: var(--text-primary);
}

.chat-pill-new {
  background: transparent;
  border: 1px dashed var(--border-subtle);
  border-radius: 6px;
  padding: 3px 9px;
  color: var(--text-muted);
  font-size: 11px;
  white-space: nowrap;
  cursor: pointer;
}

.chat-pill-new:hover,
.chat-pill-new.active {
  color: var(--text-primary);
  background: var(--bg-elevated);
  border-style: solid;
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
  min-width: 0;
  min-height: 0;
  width: 100%;
  max-width: 1080px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  padding-bottom: 14px;
}

.events-pane {
  flex: 1;
  overflow-y: auto;
  padding: 18px 16px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.events-pane > * {
  flex-shrink: 0;
}

.timeline-block {
  display: flex;
  flex-direction: column;
  flex-shrink: 0;
  min-width: 0;
  contain: layout style;
}

.welcome-card {
  margin: auto 0;
  padding: 24px 16px;
  background: transparent;
  border: none;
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

.user-bubble {
  align-self: flex-end;
  max-width: 82%;
  padding: 10px 14px;
  border-radius: 12px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
}

.bubble-images {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
  margin-bottom: 6px;
}

.bubble-att-btn {
  display: inline-flex;
  padding: 0;
  border: none;
  background: transparent;
  border-radius: 6px;
  cursor: zoom-in;
  max-width: 100%;
}

.bubble-att-btn:hover .bubble-image,
.bubble-att-btn:hover .bubble-file {
  border-color: var(--accent);
}

.file-chip-view {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 0;
  cursor: zoom-in;
}

.file-chip-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.bubble-image {
  max-width: 160px;
  max-height: 120px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  object-fit: cover;
}

.bubble-file {
  display: inline-flex;
  align-items: center;
  padding: 4px 8px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-secondary);
  max-width: 220px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.bubble-text {
  font-size: 13px;
  line-height: 1.5;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.context-notice {
  display: flex;
  align-items: center;
  gap: 10px;
  margin: 6px 0;
}

.context-notice-line {
  flex: 1;
  height: 1px;
  background: var(--border-subtle);
}

.context-notice-text {
  max-width: 70%;
  text-align: center;
  font-size: 11px;
  line-height: 1.4;
  color: var(--warn);
}

.assistant-msg {
  align-self: stretch;
  padding: 4px 2px;
}

.assistant-text {
  font-size: 13.5px;
  line-height: 1.6;
  white-space: normal;
  overflow-wrap: anywhere;
  word-break: break-word;
  color: var(--text-primary);
}

.md-chat :deep(p) {
  margin: 0 0 8px;
}

.md-chat :deep(p:last-child) {
  margin-bottom: 0;
}

.md-chat :deep(h1),
.md-chat :deep(h2),
.md-chat :deep(h3),
.md-chat :deep(h4) {
  margin: 12px 0 6px;
  font-weight: 600;
  color: var(--text-primary);
}

.md-chat :deep(h1) {
  font-size: 17px;
}

.md-chat :deep(h2) {
  font-size: 15px;
}

.md-chat :deep(h3),
.md-chat :deep(h4) {
  font-size: 13.5px;
}

.md-chat :deep(ul),
.md-chat :deep(ol) {
  margin: 4px 0 10px;
  padding-left: 20px;
}

.md-chat :deep(li) {
  margin: 3px 0;
}

.md-chat :deep(strong) {
  color: var(--text-primary);
  font-weight: 600;
}

.md-chat :deep(code) {
  font-family: var(--font-mono);
  font-size: 12px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  overflow-wrap: anywhere;
  word-break: break-word;
}

.md-chat :deep(pre) {
  margin: 0;
  padding: 10px 12px;
  overflow-x: auto;
}

.md-chat :deep(.code-block) {
  margin: 8px 0;
  border-radius: 8px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  overflow: hidden;
}

.md-chat :deep(.code-block-head) {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 4px 12px;
  background: var(--bg-elevated);
  border-bottom: 1px solid var(--border-subtle);
  font-family: var(--font-mono);
  font-size: 10px;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.md-chat :deep(.tok-kw) {
  color: var(--code-kw);
}

.md-chat :deep(.tok-str) {
  color: var(--code-str);
}

.md-chat :deep(.tok-num) {
  color: var(--code-num);
}

.md-chat :deep(.tok-com) {
  color: var(--code-com);
  font-style: italic;
}

.md-chat :deep(.tok-type) {
  color: var(--code-type);
}

.md-chat :deep(.md-subhead) {
  margin: 14px 0 6px;
  padding-bottom: 4px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 12px;
  font-weight: 600;
  color: var(--text-secondary);
  letter-spacing: 0.02em;
}

.md-chat :deep(.md-metric) {
  margin: 6px 0;
  padding: 8px 10px;
  border-radius: 8px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.md-chat :deep(.md-metric-top) {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
}

.md-chat :deep(.md-metric-label) {
  font-size: 12.5px;
  font-weight: 500;
  color: var(--text-primary);
}

.md-chat :deep(.md-metric-pct) {
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 600;
  color: var(--accent);
  flex-shrink: 0;
}

.md-chat :deep(.md-metric-bar) {
  width: 100%;
  height: 4px;
  border-radius: 999px;
  background: var(--bg-hover);
  overflow: hidden;
}

.md-chat :deep(.md-metric-bar span) {
  display: block;
  height: 100%;
  border-radius: 999px;
  background: var(--accent);
}

.md-chat :deep(.md-metric-sub) {
  font-size: 11px;
  color: var(--text-muted);
}

.md-chat :deep(.md-kv) {
  display: flex;
  align-items: baseline;
  gap: 10px;
  margin: 4px 0;
  padding: 5px 10px;
  border-radius: 6px;
  background: var(--bg-surface);
  font-size: 12.5px;
}

.md-chat :deep(.md-kv-key) {
  color: var(--text-muted);
  font-size: 11.5px;
  min-width: 110px;
  flex-shrink: 0;
}

.md-chat :deep(.md-kv-val) {
  color: var(--text-primary);
  font-family: var(--font-mono);
  font-size: 12px;
}

.md-chat :deep(pre code) {
  padding: 0;
  border: none;
  background: transparent;
  font-size: 12px;
  line-height: 1.5;
}

.md-chat :deep(blockquote) {
  margin: 8px 0;
  padding: 4px 12px;
  border-left: 2px solid var(--border-strong);
  color: var(--text-secondary);
}

.md-chat :deep(a) {
  color: var(--accent);
  text-decoration: underline;
}

.md-chat :deep(table) {
  width: 100%;
  border-collapse: collapse;
  margin: 8px 0;
  font-size: 12px;
}

.md-chat :deep(th),
.md-chat :deep(td) {
  padding: 6px 8px;
  border: 1px solid var(--border-subtle);
  text-align: left;
}

.thought-row {
  border-left: 2px solid var(--border-subtle);
  padding: 3px 10px;
}

.diff-step {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 4px 0;
  min-width: 0;
}

.diff-raw {
  margin-left: 15px;
}

.diff-raw > summary {
  cursor: pointer;
  list-style: none;
}

.thought-text {
  margin-top: 6px;
  font-size: 12px;
  line-height: 1.5;
  color: var(--text-muted);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.step-summary {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  cursor: pointer;
  font-size: 12px;
  color: var(--text-secondary);
}

.step-title {
  font-weight: 500;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.tool-group {
  flex: 0 0 auto;
  display: flex;
  flex-direction: column;
  min-width: 0;
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
  background: var(--bg-surface);
  overflow: hidden;
}

.tool-group-head {
  flex: 0 0 auto;
  display: flex;
  align-items: baseline;
  gap: 8px;
  padding: 5px 10px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--text-muted);
  min-width: 0;
}

.tool-group-head > span:first-child {
  flex: none;
}

.tool-group-names {
  flex: 1;
  min-width: 0;
  white-space: normal;
  overflow-wrap: anywhere;
  word-break: break-word;
  font-weight: 400;
  text-transform: none;
  letter-spacing: 0;
  line-height: 1.4;
}

.tool-step {
  flex: 0 0 auto;
  min-width: 0;
}

.tool-step + .tool-step {
  border-top: 1px solid var(--border-subtle);
}

.tool-step-row {
  display: block;
  list-style: none;
  cursor: pointer;
}

.tool-step-row::-webkit-details-marker {
  display: none;
}

.tool-step-row::marker {
  content: '';
}

.tool-step-row:hover {
  background: var(--bg-hover);
}

.tool-step-inner {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  min-height: 28px;
  padding: 5px 10px;
  font-size: 12px;
  line-height: 1.45;
  min-width: 0;
  box-sizing: border-box;
}

.tool-status {
  flex: none;
  display: grid;
  place-items: center;
  width: 14px;
  height: 14px;
  margin-top: 2px;
  border-radius: 50%;
}

.tool-status.ok {
  color: var(--ok);
  background: color-mix(in srgb, var(--ok) 16%, transparent);
}

.tool-status.fail {
  color: var(--danger);
  background: color-mix(in srgb, var(--danger) 16%, transparent);
}

.tool-status.run {
  border: 1.5px solid var(--border-strong);
  border-top-color: var(--accent);
  animation: tool-spin 0.8s linear infinite;
}

.tool-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  column-gap: 8px;
  row-gap: 2px;
}

.tool-name {
  font-weight: 500;
  color: var(--text-primary);
  min-width: 0;
  white-space: normal;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.tool-detail {
  flex: 1 1 160px;
  min-width: 0;
  white-space: normal;
  overflow-wrap: anywhere;
  word-break: break-word;
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}

.tool-chevron {
  flex: none;
  display: grid;
  place-items: center;
  width: 14px;
  height: 14px;
  margin-top: 2px;
  margin-left: auto;
  color: var(--text-muted);
  transition: transform 0.15s ease;
}

.tool-step[open] .tool-chevron {
  transform: rotate(90deg);
}

.tool-body {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 2px 10px 8px 32px;
  min-width: 0;
}

.tool-pre {
  margin: 0;
  max-height: 220px;
  overflow: auto;
  padding: 6px 8px;
  border-radius: 6px;
  background: var(--bg-canvas);
  font-family: var(--font-mono);
  font-size: 11px;
  line-height: 1.45;
  color: var(--text-secondary);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.tool-pre-input {
  color: var(--text-primary);
}

.tool-raw > summary {
  cursor: pointer;
  font-size: 10px;
  color: var(--text-muted);
}

.tool-raw > .tool-pre {
  margin-top: 4px;
}

@keyframes tool-spin {
  to {
    transform: rotate(360deg);
  }
}

.typing-indicator {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  padding: 2px 0;
  font-size: 12px;
  color: var(--text-muted);
}

.typing-dots {
  display: inline-flex;
  gap: 3px;
}

.typing-dots i {
  width: 4px;
  height: 4px;
  border-radius: 50%;
  background: var(--accent);
  animation: typing-bounce 1.2s ease-in-out infinite;
}

.typing-dots i:nth-child(2) {
  animation-delay: 0.15s;
}

.typing-dots i:nth-child(3) {
  animation-delay: 0.3s;
}

@keyframes typing-bounce {
  0%,
  60%,
  100% {
    opacity: 0.3;
    transform: translateY(0);
  }
  30% {
    opacity: 1;
    transform: translateY(-3px);
  }
}

@media (prefers-reduced-motion: reduce) {
  .tool-status.run,
  .typing-dots i {
    animation: none;
  }
}

.event-pre {
  margin: 6px 0 0;
  font-family: var(--font-mono);
  font-size: 11px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.composer-wrap {
  position: relative;
  width: 100%;
  max-width: 980px;
  margin: 0 auto 8px;
  padding: 0 16px;
  box-sizing: border-box;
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
  border: 1px solid var(--border-strong);
  border-radius: 14px;
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  gap: 8px;
  box-shadow: 0 10px 26px rgba(0, 0, 0, 0.3);
}

.composer-box:focus-within {
  border-color: var(--border-strong);
  box-shadow:
    0 10px 26px rgba(0, 0, 0, 0.35),
    0 0 0 1px rgba(173, 255, 47, 0.22);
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

.auto-mode-select {
  color: var(--accent);
  border-color: var(--accent);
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

.ai-picker-trigger > span:first-child {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 190px;
}

.ai-picker-trigger .caret {
  flex-shrink: 0;
  font-size: 9px;
  color: var(--text-muted);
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

.attach-btn {
  height: 24px;
  padding: 0 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  cursor: pointer;
  font-size: 11px;
}

.attach-btn:hover {
  color: var(--text-primary);
  border-color: var(--border-strong);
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
  width: 310px;
  flex-shrink: 0;
  border-left: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

.v-resizer {
  width: 4px;
  flex-shrink: 0;
  cursor: col-resize;
  background: transparent;
  transition: background-color 120ms ease;
}

.v-resizer:hover {
  background: var(--accent);
}

.insp-tabs {
  display: flex;
  align-items: center;
  gap: 16px;
  padding: 0 14px;
  border-bottom: 1px solid var(--border-subtle);
  flex-shrink: 0;
}

.insp-tab {
  background: transparent;
  border: none;
  border-bottom: 2px solid transparent;
  padding: 9px 2px;
  margin-bottom: -1px;
  font-size: 12px;
  font-weight: 500;
  color: var(--text-muted);
  cursor: pointer;
}

.insp-tab:hover {
  color: var(--text-secondary);
}

.insp-tab.active {
  color: var(--text-primary);
  border-bottom-color: var(--accent);
}

.insp-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 16px 14px;
  display: flex;
  flex-direction: column;
  gap: 22px;
}

.insp-term-pane {
  flex: 1;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.insp-term-empty {
  padding: 16px 14px;
  font-size: 12px;
  color: var(--text-muted);
}

.insp-section {
  display: flex;
  flex-direction: column;
  gap: 9px;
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

.approval-inline-card {
  width: 100%;
  flex: 0 0 auto;
  border: 1px solid var(--border-strong);
  border-radius: 12px;
  background: var(--bg-surface);
  overflow: visible;
  margin-top: 4px;
}

.approval-inline-header {
  padding: 11px 16px;
  background: var(--bg-elevated);
  border-bottom: 1px solid var(--border-subtle);
  border-radius: 11px 11px 0 0;
  font-size: 13.5px;
  font-weight: 500;
  color: var(--text-primary);
}

.approval-inline-body {
  padding: 12px 16px 14px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.approval-inline-desc {
  font-size: 12.5px;
  color: var(--text-secondary);
}

.approval-inline-toolname {
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--text-primary);
}

.approval-cmd-box {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 11px 14px;
  border-radius: 9px;
  background: var(--bg-canvas);
  border: 1px solid var(--border-subtle);
  max-height: 160px;
  overflow-y: auto;
}

.approval-cmd-prompt {
  font-family: var(--font-mono);
  font-size: 12.5px;
  line-height: 1.5;
  color: var(--text-muted);
  user-select: none;
  flex-shrink: 0;
}

.approval-cmd-code {
  margin: 0;
  flex: 1;
  min-width: 0;
  font-family: var(--font-mono);
  font-size: 12.5px;
  line-height: 1.5;
  color: var(--text-primary);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  word-break: break-word;
}

.approval-cmd-code :deep(.cmd-bin) {
  color: var(--code-type);
}

.approval-cmd-code :deep(.cmd-arg) {
  color: var(--code-str);
}

.approval-cmd-code :deep(.cmd-op) {
  color: var(--text-secondary);
}

.approval-inline-footer {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 10px;
}

.approval-deny-btn {
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-hover);
  color: var(--text-primary);
  padding: 6px 14px;
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
}

.approval-deny-btn:hover {
  filter: brightness(1.1);
}

.approval-split-wrap {
  position: relative;
}

.approval-split-btn {
  display: inline-flex;
  align-items: stretch;
  border-radius: 8px;
  background: var(--text-primary);
  color: var(--bg-canvas);
  overflow: hidden;
}

.approval-primary-main {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  border: none;
  background: transparent;
  color: inherit;
  padding: 6px 10px 6px 13px;
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}

.approval-primary-main:hover,
.approval-primary-caret:hover {
  background: rgba(128, 128, 128, 0.18);
}

.approval-keys {
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

.approval-keys kbd {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 18px;
  height: 18px;
  padding: 0 4px;
  border-radius: 4px;
  border: 1px solid rgba(128, 128, 128, 0.35);
  font-family: var(--font-sans);
  font-size: 10.5px;
  font-weight: 500;
  line-height: 1;
}

.approval-split-sep {
  width: 1px;
  align-self: stretch;
  margin: 5px 0;
  background: rgba(128, 128, 128, 0.35);
}

.approval-primary-caret {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  border: none;
  background: transparent;
  color: inherit;
  padding: 0 9px;
  cursor: pointer;
}

.approval-split-menu {
  position: absolute;
  right: 0;
  bottom: calc(100% + 6px);
  min-width: 175px;
  padding: 4px;
  border-radius: 8px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  box-shadow: 0 12px 30px rgba(0, 0, 0, 0.45);
  z-index: 40;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.approval-menu-item {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  padding: 6px 10px;
  font-size: 12px;
  cursor: pointer;
  text-align: left;
}

.approval-menu-item:hover {
  background: var(--bg-hover);
}

.approval-menu-kbd {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--text-muted);
}

.quick-reply-inline {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
  padding: 6px 2px 2px;
  flex: 0 0 auto;
}

.quick-reply-label {
  font-size: 11px;
  font-weight: 600;
  color: var(--text-muted);
  text-transform: uppercase;
  letter-spacing: 0.04em;
}

.quick-reply-buttons {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.quick-reply-btn {
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-hover);
  color: var(--text-primary);
  padding: 5px 12px;
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  transition: filter 100ms ease, background-color 100ms ease;
}

.quick-reply-btn:hover {
  filter: brightness(1.1);
}

.quick-reply-btn.primary {
  border-color: var(--text-primary);
  background: var(--text-primary);
  color: var(--bg-canvas);
  font-weight: 600;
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
  background: var(--accent-muted);
  border-color: transparent;
  color: var(--text-primary);
}

.usage-meter {
  display: flex;
  flex-direction: column;
  gap: 5px;
  margin-top: 2px;
}

.usage-reset {
  font-size: 10px;
  color: var(--text-muted);
}

.usage-bar-wrap {
  width: 100%;
  height: 4px;
  border-radius: 999px;
  background: var(--bg-hover);
  overflow: hidden;
}

.usage-bar-fill {
  height: 100%;
  border-radius: 999px;
  background: var(--accent);
  transition: width 160ms ease;
}

.usage-bar-fill.warn {
  background: var(--warn);
}

.usage-bar-fill.danger {
  background: var(--danger);
}

.ok-btn {
  border-color: var(--border-subtle);
  color: var(--ok);
}

.danger-btn {
  border-color: var(--border-subtle);
  color: var(--danger);
}

.insp-summary {
  cursor: pointer;
  user-select: none;
}

.insp-diag-body {
  margin-top: 8px;
}

.badge {
  font-size: 11px;
  font-family: var(--font-mono);
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--bg-elevated);
  color: var(--text-muted);
}

.badge.ok {
  background: var(--accent-muted);
  color: var(--text-primary);
}

.badge.warn {
  background: rgba(245, 158, 11, 0.14);
  color: var(--warn);
}

.mono-muted {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}
</style>
