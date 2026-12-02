<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, onUpdated, ref, watch } from 'vue';
import NostdLogo from '../../components/NostdLogo.vue';
import AgentProviderPicker from '../../components/AgentProviderPicker.vue';
import ProviderIcon from '../../components/ProviderIcon.vue';
import {
  HTTP_PROVIDER_CURATED_MODELS,
  isChatProvider,
  isHttpChatProvider,
  providerShortLabel,
} from './providerInstall';
import { resolveTerminalTheme } from '../terminal/terminalThemes';
import type {
  AgentApprovalMode,
  AgentEvent,
  AgentProviderId,
  AgentSessionEnvironment,
  PromptAttachment,
} from '../../ipc/types';
import {
  agentGitStatus,
  agentSessionEnvironment,
  formatIpcError,
  memoryCreate,
  openGithubUrl,
} from '../../ipc/client';
import type { GitStatusSummary, ReviewFinding } from '../../ipc/types';
import { findingMemoryBody } from '../../utils/memory';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  attachmentSrc,
  isImageAttachment,
  splitAttachedFiles,
  type InlineFile,
} from '../../utils/attachments';
import { MarkdownHtmlCache } from '../../utils/markdownCache';
import { renderMermaidIn } from '../../utils/mermaid';
import { fileOpenKind } from '../../utils/fileKind';
import { handleCodeCopyClick } from '../../utils/codeCopy';
import { handleExternalLinkClick } from '../../utils/externalLinks';
import {
  computeVirtualWindow,
  recordMeasuredHeight,
  type VirtualBlockEstimateInput,
} from '../../utils/virtualTimeline';
import TerminalPanel from '../terminal/TerminalPanel.vue';
import AgentComposer, {
  type AiOptionItem,
  type SlashCommandOption,
} from './AgentComposer.vue';
import AgentDiagnosticsBox from './AgentDiagnosticsBox.vue';
import AgentOrchestrationView from './AgentOrchestrationView.vue';
import ContextPackageSection from './ContextPackageSection.vue';
import MemorySection from './MemorySection.vue';
import { contextStrategyFor, lastPromptText } from '../../utils/contextPackage';
import { composerHandoffTick, takeComposerAttachment, takeComposerDraft } from '../../utils/composerHandoff';
import CodeReviewPanel from './CodeReviewPanel.vue';
import { useReviewStore } from '../../stores/review';
import { useGitHubStore } from '../../stores/github';
import {
  formatSeveritySummary,
  BILLING_NOTES,
  isAutoFixEligible,
  lastTurnAssistantText,
  resolveReviewer,
  reviewStrategyKey,
  type ReviewerChoice,
  originalRequirements,
  reviewDepthForWorkflow,
  validationSummary,
} from '../../utils/codeReview';
import type { ReviewDepth, ReviewDiffScope } from '../../ipc/types';
import ToolDiffView from './ToolDiffView.vue';
import AttachmentViewer from './AttachmentViewer.vue';
import QuestionCard from './QuestionCard.vue';
import {
  extractQuestions,
  extractQuestionWizard,
  extractQuickReplyPanel,
  type AgentQuestion,
} from '../../utils/agentQuestions';
import { extractToolDiffs, type ToolDiff } from '../../utils/toolDiff';
import {
  shortFilePath,
  summarizeDiffGroup,
  type ChangesEntry,
  type ChangesGroupSummary,
} from '../../utils/turnSummary';
import {
  summarizeExecutionTimeline,
  type ExecutionTimelineItem,
  type ExecutionTimelineSummary,
} from '../../utils/executionTimeline';
import { computeOrchestrationSnapshot, formatActivitySummary } from '../../utils/orchestrationGraph';
import { reviewLifecycle } from '../../utils/reviewLifecycle';
import { resolveSessionStatus } from '../../utils/sessionStatus';
import { claudeContextTokens } from '../../utils/claudeUsage';
import { CODEX_RATE_LIMITS_METHOD, CODEX_USAGE_METHOD, codexUsage } from '../../utils/codexUsage';
import { asOfLabel, loadLimits, saveLimits, type CachedLimits } from '../../utils/limitsCache';
import {
  CODEX_MODELS_METHOD,
  codexEffortsFor,
  codexModelsFromEvents,
  loadCodexModels,
  saveCodexModels,
  type CodexModel,
} from '../../utils/codexModels';
import {
  computeTurnTelemetry,
  formatElapsed,
  formatTokenCount,
  usageTone,
} from '../../utils/turnTelemetry';
import {
  buildFallbackCompactNotice,
  CONTEXT_COMPACT_METHOD,
  formatCompactNotice,
  isCompactCommand,
} from '../../utils/compactNotice';
import {
  findPreferredAntigravityModel,
  normalizeAgentWorkflowConfig,
} from '../../utils/agentWorkflow';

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
  noticeTone?: 'warn' | 'compact' | 'stopped';
  raw?: unknown;
  attachments?: PromptAttachment[];
  /** Text files inlined into a user prompt, shown as chips. */
  textFiles?: InlineFile[];
  diffs?: ToolDiff[];
  questions?: AgentQuestion[];
}

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const review = useReviewStore();

/**
 * Folder the open session's agent works in: its isolated worktree or
 * repository, else the open folder. File paths in the timeline (chips,
 * changed files, tool steps) are relative to this.
 */
const sessionRoot = computed<string | null>(
  () => agents.activeSession?.workdir || workspace.workspace?.canonicalPath || null,
);
const github = useGitHubStore();

/** Emitted by the backend when a restored agent could not reopen its context. */
const CONTEXT_RESET_METHOD = 'nostd/context-reset';
const TURN_STOPPED_METHOD = 'nostd/turn-stopped';

/** Events since the agent's current context began (after the last reset marker). */
function eventsInCurrentContext(events: AgentEvent[]): AgentEvent[] {
  for (let i = events.length - 1; i >= 0; i -= 1) {
    if (events[i].method === CONTEXT_RESET_METHOD) return events.slice(i + 1);
  }
  return events;
}
const showInspector = ref(true);
const inspectorTab = ref<'context' | 'orchestration' | 'review' | 'terminal'>('context');
const ORCH_PIN_KEY = 'nostd.agents.orchestrationPinned';
const orchestrationPinned = ref(localStorage.getItem(ORCH_PIN_KEY) === '1');
watch(orchestrationPinned, (v) => localStorage.setItem(ORCH_PIN_KEY, v ? '1' : '0'));
const orchestrationCanvasOpen = ref(false);
function onCanvasKeydown(ev: KeyboardEvent): void {
  if (ev.key === 'Escape' && orchestrationCanvasOpen.value) {
    ev.stopPropagation();
    orchestrationCanvasOpen.value = false;
  }
}
watch(orchestrationCanvasOpen, (open) => {
  if (open) window.addEventListener('keydown', onCanvasKeydown, true);
  else window.removeEventListener('keydown', onCanvasKeydown, true);
});
onBeforeUnmount(() => window.removeEventListener('keydown', onCanvasKeydown, true));
const inspectorWidth = ref(320);
let inspectorResizeCleanup: (() => void) | null = null;

function startInspectorResize(ev: MouseEvent): void {
  ev.preventDefault();
  inspectorResizeCleanup?.();
  const startX = ev.clientX;
  const startW = inspectorWidth.value;
  const onMove = (moveEv: MouseEvent) => {
    const delta = startX - moveEv.clientX;
    inspectorWidth.value = Math.max(260, Math.min(640, startW + delta));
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
  if (scrollRafId !== null) {
    cancelAnimationFrame(scrollRafId);
    scrollRafId = null;
  }
  if (measureRafId !== null) {
    cancelAnimationFrame(measureRafId);
    measureRafId = null;
  }
  if (telemetryTimer) {
    clearInterval(telemetryTimer);
    telemetryTimer = null;
  }
  scrollContainerObserver?.disconnect();
  scrollContainerObserver = null;
  blockResizeObserver?.disconnect();
  blockResizeObserver = null;
  observedBlockEls.clear();
});
const composerRef = ref<InstanceType<typeof AgentComposer> | null>(null);
const openToolGroups = ref<Record<string, boolean>>({});
const openDiffKeys = ref<Record<string, boolean>>({});

function toggleToolGroup(blockId: string): void {
  openToolGroups.value = {
    ...openToolGroups.value,
    [blockId]: !openToolGroups.value[blockId],
  };
}

function toggleDiffEntry(key: string): void {
  openDiffKeys.value = {
    ...openDiffKeys.value,
    [key]: !openDiffKeys.value[key],
  };
}

function toggleAllDiffEntries(entries: ChangesEntry[]): void {
  const allOpen = entries.length > 0 && entries.every((e) => Boolean(openDiffKeys.value[e.key]));
  const next = { ...openDiffKeys.value };
  for (const entry of entries) {
    next[entry.key] = !allOpen;
  }
  openDiffKeys.value = next;
}

async function reviewChangesCard(entries: ChangesEntry[]): Promise<void> {
  await refreshSessionChanges();
  const first = entries[0];
  if (!first) return;
  const gitEntry = sessionGitSummary.value?.entries.find((e) => e.relativePath === first.openPath);
  if (gitEntry) {
    await openChangeDiffInSplit(gitEntry.relativePath, gitEntry.staged, gitEntry.unstaged);
  } else {
    await openAgentFileInSplit(first.openPath);
  }
}

/** Stops the running reply in place; the conversation and its context stay. */
async function onInterruptActiveSession(): Promise<void> {
  if (!agents.activeSession) return;
  await agents.stopPrompt(agents.activeSession.id);
}

function openExplorerToAttachContext(): void {
  workspace.setSidebarPanel('explorer');
}

const chatScrollRef = ref<HTMLElement | null>(null);
const stickToBottom = ref(true);
const STICKY_BOTTOM_THRESHOLD_PX = 48;
const scrollTop = ref(0);
const viewportHeight = ref(640);
const measuredVersion = ref(0);
const measuredHeights = new Map<string, number>();
const blockElToId = new WeakMap<Element, string>();
const observedBlockEls = new Map<string, Element>();
let scrollRafId: number | null = null;
let measureRafId: number | null = null;
let scrollContainerObserver: ResizeObserver | null = null;
let blockResizeObserver: ResizeObserver | null = null;

function scheduleMeasureBump(): void {
  if (measureRafId !== null) return;
  measureRafId = requestAnimationFrame(() => {
    measureRafId = null;
    measuredVersion.value += 1;
    // Measured heights replace estimates and shift spacer sizes; re-pin.
    if (stickToBottom.value) scrollToBottom(false);
  });
}

function bindTimelineBlockEl(id: string, el: unknown): void {
  const prev = observedBlockEls.get(id);
  if (el instanceof HTMLElement) {
    if (prev === el) return;
    if (prev) blockResizeObserver?.unobserve(prev);
    blockElToId.set(el, id);
    observedBlockEls.set(id, el);
    blockResizeObserver?.observe(el);
    if (el.offsetHeight > 0 && recordMeasuredHeight(measuredHeights, id, el.offsetHeight)) {
      scheduleMeasureBump();
    }
    return;
  }
  if (prev) {
    blockResizeObserver?.unobserve(prev);
    observedBlockEls.delete(id);
  }
}

function isNearBottom(el: HTMLElement): boolean {
  return el.scrollHeight - el.scrollTop - el.clientHeight <= STICKY_BOTTOM_THRESHOLD_PX;
}

function onChatScroll(): void {
  if (scrollRafId !== null) return;
  scrollRafId = requestAnimationFrame(() => {
    scrollRafId = null;
    const el = chatScrollRef.value;
    if (!el) return;
    stickToBottom.value = isNearBottom(el);
    scrollTop.value = el.scrollTop;
    if (el.clientHeight > 0) {
      viewportHeight.value = el.clientHeight;
    }
  });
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
    scrollTop.value = el.scrollTop;
    if (el.clientHeight > 0) {
      viewportHeight.value = el.clientHeight;
    }
  });
}

const chatProviders = computed(() => agents.providers.filter((p) => isChatProvider(p) && p.enabled));

const activeChatProvider = computed(() => {
  if (agents.activeSession) {
    return agents.providers.find((p) => p.provider === agents.activeSession?.provider);
  }
  return (
    chatProviders.value.find((p) => p.provider === agents.preferredProvider) ??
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

const hasUnansweredQuestionCard = computed(() =>
  chatTimeline.value.some(
    (item) => Boolean(item.questions?.length) && !answeredQuestionIds.value.has(item.id),
  ),
);

const latestQuickReplyPrompt = computed<{
  itemId: string;
  questions: AgentQuestion[];
  replyMap: Record<string, string>;
} | null>(() => {
  if (
    agents.loading ||
    sessionPermissions.value.length > 0 ||
    hasUnansweredQuestionCard.value ||
    !canSendPrompt.value
  ) {
    return null;
  }
  const items = chatTimeline.value;
  if (items.length === 0) return null;
  const last = items[items.length - 1];
  if (last.kind !== 'assistant' || last.id === dismissedQuickReplyItemId.value) {
    return null;
  }
  // Several questions: one wizard step each, answered together.
  const wizard = extractQuestionWizard(last.text);
  if (wizard) return { itemId: last.id, questions: wizard, replyMap: {} };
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
    composerRef.value?.setDraftAndFocus(`${text} `);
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
  if (provider) return providerShortLabel(provider);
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
  const activeEl = document.activeElement as HTMLTextAreaElement | null;
  if (activeEl?.tagName === 'TEXTAREA' && activeEl.value.trim().length > 0) return;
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

function onApprovalModeChange(mode: AgentApprovalMode): void {
  void agents.setApprovalMode(mode);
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
  if (typeof ResizeObserver !== 'undefined') {
    blockResizeObserver = new ResizeObserver((entries) => {
      let changed = false;
      for (const entry of entries) {
        const id = blockElToId.get(entry.target);
        if (!id) continue;
        const height =
          entry.borderBoxSize?.[0]?.blockSize ??
          (entry.target instanceof HTMLElement ? entry.target.offsetHeight : entry.contentRect.height);
        if (recordMeasuredHeight(measuredHeights, id, height)) {
          changed = true;
        }
      }
      if (changed) scheduleMeasureBump();
    });
    if (chatScrollRef.value) {
      viewportHeight.value = chatScrollRef.value.clientHeight || 640;
      scrollContainerObserver = new ResizeObserver((entries) => {
        const h = entries[0]?.contentRect.height ?? chatScrollRef.value?.clientHeight ?? 0;
        if (h > 0) {
          viewportHeight.value = h;
          // Pane became visible or resized: keep the tail in view.
          if (stickToBottom.value) scrollToBottom(false);
        }
      });
      scrollContainerObserver.observe(chatScrollRef.value);
    }
  }
  // A restored session doesn't trigger the activeSessionId watcher, so the
  // virtual window renders the tail while scrollTop stays at 0 (blank pane).
  scrollToBottom(true);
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
  const promptSeqById = new Map<string, number>();
  for (const p of prompts) {
    promptSeqById.set(p.id, p.afterSequence);
  }
  const items: ChatTimelineItem[] = [];
  let promptIdx = 0;

  const flushPromptsUpTo = (seq: number) => {
    while (promptIdx < prompts.length && prompts[promptIdx].afterSequence <= seq) {
      const p = prompts[promptIdx];
      const split = splitAttachedFiles(p.text);
      items.push({
        id: p.id,
        kind: 'user',
        text: split.text,
        attachments: p.attachments,
        textFiles: split.files,
      });
      promptIdx += 1;
    }
  };

  flushPromptsUpTo(0);

  for (const ev of events) {
    flushPromptsUpTo(ev.sequence - 1);
    if (
      ev.method === 'claude/usage' ||
      ev.method === 'acp/models' ||
      ev.method === 'acp/usage' ||
      ev.method === 'http/models' ||
      ev.method === 'http/usage' ||
      ev.method === CODEX_USAGE_METHOD ||
      ev.method === CODEX_RATE_LIMITS_METHOD ||
      ev.method === CODEX_MODELS_METHOD
    ) {
      continue;
    }
    if (ev.method === CONTEXT_RESET_METHOD) {
      const reason = (ev.payload as Record<string, unknown> | null)?.reason;
      items.push({
        id: `notice-${ev.sequence}`,
        kind: 'notice',
        noticeTone: 'warn',
        text: typeof reason === 'string' ? reason : 'The agent started a fresh context.',
      });
      continue;
    }
    if (ev.method === TURN_STOPPED_METHOD) {
      items.push({
        id: `stopped-${ev.sequence}`,
        kind: 'notice',
        noticeTone: 'stopped',
        text: 'Stopped by you',
      });
      continue;
    }
    if (ev.method === CONTEXT_COMPACT_METHOD) {
      items.push({
        id: `compact-${ev.sequence}`,
        kind: 'notice',
        noticeTone: 'compact',
        text: formatCompactNotice(ev.payload as Record<string, unknown> | null),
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
      updateType === 'config_option_update' ||
      updateType === 'session_info_update'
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

  // Any tool step from an already-finished turn (followed by a later user prompt,
  // or while the session is idle) must not spin forever if its final status update
  // was missed (e.g. after a restart or cancellation).
  const sessionIdle =
    !agents.loading &&
    agents.activeSession?.state !== 'running' &&
    agents.activeSession?.state !== 'awaiting-approval';
  let sawLaterUser = false;
  for (let i = items.length - 1; i >= 0; i -= 1) {
    const it = items[i];
    if (it.kind === 'user') {
      sawLaterUser = true;
      continue;
    }
    if (
      it.kind === 'tool' &&
      (sawLaterUser || sessionIdle) &&
      (!it.status || it.status === 'pending' || it.status === 'in_progress')
    ) {
      it.status = 'completed';
    }
  }

  // For completed silent /compact turns (e.g. older saved sessions before
  // nostd/context-compact markers existed), synthesize a visible divider.
  const out: ChatTimelineItem[] = [];
  for (let i = 0; i < items.length; i += 1) {
    const it = items[i];
    out.push(it);
    if (it.kind !== 'user' || !isCompactCommand(it.text)) continue;
    let nextUserIdx = items.length;
    for (let j = i + 1; j < items.length; j += 1) {
      if (items[j].kind === 'user') {
        nextUserIdx = j;
        break;
      }
    }
    const turnFinished = nextUserIdx < items.length || sessionIdle;
    if (turnFinished && nextUserIdx === i + 1) {
      const afterSeq = promptSeqById.get(it.id) ?? 0;
      const upToSeq =
        nextUserIdx < items.length
          ? (promptSeqById.get(items[nextUserIdx].id) ?? Number.MAX_SAFE_INTEGER)
          : Number.MAX_SAFE_INTEGER;
      out.push({
        id: `compact-fallback-${it.id}`,
        kind: 'notice',
        noticeTone: 'compact',
        text: buildFallbackCompactNotice(events, afterSeq, upToSeq),
      });
    }
  }

  return out;
});

const loadingStatusLabel = computed(() => {
  const items = chatTimeline.value;
  const last = items[items.length - 1];
  if (last?.kind === 'user' && isCompactCommand(last.text)) {
    return 'Compacting conversation';
  }
  return 'Thinking';
});

/** Live execution telemetry for the in-flight turn (replaces a bare "Thinking"). */
const turnTelemetry = computed(() =>
  computeTurnTelemetry(chatTimeline.value, {
    workspaceRoot: sessionRoot.value,
    compacting: loadingStatusLabel.value === 'Compacting conversation',
  }),
);
const telemetryExpanded = ref(false);
const telemetryNow = ref(Date.now());
const lastTurnElapsedBySession = ref<Record<string, string>>({});
let telemetryTimer: ReturnType<typeof setInterval> | null = null;
let telemetryFallbackStart: number | null = null;

watch(
  () => [agents.loading, agents.activeSessionId] as const,
  ([loading, sid], prev) => {
    const [prevLoading, prevSid] = prev ?? [false, null];
    if (loading) {
      telemetryNow.value = Date.now();
      telemetryFallbackStart = Date.now();
      if (!telemetryTimer) {
        telemetryTimer = setInterval(() => {
          telemetryNow.value = Date.now();
        }, 1000);
      }
    } else {
      // Record the turn time only when that session's turn ended, not when
      // the user switched away from a running session.
      if (prevLoading && sid && sid === prevSid) {
        const startedAt = agents.promptStartedAt[sid] || telemetryFallbackStart;
        if (startedAt) {
          lastTurnElapsedBySession.value = {
            ...lastTurnElapsedBySession.value,
            [sid]: formatElapsed(Date.now() - startedAt),
          };
        }
      }
      telemetryFallbackStart = null;
      telemetryExpanded.value = false;
      if (telemetryTimer) {
        clearInterval(telemetryTimer);
        telemetryTimer = null;
      }
    }
  },
  { immediate: true },
);

const telemetryElapsed = computed(() => {
  const sid = agents.activeSessionId;
  const startedAt = (sid && agents.promptStartedAt[sid]) || telemetryFallbackStart || telemetryNow.value;
  return formatElapsed(telemetryNow.value - startedAt);
});

/** Per-session git environment: which tree/branch the agent writes to. */
const sessionEnv = ref<AgentSessionEnvironment | null>(null);
let sessionEnvGen = 0;

async function refreshSessionEnvironment(): Promise<void> {
  const sid = agents.activeSessionId;
  const gen = ++sessionEnvGen;
  if (!sid) {
    sessionEnv.value = null;
    return;
  }
  try {
    const env = await agentSessionEnvironment(sid);
    if (gen === sessionEnvGen) sessionEnv.value = env;
  } catch {
    if (gen === sessionEnvGen) sessionEnv.value = null;
  }
}

/**
 * Git status of the open session's own folder. Sessions in the open folder
 * use the workspace's status; worktrees and other repositories are read
 * separately so their changes aren't mixed up with the open folder's.
 */
const sessionOwnGit = ref<{ workdir: string; summary: GitStatusSummary } | null>(null);
let sessionGitGen = 0;
const sessionGitSummary = computed<GitStatusSummary | null>(() => {
  const dir = agents.activeSession?.workdir;
  if (!dir || dir === workspace.workspace?.canonicalPath) return workspace.gitSummary;
  return sessionOwnGit.value?.workdir === dir ? sessionOwnGit.value.summary : null;
});

async function refreshSessionGit(): Promise<void> {
  const dir = agents.activeSession?.workdir;
  const gen = ++sessionGitGen;
  if (!dir || dir === workspace.workspace?.canonicalPath) {
    sessionOwnGit.value = null;
    return;
  }
  try {
    const summary = await agentGitStatus(dir);
    if (gen === sessionGitGen) sessionOwnGit.value = { workdir: dir, summary };
  } catch {
    if (gen === sessionGitGen) sessionOwnGit.value = null;
  }
}

/** Refreshes the git status shown for the open session (its own folder). */
async function refreshSessionChanges(): Promise<void> {
  await workspace.refreshGit();
  await refreshSessionGit();
}

watch(
  () => [agents.activeSessionId, agents.loading, workspace.gitSummary] as const,
  () => {
    void refreshSessionEnvironment();
    void refreshSessionGit();
  },
  { immediate: true },
);

/** Live sessions running directly in the workspace root (not isolated). */
const concurrentSharedSessions = computed(() => {
  const root = workspace.workspace?.canonicalPath;
  return agents.sessions.filter(
    (sess) => sess.state !== 'closed' && (!sess.workdir || sess.workdir === root),
  ).length;
});

/** The repository the open chat runs in, which can differ from the focused workspace. */
const sessionRepo = computed(() => {
  const env = sessionEnv.value?.sessionId === agents.activeSessionId ? sessionEnv.value : null;
  if (!env) return null;
  const match = workspace.workspaceGroups
    .flatMap((g) => g.repos)
    .find((r) => r.canonicalPath === env.workspaceRoot);
  const parts = env.workspaceRoot.split(/[\\/]/).filter(Boolean);
  return {
    name: match?.name ?? parts[parts.length - 1] ?? env.workspaceRoot,
    path: env.workspaceRoot,
    elsewhere: Boolean(workspace.workspace) && env.workspaceRoot !== workspace.workspace?.canonicalPath,
  };
});

const sessionWorkdirLabel = computed(() => {
  const env = sessionEnv.value;
  if (!env) return '';
  const parts = env.workdir.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? env.workdir;
});

type SubscriptionMeter = {
  key: string;
  label: string;
  pct: number;
  reset: string | null;
  tone: string;
  /** Set when the numbers come from an earlier reply, e.g. "as of 14:05". */
  asOf: string | null;
};

/** Live Claude limit windows from this session's replies (raw reset epochs). */
const claudeLiveLimits = computed<CachedLimits | null>(() => {
  const u = claudeUsage.value;
  if (!u) return null;
  const windows: CachedLimits['windows'] = [];
  if (u.fiveHourPct !== null) {
    windows.push({ key: '5h', label: '5-hour window', pct: u.fiveHourPct, resetsAt: u.fiveHourResetsAt });
  }
  if (u.sevenDayPct !== null) {
    windows.push({ key: '7d', label: '7-day window', pct: u.sevenDayPct, resetsAt: u.sevenDayResetsAt });
  }
  return windows.length > 0 ? { at: Date.now(), windows } : null;
});

/** Limits Claude reported in an earlier chat for the active account. */
const cachedClaudeLimits = ref<CachedLimits | null>(null);

/**
 * Account the Claude limits belong to: the open chat's own account (chats can
 * run on different accounts), else the account new chats start with.
 */
const claudeLimitsProfileId = computed(() => {
  const session = agents.activeSession;
  return session?.provider === 'claude-terminal'
    ? agents.sessionProfileId(session.id)
    : agents.getActiveProfileId('claude-terminal');
});

function reloadCachedClaudeLimits(): void {
  cachedClaudeLimits.value =
    activeChatProvider.value?.provider === 'claude-terminal'
      ? loadLimits('claude-terminal', claudeLimitsProfileId.value)
      : null;
}


/** Subscription rate-limit windows, coloured by how close they are to the limit. */
const subscriptionMeters = computed<SubscriptionMeter[]>(() => {
  const provider = activeChatProvider.value?.provider;
  if (provider === 'codex') {
    return (codexUsageInfo.value?.limits ?? []).map((w) => ({
      key: w.key,
      label: w.label,
      pct: w.pct,
      reset: formatResetTime(w.resetsAt),
      tone: usageTone(w.pct),
      asOf: null,
    }));
  }
  if (provider !== 'claude-terminal') return [];
  const live = claudeLiveLimits.value;
  const source = live ?? cachedClaudeLimits.value;
  if (!source) return [];
  const asOf = live ? null : asOfLabel(source.at);
  return source.windows.map((w) => ({
    key: w.key,
    label: w.label,
    pct: w.pct,
    reset: formatResetTime(w.resetsAt),
    tone: usageTone(w.pct),
    asOf,
  }));
});

const telemetryStats = computed(() => {
  const t = turnTelemetry.value;
  const out: string[] = [];
  if (t.commandCount > 0) out.push(`${t.commandCount} command${t.commandCount === 1 ? '' : 's'}`);
  if (t.filesInspected > 0) {
    out.push(`${t.filesInspected} file${t.filesInspected === 1 ? '' : 's'} inspected`);
  }
  if (t.filesEdited > 0) out.push(`${t.filesEdited} file${t.filesEdited === 1 ? '' : 's'} edited`);
  if (t.approxTokens > 0) out.push(`~${formatTokenCount(t.approxTokens)} tokens`);
  return out;
});

type DraftTimelineBlock =
  | { kind: 'item'; id: string; item: ChatTimelineItem; afterLastUser: boolean }
  | { kind: 'tools'; id: string; items: ExecutionTimelineItem[]; afterLastUser: boolean }
  | { kind: 'changes'; id: string; items: ChatTimelineItem[]; afterLastUser: boolean };

type TimelineBlock =
  | { kind: 'item'; id: string; item: ChatTimelineItem; afterLastUser: boolean }
  | {
      kind: 'tools';
      id: string;
      items: ExecutionTimelineItem[];
      summary: ExecutionTimelineSummary;
      isLive: boolean;
    }
  | { kind: 'changes'; id: string; items: ChatTimelineItem[]; summary: ChangesGroupSummary };

function isPlainToolStep(item: ChatTimelineItem): item is ChatTimelineItem & { kind: 'tool' } {
  return item.kind === 'tool' && !item.questions?.length && !item.diffs?.length;
}

function isActivityStep(item: ChatTimelineItem): item is ChatTimelineItem & ExecutionTimelineItem {
  return item.kind === 'thought' || isPlainToolStep(item);
}

function isDiffToolStep(item: ChatTimelineItem): boolean {
  return item.kind === 'tool' && Boolean(item.diffs?.length) && !item.questions?.length;
}

/**
 * Consecutive reasoning thoughts and plain tool steps consolidate into one
 * expandable execution timeline card, and consecutive file-diff steps group
 * into one compact Changes card.
 */
const timelineBlocks = computed<TimelineBlock[]>(() => {
  const rawItems = chatTimeline.value;
  let lastUserIdx = -1;
  for (let i = rawItems.length - 1; i >= 0; i -= 1) {
    if (rawItems[i].kind === 'user') {
      lastUserIdx = i;
      break;
    }
  }

  const draftBlocks: DraftTimelineBlock[] = [];
  let prevItem: ChatTimelineItem | null = null;
  for (let idx = 0; idx < rawItems.length; idx += 1) {
    const item = rawItems[idx];
    const afterLastUser = idx > lastUserIdx;
    // ACP echoes ask_question prompts as a bulleted `[1] ...` assistant message right after the tool call.
    if (
      item.kind === 'assistant' &&
      prevItem?.questions?.length &&
      prevItem.questions.some((q) => item.text.includes(q.question))
    ) {
      continue;
    }
    prevItem = item;
    if (isActivityStep(item)) {
      const last = draftBlocks[draftBlocks.length - 1];
      if (last && last.kind === 'tools') {
        last.items.push(item);
        last.afterLastUser = last.afterLastUser || afterLastUser;
      } else {
        draftBlocks.push({
          kind: 'tools',
          id: `tools-${item.id}`,
          items: [item],
          afterLastUser,
        });
      }
    } else if (isDiffToolStep(item)) {
      const last = draftBlocks[draftBlocks.length - 1];
      if (last && last.kind === 'changes') {
        last.items.push(item);
        last.afterLastUser = last.afterLastUser || afterLastUser;
      } else {
        draftBlocks.push({
          kind: 'changes',
          id: `changes-${item.id}`,
          items: [item],
          afterLastUser,
        });
      }
    } else {
      draftBlocks.push({ kind: 'item', id: item.id, item, afterLastUser });
    }
  }

  const root = sessionRoot.value;
  const lastIdx = draftBlocks.length - 1;
  return draftBlocks.map((block, bIdx) => {
    if (block.kind === 'tools') {
      const isLive = agents.loading && bIdx === lastIdx && block.afterLastUser;
      return {
        kind: 'tools',
        id: block.id,
        items: block.items,
        isLive,
        summary: summarizeExecutionTimeline(block.items, { workspaceRoot: root, isLive }),
      };
    }
    if (block.kind === 'changes') {
      return {
        kind: 'changes',
        id: block.id,
        items: block.items,
        summary: summarizeDiffGroup(block.items, root),
      };
    }
    return block;
  });
});

const sessionEditedFilesCount = computed(() => {
  const editedKeys = new Set<string>();
  for (const block of timelineBlocks.value) {
    if (block.kind === 'changes') {
      for (const entry of block.summary.entries) {
        editedKeys.add(entry.openPath || entry.key);
      }
    }
  }
  return editedKeys.size;
});

const hideDuplicateTelemetryCard = computed(() => {
  const tail = timelineBlocks.value[timelineBlocks.value.length - 1];
  return Boolean(tail && tail.kind === 'tools' && tail.isLive);
});

const virtualWindow = computed(() => {
  // Touch measuredVersion so ResizeObserver updates recompute spacers.
  void measuredVersion.value;
  const descriptors: VirtualBlockEstimateInput[] = timelineBlocks.value.map((block) => {
    if (block.kind === 'tools') {
      return { id: block.id, kind: 'tools', phaseCount: block.summary.phases.length };
    }
    if (block.kind === 'changes') {
      return { id: block.id, kind: 'changes', fileCount: block.summary.fileCount };
    }
    return {
      id: block.id,
      kind: 'item',
      itemKind: block.item.kind,
      textLength: block.item.text.length,
    };
  });
  return computeVirtualWindow(descriptors, measuredHeights, {
    scrollTop: scrollTop.value,
    viewportHeight: viewportHeight.value,
    stickToBottom: stickToBottom.value,
  });
});

const visibleTimelineBlocks = computed(() =>
  timelineBlocks.value.slice(virtualWindow.value.startIndex, virtualWindow.value.endIndex),
);

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function toolInput(item: { raw?: unknown }): Record<string, unknown> | null {
  const raw = asRecord(item.raw);
  return asRecord(raw?.rawInput) ?? asRecord(raw?.args) ?? asRecord(raw?.input);
}

/** One-line preview of what the tool acted on (command, shortened path, pattern...). */
function toolDetail(item: { title?: string; raw?: unknown }): string {
  const input = toolInput(item);
  if (!input) return '';
  const root = sessionRoot.value;
  for (const key of ['command', 'CommandLine', 'file_path', 'path', 'Path', 'pattern', 'url', 'query', 'description']) {
    const v = input[key];
    if (typeof v === 'string' && v.trim()) {
      const oneLine =
        key === 'file_path' || key === 'path' || key === 'Path'
          ? shortFilePath(v, root)
          : v.trim().replace(/\s+/g, ' ');
      // Skip echoing the title (some agents put the command in both).
      if (oneLine && oneLine !== item.title) return oneLine;
    }
  }
  return '';
}

/** Text output of a tool call, if the agent reported any. */
function toolOutput(item: { raw?: unknown }): string {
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
  if (status === 'completed' || status === 'done' || status === 'success') return 'ok';
  if (
    status === 'failed' ||
    status === 'error' ||
    status === 'canceled' ||
    status === 'cancelled'
  ) {
    return 'fail';
  }
  return 'run';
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
    measuredHeights.clear();
    scrollTop.value = 0;
    measuredVersion.value += 1;
    scrollToBottom(true);
  },
);

const markdownCache = new MarkdownHtmlCache();
function cachedMarkdownHtml(text: string, isStreaming = false): string {
  return markdownCache.render(text, sessionRoot.value, isStreaming);
}

// Render ```mermaid blocks as diagrams once the timeline settles. The reply
// still streaming is skipped so half-written diagrams don't flash errors.
let mermaidTimer: ReturnType<typeof setTimeout> | null = null;
function scheduleMermaid(): void {
  if (mermaidTimer) clearTimeout(mermaidTimer);
  mermaidTimer = setTimeout(() => {
    mermaidTimer = null;
    const root = chatScrollRef.value;
    const msgs = root?.querySelectorAll('.assistant-msg');
    const streamingMsg = agents.loading && msgs && msgs.length > 0 ? msgs[msgs.length - 1] : null;
    void renderMermaidIn(root, { skip: (b) => !!streamingMsg?.contains(b) });
  }, 250);
}
onUpdated(scheduleMermaid);
onBeforeUnmount(() => {
  if (mermaidTimer) clearTimeout(mermaidTimer);
});

function onAssistantMarkdownClick(ev: MouseEvent): void {
  if (handleCodeCopyClick(ev)) return;
  if (handleExternalLinkClick(ev)) return;
  const target = (ev.target as HTMLElement | null)?.closest('button.md-file-link') as HTMLElement | null;
  if (!target) return;
  const filePath = target.dataset.filePath;
  if (!filePath) return;
  ev.preventDefault();
  const lineRaw = target.dataset.fileLine;
  const line = lineRaw ? Number(lineRaw) : undefined;
  void openAgentFileInSplit(filePath, Number.isFinite(line) ? line : undefined);
}

const openRawEvents = ref<Record<string, boolean>>({});
function onToggleRawEvent(id: string, ev: Event): void {
  const isOpen = (ev.target as HTMLDetailsElement | null)?.open ?? false;
  if (isOpen) {
    openRawEvents.value = { ...openRawEvents.value, [id]: true };
  }
}

function selectChatProvider(provider: AgentProviderId): void {
  agents.selectChatProvider(provider);
}

function startNewChatForActiveProvider(): void {
  if (agents.activeSession) {
    agents.preferredProvider = agents.activeSession.provider;
  }
  agents.startNewChat();
}

/**
 * Tabs above the conversation show only pinned sessions, plus the session being
 * viewed (as a transient tab). The sidebar is the full session list.
 */
const tabSessions = computed(() =>
  agents.sessions
    .map((session, index) => ({
      session,
      index,
      pinned: agents.isSessionPinned(session.id),
      status: resolveSessionStatus({
        state: session.state,
        promptInFlight: agents.isTurnRunning(session.id),
        hasPendingPermission: agents.pendingPermissions.some((p) => p.sessionId === session.id),
        finishedUnseen: agents.isFinishedUnseen(session.id),
      }),
    }))
    .filter((t) => t.pinned || t.session.id === agents.activeSessionId),
);

function sessionTabLabel(sessionId: string, provider: AgentProviderId, idx: number): string {
  const customOrPrompt = agents.getSessionTitle(sessionId);
  const prefix = providerShortLabel(provider);
  if (customOrPrompt) {
    const short = customOrPrompt.length > 26 ? `${customOrPrompt.slice(0, 26)}…` : customOrPrompt;
    return `${prefix}: ${short}`;
  }
  return `${prefix} #${idx + 1}`;
}

const viewingAttachment = ref<PromptAttachment | null>(null);
const viewingTextFile = ref<InlineFile | null>(null);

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

async function onSendPrompt(text: string, binaryAttachments: PromptAttachment[] = []): Promise<void> {
  const trimmed = text.trim();
  if (!trimmed || !workspace.workspace) return;

  if (!agents.activeSession) {
    if (!activeChatProvider.value) return;
    await agents.startAcpSession(activeChatProvider.value.provider);
  }
  scrollToBottom(true);
  await agents.sendPrompt(trimmed, binaryAttachments);
}

const DEFAULT_AGY_MODELS: Array<{ modelId: string; name: string }> = [
  { modelId: 'gemini-pro-orchestrator-carbon', name: 'Orchestrator (Carbon)' },
  { modelId: 'gemini-pro-orchestrator-neon', name: 'Orchestrator (Neon)' },
  { modelId: 'gemini-4-neon-high', name: 'Gemini 4 Neon (High)' },
  { modelId: 'gemini-4-carbon-high', name: 'Gemini 4 Carbon (High)' },
  { modelId: 'gemini-4-argon-high', name: 'Gemini 4 Argon (High)' },
  { modelId: 'gemini-4-hydrogen-high', name: 'Gemini 4 Hydrogen (High)' },
  { modelId: 'gemini-4-hydrogen-xhigh', name: 'Gemini 4 Hydrogen (XHigh)' },
  { modelId: 'gemini-3.8-flash-high', name: 'Gemini 3.8 Flash (High)' },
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

const workflowConfig = computed(() => normalizeAgentWorkflowConfig(workspace.settings.agentWorkflow));

// SC-08: nostd context package for the session's repository.
const contextRepo = computed(() => {
  const g = workspace.activeGroup;
  if (!g) return null;
  const env = sessionEnv.value?.sessionId === agents.activeSessionId ? sessionEnv.value : null;
  const byRoot = env ? g.repos.find((r) => r.canonicalPath === env.workspaceRoot) : undefined;
  return byRoot ?? g.repos.find((r) => r.workspaceId === workspace.focusedRepoId) ?? null;
});
const contextStrategy = computed(() => contextStrategyFor(workflowConfig.value));
const contextLastPrompt = computed(() => lastPromptText(agents.userPrompts, agents.activeSessionId));

async function openContextEvidence(repoId: string, relativePath: string, line: number): Promise<void> {
  if (workspace.focusedRepoId !== repoId) await workspace.switchRepository(repoId);
  await openFileInSplit(relativePath, line);
}

// SC-14: "Remember as convention" proposes a pending memory record.
const memorySectionRef = ref<InstanceType<typeof MemorySection> | null>(null);
const memoryNotice = ref<string | null>(null);
// Records change elsewhere (task proposals, source edits): reload on show.
watch(
  () => inspectorTab.value === 'context' && showInspector.value,
  (visible) => {
    if (visible) void memorySectionRef.value?.load();
  },
);
async function rememberFinding(f: ReviewFinding): Promise<void> {
  const ws = workspace.activeGroup?.id;
  const run = reviewRun.value;
  if (!ws || !run) return;
  const repoId = contextRepo.value?.workspaceId ?? null;
  const base = {
    repoId,
    kind: 'convention' as const,
    body: findingMemoryBody(f.title, f.detail),
    reviewRunId: run.reviewSessionId,
    propose: true,
  };
  try {
    try {
      await memoryCreate(ws, {
        ...base,
        files: repoId && f.file && f.line ? [{ repoId, path: f.file, startLine: f.line, endLine: f.line }] : [],
      });
    } catch {
      // The location may not resolve in the repository root (e.g. a run
      // worktree): keep the proposal without a source reference.
      await memoryCreate(ws, base);
    }
    memoryNotice.value = 'Proposed as memory. It is used only after you approve it below.';
    inspectorTab.value = 'context';
    await memorySectionRef.value?.load();
  } catch (err) {
    memoryNotice.value = formatIpcError(err);
    inspectorTab.value = 'context';
  }
}

function attachContextPackage(name: string, content: string): void {
  composerRef.value?.addTextAttachment(name, content);
}

// SC-09: a task's stage package queued for this session's composer.
watch(
  () => [composerHandoffTick.value, agents.activeSessionId, !!composerRef.value] as const,
  () => {
    if (!composerRef.value) return;
    const item = takeComposerAttachment(agents.activeSessionId);
    if (item) composerRef.value.addTextAttachment(item.name, item.content);
    // SC-13: `/speckit.<cmd>` text inserted into the draft (not sent).
    const draft = takeComposerDraft(agents.activeSessionId);
    if (draft) composerRef.value.insertDraftText(draft);
  },
  { flush: 'post', immediate: true },
);
const workflowActiveOrchestrator = computed(() =>
  findPreferredAntigravityModel(acpAvailableModels.value, workflowConfig.value),
);

const httpAvailableModels = computed<Array<{ id: string; name: string }>>(() => {
  const active = activeChatProvider.value?.provider;
  if (!active || !isHttpChatProvider(active)) return [];
  const events = agents.activeDetail?.events ?? [];
  const modelEv = [...events].reverse().find((e) => e.method === 'http/models');
  const p = modelEv?.payload as Record<string, unknown> | undefined;
  if (p && Array.isArray(p.models)) {
    const parsed = p.models
      .filter((m): m is Record<string, unknown> => Boolean(m && typeof m === 'object'))
      .map((m) => ({
        id: String(m.id ?? ''),
        name: String(m.name ?? m.id ?? ''),
      }))
      .filter((m) => m.id);
    if (parsed.length > 0) return parsed;
  }
  return HTTP_PROVIDER_CURATED_MODELS[active] ?? [];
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
  if (active === 'codex') {
    const defaultModel = codexModels.value.find((m) => m.isDefault);
    return [
      {
        id: 'codex:default',
        provider: 'codex',
        model: 'default',
        label: defaultModel ? `Codex · Default (${defaultModel.displayName})` : 'Codex · Default',
        group: 'Codex',
      },
      ...codexModels.value.map((m) => ({
        id: `codex:${m.id}`,
        provider: 'codex' as const,
        model: m.id,
        label: `Codex · ${m.displayName}`,
        group: 'Codex',
      })),
    ];
  }
  if (active === 'antigravity') {
    const autoLabel = workflowActiveOrchestrator.value
      ? `Antigravity · Auto (${workflowActiveOrchestrator.value.name})`
      : 'Antigravity · Auto';
    return [
      {
        id: 'antigravity:default',
        provider: 'antigravity',
        model: 'default',
        label: autoLabel,
        group: 'Antigravity',
      },
      ...acpAvailableModels.value.map((m) => ({
        id: `antigravity:${m.modelId}`,
        provider: 'antigravity' as const,
        model: m.modelId,
        label: m.name,
        group: 'Antigravity',
      })),
    ];
  }
  if (active && isHttpChatProvider(active)) {
    const group = providerShortLabel(active);
    return httpAvailableModels.value.map((m) => ({
      id: `${active}:${m.id}`,
      provider: active,
      model: m.id,
      label: `${group} · ${m.name}`,
      group,
    }));
  }
  return [];
});

/** Models Codex offers: the active session's list, else the last one seen. */
const cachedCodexModels = ref<CodexModel[]>(loadCodexModels());
const codexModels = computed<CodexModel[]>(() => {
  if (activeChatProvider.value?.provider !== 'codex') return cachedCodexModels.value;
  return codexModelsFromEvents(agents.activeDetail?.events ?? []) ?? cachedCodexModels.value;
});
// Compare by content: the list is re-parsed on every event poll.
watch(
  () => JSON.stringify(codexModels.value),
  () => {
    const models = codexModels.value;
    if (models.length > 0 && JSON.stringify(cachedCodexModels.value) !== JSON.stringify(models)) {
      saveCodexModels(models);
      cachedCodexModels.value = models;
    }
  },
);

/** Effort choices for the picked Codex model (empty = no effort selector). */
const codexEffortOptions = computed(() => codexEffortsFor(codexModels.value, agents.codexModel));

const currentAiOptionLabel = computed(() => {
  const active = activeChatProvider.value?.provider;
  if (active === 'codex') {
    const picked =
      agents.codexModel === 'default'
        ? codexModels.value.find((m) => m.isDefault)
        : codexModels.value.find((m) => m.id === agents.codexModel);
    if (agents.codexModel === 'default') {
      return picked ? `Codex · Default (${picked.displayName})` : 'Codex · Default';
    }
    return `Codex · ${picked?.displayName ?? agents.codexModel}`;
  }
  if (active === 'antigravity') {
    if (agents.antigravityModel === 'default') {
      return workflowActiveOrchestrator.value
        ? `Auto (${workflowActiveOrchestrator.value.name})`
        : 'Antigravity (ACP)';
    }
    const picked = acpAvailableModels.value.find((m) => m.modelId === agents.antigravityModel);
    return picked ? picked.name : 'Antigravity (ACP)';
  }
  if (active === 'claude-terminal') {
    if (agents.claudeModel !== 'default') return `Claude · ${agents.claudeModel}`;
    return claudeUsage.value?.model ? `Claude · ${claudeUsage.value.model}` : 'Claude · Default';
  }
  if (active && isHttpChatProvider(active)) {
    const selectedId = agents.httpModelsByProvider[active] ?? httpAvailableModels.value[0]?.id;
    const picked = httpAvailableModels.value.find((m) => m.id === selectedId);
    const label = providerShortLabel(active);
    return picked ? `${label} · ${picked.name}` : selectedId ? `${label} · ${selectedId}` : label;
  }
  return 'Select AI';
});

async function chooseAiOption(item: AiOptionItem): Promise<void> {
  if (item.provider !== activeChatProvider.value?.provider) {
    selectChatProvider(item.provider);
  }
  if (item.provider === 'claude-terminal') {
    agents.claudeModel = item.model;
  } else if (item.provider === 'codex') {
    agents.codexModel = item.model;
    // Keep the effort only if the new model supports it.
    if (!codexEffortsFor(codexModels.value, item.model).includes(agents.codexEffort)) {
      agents.codexEffort = 'default';
    }
  } else if (item.provider === 'antigravity') {
    agents.antigravityModel = item.model;
    const targetModel =
      item.model === 'default' ? workflowActiveOrchestrator.value?.modelId : item.model;
    if (targetModel && agents.activeSession && agents.activeSession.provider === 'antigravity') {
      await agents.setSessionModel(agents.activeSession.id, targetModel);
    }
  } else if (isHttpChatProvider(item.provider)) {
    agents.httpModelsByProvider = {
      ...agents.httpModelsByProvider,
      [item.provider]: item.model,
    };
    if (agents.activeSession && agents.activeSession.provider === item.provider) {
      await agents.setSessionModel(agents.activeSession.id, item.model);
    }
  }
}

function openTerminalInspector(): void {
  if (!props.compact) {
    showInspector.value = true;
    inspectorTab.value = 'terminal';
  } else {
    void workspace.updateSettings({ showTerminal: true });
  }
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

const codexUsageInfo = computed(() =>
  activeChatProvider.value?.provider === 'codex'
    ? codexUsage(eventsInCurrentContext(agents.activeDetail?.events ?? []))
    : null,
);

const httpUsageInfo = computed(() => {
  const active = activeChatProvider.value?.provider;
  if (!active || !isHttpChatProvider(active)) return null;
  const events = eventsInCurrentContext(agents.activeDetail?.events ?? []).filter(
    (e) => e.method === 'http/usage',
  );
  if (events.length === 0) return null;
  let model = '';
  let inputTokens = 0;
  let outputTokens = 0;
  let totalTokens = 0;
  for (const ev of events) {
    const p = (ev.payload ?? {}) as Record<string, unknown>;
    if (typeof p.model === 'string' && p.model) model = p.model;
    inputTokens += Number(p.inputTokens ?? 0);
    outputTokens += Number(p.outputTokens ?? 0);
    totalTokens += Number(p.totalTokens ?? 0);
  }
  return {
    model,
    inputTokens,
    outputTokens,
    totalTokens: totalTokens || inputTokens + outputTokens,
  };
});

const claudeUsage = computed(() => {
  const events = eventsInCurrentContext(agents.activeDetail?.events ?? []);
  const usageEvents = events.filter((e) => e.method === 'claude/usage');
  if (usageEvents.length === 0) return null;

  let model = '';
  let version = '';
  const { inputTokens, outputTokens, cacheReadTokens, cacheCreationTokens } = claudeContextTokens(
    usageEvents.map((e) => (e.payload ?? {}) as Record<string, unknown>),
  );
  let contextWindow = 0;
  let fiveHourPct: number | null = null;
  let sevenDayPct: number | null = null;
  let fiveHourResetsAt: number | null = null;
  let sevenDayResetsAt: number | null = null;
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
      const fiveAt = windows.five_hour?.resetsAt;
      const sevenAt = windows.seven_day?.resetsAt;
      if (typeof fiveAt === 'number') fiveHourResetsAt = fiveAt;
      if (typeof sevenAt === 'number') sevenDayResetsAt = sevenAt;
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
    fiveHourResetsAt,
    sevenDayResetsAt,
    numTurns,
    discoveredCommands,
  };
});

// Declared after claudeUsage: watch getters run during setup.
watch(
  () => [
    activeChatProvider.value?.provider,
    claudeLimitsProfileId.value,
    agents.activeSession?.id,
  ],
  reloadCachedClaudeLimits,
  { immediate: true },
);

// Remember the latest live limits so the next Claude chat can show them first.
watch(
  () => (claudeLiveLimits.value ? JSON.stringify(claudeLiveLimits.value.windows) : ''),
  (key) => {
    const live = claudeLiveLimits.value;
    if (!key || !live) return;
    saveLimits('claude-terminal', claudeLimitsProfileId.value, live);
  },
);

const DEFAULT_AGY_COMMANDS: SlashCommandOption[] = [
  { cmd: '/compact', label: 'Antigravity: Compact conversation', native: true },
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

const slashCommandPool = computed<SlashCommandOption[]>(() => {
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
  return Array.from(byCmd.values());
});

async function openFileInSplit(relativePath: string, line?: number): Promise<void> {
  if (!props.compact) {
    agents.splitEditor = true;
  }
  await workspace.openFile(relativePath);
  if (line && line > 0) {
    workspace.revealLine = line;
    workspace.revealSeq += 1;
  }
}

/**
 * Opens a file the agent mentioned or changed, resolved against the session's
 * own folder. HTML goes to the browser (no editor split); everything else
 * opens in the split editor (read-only when it lives in an agent worktree).
 */
async function openAgentFileInSplit(path: string, line?: number): Promise<void> {
  if (!props.compact && fileOpenKind(path) !== 'html') {
    agents.splitEditor = true;
  }
  await workspace.openAgentFile(
    agents.activeSession?.workdir ?? null,
    path,
    line && line > 0 ? line : undefined,
  );
}

const inspectorContextSummary = computed<{
  pct: number;
  usedLabel: string;
  windowLabel: string;
  hasWindow: boolean;
  metrics: Array<{ label: string; value: string }>;
  model: string;
} | null>(() => {
  const provider = activeChatProvider.value?.provider;
  if (provider === 'claude-terminal' && claudeUsage.value) {
    const u = claudeUsage.value;
    return {
      pct: u.contextPct,
      usedLabel: formatTokens(u.contextTokens),
      windowLabel: u.hasKnownWindow ? `${formatTokens(u.contextWindow)} tokens` : 'tokens',
      hasWindow: u.hasKnownWindow,
      model: u.model || currentAiOptionLabel.value,
      metrics: [
        { label: 'Input', value: formatTokens(u.inputTokens) },
        { label: 'Output', value: formatTokens(u.outputTokens) },
        { label: 'Cache read', value: formatTokens(u.cacheReadTokens) },
        { label: 'Cache write', value: formatTokens(u.cacheCreationTokens) },
      ],
    };
  }
  if (provider === 'codex' && codexUsageInfo.value) {
    const u = codexUsageInfo.value;
    return {
      pct: u.contextPct ?? 0,
      usedLabel: formatTokens(u.contextTokens),
      windowLabel: u.contextWindow ? `${formatTokens(u.contextWindow)} tokens` : 'tokens',
      hasWindow: u.contextWindow !== null,
      model: currentAiOptionLabel.value,
      metrics: [
        { label: 'Input', value: formatTokens(u.inputTokens) },
        { label: 'Output', value: formatTokens(u.outputTokens) },
        { label: 'Cache read', value: formatTokens(u.cachedInputTokens) },
        { label: 'Reasoning', value: formatTokens(u.reasoningTokens) },
      ],
    };
  }
  if (acpUsage.value) {
    const u = acpUsage.value;
    return {
      pct: u.contextPct,
      usedLabel: formatTokens(u.contextUsed),
      windowLabel: `${formatTokens(u.contextWindow)} tokens`,
      hasWindow: true,
      model: u.model,
      metrics: [
        { label: 'Input', value: formatTokens(u.inputTokens) },
        { label: 'Output', value: formatTokens(u.outputTokens) },
        { label: 'Cache read', value: formatTokens(u.cachedReadTokens) },
        { label: 'Thought', value: formatTokens(u.thoughtTokens) },
      ],
    };
  }
  if (provider && isHttpChatProvider(provider) && httpUsageInfo.value) {
    const u = httpUsageInfo.value;
    return {
      pct: 0,
      usedLabel: formatTokens(u.totalTokens),
      windowLabel: 'tokens',
      hasWindow: false,
      model: u.model || currentAiOptionLabel.value,
      metrics: [
        { label: 'Input', value: formatTokens(u.inputTokens) },
        { label: 'Output', value: formatTokens(u.outputTokens) },
      ],
    };
  }
  // Nothing reported yet: a chat that has not sent a prompt uses no context.
  if (provider) {
    return {
      pct: 0,
      usedLabel: '0',
      windowLabel: 'tokens',
      hasWindow: false,
      model: currentAiOptionLabel.value,
      metrics: [
        { label: 'Input', value: '0' },
        { label: 'Output', value: '0' },
      ],
    };
  }
  return null;
});

async function openChangeDiffInSplit(
  relativePath: string,
  staged: boolean,
  unstaged: boolean,
): Promise<void> {
  if (!props.compact) {
    agents.splitEditor = true;
  }
  await workspace.openAgentGitDiff(
    agents.activeSession?.workdir ?? null,
    relativePath,
    staged && !unstaged,
  );
}

const activeContextPct = computed<number | null>(() => {
  const provider = activeChatProvider.value?.provider;
  if (provider === 'claude-terminal' && claudeUsage.value?.hasKnownWindow) {
    return claudeUsage.value.contextPct;
  }
  if (
    provider === 'codex' &&
    codexUsageInfo.value?.contextPct !== null &&
    codexUsageInfo.value?.contextPct !== undefined
  ) {
    return codexUsageInfo.value.contextPct;
  }
  if (provider === 'antigravity' && acpUsage.value) {
    return acpUsage.value.contextPct;
  }
  return null;
});

const compactSuggestionPct = computed<number | null>(() => {
  if (!workflowConfig.value.enabled) return null;
  if (agents.loading || !agents.activeSession || !canSendPrompt.value) return null;
  const pct = activeContextPct.value;
  if (pct === null || pct < workflowConfig.value.compactSuggestPct) return null;
  return Math.round(pct);
});

function onTriggerCompactSuggestion(): void {
  const provider = activeChatProvider.value?.provider;
  if (provider === 'claude-terminal' || provider === 'antigravity') {
    void onSendPrompt('/compact');
    return;
  }
  startNewChatForActiveProvider();
}

const orchestrationSnapshot = computed(() => {
  const sid = agents.activeSessionId;
  const elapsedLabel = agents.loading
    ? telemetryElapsed.value
    : (sid && lastTurnElapsedBySession.value[sid]) || '00:00';
  const providerLabel = activeChatProvider.value
    ? providerShortLabel(activeChatProvider.value.provider)
    : (agents.activeSession?.provider ?? 'Agent');
  return computeOrchestrationSnapshot({
    items: chatTimeline.value,
    workflow: workflowConfig.value,
    providerLabel,
    isLoading: agents.loading,
    elapsedLabel,
    review: reviewState.value,
  });
});
const orchestrationActivityLabel = computed(() =>
  formatActivitySummary(orchestrationSnapshot.value.activity),
);
// --- Code review (user-triggered, read-only) ---
const reviewRun = computed(() => review.latestFor(agents.activeSessionId));
const reviewOpenFindings = computed(() => review.openFindings(reviewRun.value));
const reviewCurrentTreeId = computed(() => review.currentTreeIdFor(reviewRun.value));
const reviewState = computed(() =>
  reviewLifecycle({
    run: reviewRun.value,
    openCount: reviewOpenFindings.value.length,
    currentTreeId: reviewCurrentTreeId.value,
  }),
);
/** The open chat is the session whose changes the review covers. */
const reviewViewingSource = computed(() =>
  reviewRun.value
    ? reviewRun.value.sourceSessionId === agents.activeSessionId
    : !review.isReviewSession(agents.activeSessionId),
);
const reviewSourceOpen = computed(
  () => !reviewRun.value || agents.sessions.some((s) => s.id === reviewRun.value?.sourceSessionId),
);
const reviewDefaultDepth = computed<ReviewDepth>(() => reviewDepthForWorkflow(workflowConfig.value));
const viewingReviewSession = computed(() => review.isReviewSession(agents.activeSessionId));
const reviewKey = computed(() => reviewStrategyKey(workflowConfig.value));
const reviewerChoice = computed<ReviewerChoice>(
  () => review.reviewers[reviewKey.value] ?? { provider: 'same', model: 'default' },
);
const reviewerOptions = computed(() =>
  agents.providers
    .filter((p) => p.enabled)
    .map((p) => ({ id: p.provider, label: providerShortLabel(p.provider) })),
);
const resolvedReviewer = computed(() =>
  agents.activeSession
    ? resolveReviewer(review.reviewers, reviewKey.value, agents.activeSession.provider)
    : null,
);
const reviewerBilling = computed(
  () =>
    agents.providers.find((p) => p.provider === resolvedReviewer.value?.provider)?.billingMode ??
    'unknown',
);
const reviewerLabel = computed(() => {
  const r = resolvedReviewer.value;
  if (!r) return orchestrationSnapshot.value.orchestratorTitle;
  return `${providerShortLabel(r.provider)}${r.model ? ` · ${r.model}` : ''}`;
});
const reviewAutoFixEligible = computed(
  () =>
    isAutoFixEligible(agents.activeSession?.billingMode) && isAutoFixEligible(reviewerBilling.value),
);
const canStartReview = computed(
  () => !!agents.activeSession && !viewingReviewSession.value && !agents.loading,
);
const reviewBanner = computed(() => {
  const run = reviewRun.value;
  if (!run || run.status !== 'done' || !run.report || run.report.parseError) return null;
  if (run.sourceSessionId !== agents.activeSessionId) return null;
  const open = reviewOpenFindings.value;
  return open.length
    ? `Changes requested · ${formatSeveritySummary(open)}`
    : 'Approved by reviewer';
});

async function onStartReview(scope: ReviewDiffScope, depth: ReviewDepth): Promise<void> {
  const session = agents.activeSession;
  if (!session || viewingReviewSession.value) return;
  const items = chatTimeline.value;
  const run = await review.startReview({
    sourceSessionId: session.id,
    strategyKey: reviewKey.value,
    depth,
    scope,
    requirements: originalRequirements(items),
    validationSummary: validationSummary(items),
    sourceTitle: agents.getSessionTitle(session.id) ?? providerShortLabel(session.provider),
  });
  if (run) inspectorTab.value = 'review';
}

function onOpenReviewUrl(url: string): void {
  openGithubUrl(url).catch(() => undefined);
}

function onOpenReviewFile(file: string, line: number | null): void {
  workspace.setMode('editor');
  // Findings are relative to the reviewed session's folder (may be a worktree).
  void workspace.openAgentFile(reviewRun.value?.workdir ?? null, file, line ?? undefined);
}

function onFixReviewFindings(): void {
  const run = reviewRun.value;
  if (run) void review.fixFindings(run.reviewSessionId);
}

// Opening a reviewer session (e.g. one started from Ops) shows its Review tab.
// Keyed on the pair: the run is registered just after its session opens.
watch(
  () => [agents.activeSessionId, review.isReviewSession(agents.activeSessionId)] as const,
  ([, isReview], prev) => {
    if (isReview && !(prev && prev[1])) inspectorTab.value = 'review';
  },
  { immediate: true },
);

// Collect the reviewer's report once its turn has finished.
watch(
  [() => agents.activeSessionId, () => agents.loading, () => chatTimeline.value],
  ([sid, loading, items]) => {
    if (!sid || loading) return;
    const run = review.latestFor(sid);
    if (!run || run.reviewSessionId !== sid || run.status !== 'running') return;
    if (!items.some((it) => it.kind === 'user')) return;
    const failure = agents.sessions.find((s) => s.id === sid)?.lastError ?? null;
    void review.completeReview(sid, lastTurnAssistantText(items), failure);
  },
);

// Re-read the change-set fingerprint so a review shows as outdated once the
// files change: when Review or Orchestration is shown, a review finishes, or
// a turn ends (the agent may have edited files).
function refreshReviewTreeId(force = true): void {
  const run = reviewRun.value;
  const visible = inspectorTab.value === 'review' || inspectorTab.value === 'orchestration';
  if (!visible || agents.loading || run?.status !== 'done') return;
  void review.refreshTreeId(run, { force });
}
const refreshReviewTreeIdOnFocus = (): void => refreshReviewTreeId(false);
watch(
  [
    () => inspectorTab.value,
    () => reviewRun.value?.reviewSessionId,
    () => reviewRun.value?.status,
    () => agents.loading,
    () => workspace.saveCount,
  ],
  () => refreshReviewTreeId(),
  { immediate: true },
);
// Files may also change outside nostd (another editor, a terminal); throttled.
onMounted(() => window.addEventListener('focus', refreshReviewTreeIdOnFocus));
onBeforeUnmount(() => window.removeEventListener('focus', refreshReviewTreeIdOnFocus));

const orchestrationRunning = computed(
  () => agents.loading && orchestrationSnapshot.value.activity.running > 0,
);
</script>

<template>
  <div class="agent-dashboard">
    <header v-if="props.compact" class="dash-header">
      <div class="title-block">
        <ProviderIcon
          v-if="agents.activeSession?.provider ?? activeChatProvider?.provider"
          :provider="(agents.activeSession?.provider ?? activeChatProvider?.provider)!"
          :size="16"
          class="title-provider-icon"
        />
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
        <AgentProviderPicker />

        <button
          type="button"
          class="btn"
          title="Minimize right AI panel"
          @click="emit('close')"
        >
          ×
        </button>
      </div>
    </header>

    <div
      v-if="
        tabSessions.length > 0 ||
        (!props.compact && (workspace.openTabs.length > 0 || !showInspector))
      "
      class="chat-sessions-bar"
    >
      <div class="chat-sessions-pills">
        <div
          v-for="tab in tabSessions"
          :key="tab.session.id"
          class="chat-pill"
          :class="{ active: agents.activeSessionId === tab.session.id, transient: !tab.pinned }"
        >
          <span
            class="agent-status-dot"
            :class="`is-${tab.status.kind}`"
            role="img"
            :aria-label="tab.status.label"
            :title="`${tab.status.label} · ${tab.status.detail}`"
          />
          <button
            type="button"
            class="chat-pill-open"
            :title="tab.pinned ? undefined : 'Not pinned: pin from the sidebar or here to keep this tab'"
            @click="
              agents.preferredProvider = tab.session.provider;
              agents.openSession(tab.session.id);
            "
          >
            {{ sessionTabLabel(tab.session.id, tab.session.provider, tab.index) }}
          </button>
          <button
            v-if="!tab.pinned"
            type="button"
            class="chat-pill-close"
            title="Pin as tab"
            aria-label="Pin as tab"
            @click.stop="agents.togglePinSession(tab.session.id)"
          >
            <svg viewBox="0 0 16 16" width="10" height="10" aria-hidden="true">
              <path
                d="M6 2.5h4l-.5 4 2 2v1H4.5v-1l2-2zM8 9.5v4"
                fill="none"
                stroke="currentColor"
                stroke-width="1.4"
                stroke-linejoin="round"
                stroke-linecap="round"
              />
            </svg>
          </button>
          <button
            v-else
            type="button"
            class="chat-pill-close"
            title="Unpin tab"
            aria-label="Unpin tab"
            @click.stop="agents.togglePinSession(tab.session.id)"
          >
            ×
          </button>
        </div>
        <button
          v-if="tabSessions.length > 0"
          type="button"
          class="chat-pill-new"
          :class="{ active: !agents.activeSessionId }"
          @click="startNewChatForActiveProvider"
        >
          + New {{ activeChatProvider ? providerShortLabel(activeChatProvider.provider) : 'Chat' }}
        </button>
      </div>

      <div v-if="!props.compact" class="session-bar-actions">
        <div
          v-if="workspace.openTabs.length > 0"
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
          v-if="!agents.splitEditor && !showInspector"
          type="button"
          class="btn icon-action-btn"
          title="Open Session inspector"
          aria-label="Open Session inspector"
          @click="showInspector = true"
        >
          <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
            <rect
              x="1.75"
              y="2.5"
              width="12.5"
              height="11"
              rx="1.75"
              fill="none"
              stroke="currentColor"
              stroke-width="1.4"
            />
            <path d="M10.25 2.5v11" stroke="currentColor" stroke-width="1.4" />
          </svg>
        </button>
      </div>
    </div>

    <div class="dash-body">
      <div class="chat-pane">
        <div class="center-column">
          <div
            v-if="agents.activeSession?.state === 'auth-required'"
            class="banner warn-banner"
          >
            {{
              isHttpChatProvider(agents.activeSession.provider)
                ? 'Provider authentication failed. Check your API key in Settings -> AI Providers and start a new session.'
                : 'Provider authentication required. Sign in with the official CLI and start a new session.'
            }}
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
                  @click="onSendPrompt(item.prompt ?? item.cmd)"
                >
                  {{ item.label }}
                </button>
              </div>
              <label
                v-if="workspace.repoIsGit(agents.newSessionRepoId)"
                class="welcome-worktree-toggle"
              >
                <input
                  type="checkbox"
                  :checked="agents.isolateNewSessions"
                  @change="agents.setIsolateNewSessions(($event.target as HTMLInputElement).checked)"
                />
                <span>Start new session in an isolated Git worktree</span>
              </label>
              <p v-else class="welcome-git-note" data-testid="welcome-non-git-note">
                Not a Git repository: the session runs directly in this folder (no worktree,
                review or commit).
              </p>
            </div>

            <div
              v-if="virtualWindow.topSpacerPx > 0"
              class="virtual-spacer"
              :style="{ height: `${virtualWindow.topSpacerPx}px` }"
              aria-hidden="true"
            />

            <div
              v-for="(block, vIdx) in visibleTimelineBlocks"
              :key="block.id"
              :ref="(el) => bindTimelineBlockEl(block.id, el)"
              v-memo="[
                block.id,
                sessionRoot ?? '',
                agents.loading && virtualWindow.startIndex + vIdx === timelineBlocks.length - 1,
                block.kind === 'tools'
                  ? `${Boolean(openToolGroups[block.id])}:${block.isLive ? telemetryElapsed : ''}:${block.items.length}:${block.items.map((s) => `${s.kind}:${s.title ?? ''}:${s.status ?? ''}:${s.text?.length ?? 0}:${Boolean(openRawEvents[s.id])}`).join(',')}`
                  : block.kind === 'changes'
                    ? `${block.summary.entries.length}:${block.summary.totalAdded}:${block.summary.totalRemoved}:${block.summary.entries.map((e) => `${e.key}:${e.editCount}:${e.status ?? ''}:${Boolean(openDiffKeys[e.key])}:${e.operations.map((o) => Boolean(openRawEvents[o.stepId])).join(';')}`).join(',')}`
                    : `${block.item.text.length}:${block.item.status ?? ''}:${block.item.noticeTone ?? ''}:${answeredQuestionIds.has(block.item.id)}:${Boolean(openRawEvents[block.item.id])}:${canSendPrompt}`,
              ]"
              class="timeline-block"
            >
              <div
                v-if="block.kind === 'tools'"
                class="exec-timeline-card"
                :class="`is-${block.summary.status}`"
              >
                <div class="exec-head">
                  <div class="exec-head-left">
                    <span
                      v-if="block.summary.status === 'run'"
                      class="exec-status-spinner"
                      aria-hidden="true"
                    >
                      <svg viewBox="0 0 16 16" width="14" height="14">
                        <path
                          d="M8 1.5v2.3M8 12.2v2.3M1.5 8h2.3M12.2 8h2.3M3.4 3.4l1.6 1.6M11 11l1.6 1.6M12.6 3.4L11 5M5 11l-1.6 1.6"
                          fill="none"
                          stroke="currentColor"
                          stroke-width="1.6"
                          stroke-linecap="round"
                        />
                      </svg>
                    </span>
                    <span
                      v-else-if="block.summary.status === 'fail'"
                      class="exec-status-circle fail"
                      aria-hidden="true"
                    >
                      <svg viewBox="0 0 16 16" width="12" height="12">
                        <path
                          d="M4.5 4.5l7 7M11.5 4.5l-7 7"
                          stroke="currentColor"
                          stroke-width="1.8"
                          stroke-linecap="round"
                        />
                      </svg>
                    </span>
                    <span
                      v-else
                      class="exec-status-circle ok"
                      aria-hidden="true"
                    >
                      <svg viewBox="0 0 16 16" width="12" height="12">
                        <path
                          d="M3.75 8.25l2.75 2.75 5.75-6"
                          fill="none"
                          stroke="currentColor"
                          stroke-width="1.8"
                          stroke-linecap="round"
                          stroke-linejoin="round"
                        />
                      </svg>
                    </span>
                    <span class="exec-headline" :class="block.summary.status">
                      {{ block.summary.headline }}
                    </span>
                  </div>
                  <span class="exec-elapsed mono">
                    {{
                      block.isLive
                        ? telemetryElapsed
                        : `${block.items.length} ${block.items.length === 1 ? 'step' : 'steps'}`
                    }}
                  </span>
                </div>

                <div v-if="block.summary.metricsLabel" class="exec-metrics">
                  {{ block.summary.metricsLabel }}
                </div>

                <div v-if="block.summary.phases.length > 0" class="exec-phases">
                  <div
                    v-for="(phase, pIdx) in block.summary.phases"
                    :key="phase.id"
                    class="exec-phase-row"
                  >
                    <div class="exec-phase-rail" aria-hidden="true">
                      <span
                        v-if="phase.status === 'run'"
                        class="exec-phase-spinner"
                      >
                        <svg viewBox="0 0 16 16" width="13" height="13">
                          <path
                            d="M8 1.5v2.3M8 12.2v2.3M1.5 8h2.3M12.2 8h2.3M3.4 3.4l1.6 1.6M11 11l1.6 1.6M12.6 3.4L11 5M5 11l-1.6 1.6"
                            fill="none"
                            stroke="currentColor"
                            stroke-width="1.6"
                            stroke-linecap="round"
                          />
                        </svg>
                      </span>
                      <span
                        v-else-if="phase.status === 'fail'"
                        class="exec-phase-circle fail"
                      >
                        <svg viewBox="0 0 16 16" width="11" height="11">
                          <path
                            d="M4.5 4.5l7 7M11.5 4.5l-7 7"
                            stroke="currentColor"
                            stroke-width="1.8"
                            stroke-linecap="round"
                          />
                        </svg>
                      </span>
                      <span v-else class="exec-phase-circle ok">
                        <svg viewBox="0 0 16 16" width="11" height="11">
                          <path
                            d="M3.75 8.25l2.75 2.75 5.75-6"
                            fill="none"
                            stroke="currentColor"
                            stroke-width="1.8"
                            stroke-linecap="round"
                            stroke-linejoin="round"
                          />
                        </svg>
                      </span>
                      <span
                        v-if="pIdx < block.summary.phases.length - 1"
                        class="exec-phase-line"
                      />
                    </div>
                    <div class="exec-phase-body">
                      <div class="exec-phase-label">{{ phase.label }}</div>
                      <div v-if="phase.detail" class="exec-phase-detail mono">{{ phase.detail }}</div>
                    </div>
                  </div>
                </div>

                <button
                  type="button"
                  class="exec-details-btn"
                  :aria-expanded="Boolean(openToolGroups[block.id])"
                  @click="toggleToolGroup(block.id)"
                >
                  <span>
                    {{
                      openToolGroups[block.id]
                        ? 'Hide execution details'
                        : 'View execution details'
                    }}
                  </span>
                  <svg
                    class="exec-details-chev"
                    :class="{ open: Boolean(openToolGroups[block.id]) }"
                    viewBox="0 0 16 16"
                    width="12"
                    height="12"
                    aria-hidden="true"
                  >
                    <path
                      d="M4 6l4 4 4-4"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.6"
                      stroke-linecap="round"
                      stroke-linejoin="round"
                    />
                  </svg>
                </button>

                <div v-if="openToolGroups[block.id]" class="exec-details-body">
                  <template v-for="step in block.items" :key="step.id">
                    <div v-if="step.kind === 'thought'" class="exec-thought-item">
                      <span class="exec-thought-badge">Thought process</span>
                      <div class="thought-text">{{ step.text }}</div>
                    </div>
                    <details v-else class="tool-step">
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
                  </template>
                </div>
              </div>
              <div v-else-if="block.kind === 'changes'" class="changes-card">
                <div class="changes-head">
                  <div class="changes-head-left">
                    <span class="changes-title">Changes</span>
                    <span class="changes-files-count">
                      {{ block.summary.fileCount }} {{ block.summary.fileCount === 1 ? 'file' : 'files' }}
                    </span>
                  </div>
                  <span class="changes-totals">
                    <span class="diff-stat-add">+{{ block.summary.totalAdded }}</span>
                    <span class="diff-stat-del">−{{ block.summary.totalRemoved }}</span>
                  </span>
                </div>
                <div class="changes-list">
                  <div
                    v-for="entry in block.summary.entries"
                    :key="entry.key"
                    class="changes-row-wrap"
                  >
                    <div class="changes-row-bar">
                      <button
                        type="button"
                        class="changes-row"
                        :aria-expanded="Boolean(openDiffKeys[entry.key])"
                        @click="toggleDiffEntry(entry.key)"
                      >
                        <span
                          class="tool-chevron changes-chevron"
                          :class="{ open: Boolean(openDiffKeys[entry.key]) }"
                          aria-hidden="true"
                        >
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
                        <span class="changes-code-icon" aria-hidden="true">&lt;/&gt;</span>
                        <span class="changes-file-stack" :title="entry.displayPath">
                          <span class="changes-file-name">
                            <span>{{ entry.fileName }}</span>
                            <span v-if="entry.editCount > 1" class="changes-edit-count">
                              {{ entry.editCount }} edits
                            </span>
                          </span>
                          <span v-if="entry.dirPath" class="changes-file-dir">
                            {{ entry.dirPath }}
                          </span>
                        </span>
                        <span class="changes-row-stats">
                          <span class="diff-stat-add">+{{ entry.added }}</span>
                          <span class="diff-stat-del">−{{ entry.removed }}</span>
                        </span>
                      </button>
                      <button
                        type="button"
                        class="changes-open-btn"
                        :title="
                          fileOpenKind(entry.openPath) === 'html'
                            ? `Open ${entry.openPath} in the browser`
                            : `Open ${entry.openPath} in Split Editor`
                        "
                        @click="openAgentFileInSplit(entry.openPath)"
                      >
                        Open
                      </button>
                    </div>
                    <div v-if="openDiffKeys[entry.key]" class="changes-diff-body">
                      <div
                        v-for="(op, opIdx) in entry.operations"
                        :key="op.key"
                        class="changes-op-block"
                      >
                        <div v-if="entry.operations.length > 1" class="changes-op-label">
                          Edit {{ opIdx + 1 }} of {{ entry.operations.length }}
                          <span class="changes-op-stats">
                            <span class="diff-stat-add">+{{ op.added }}</span>
                            <span class="diff-stat-del">−{{ op.removed }}</span>
                          </span>
                        </div>
                        <ToolDiffView
                          :diff="op.diff"
                          :status="op.status"
                          @open="openAgentFileInSplit"
                        />
                        <details class="diff-raw" @toggle="onToggleRawEvent(op.stepId, $event)">
                          <summary class="mono-muted">Raw event</summary>
                          <pre v-if="openRawEvents[op.stepId]" class="event-pre">{{ JSON.stringify(op.raw, null, 2) }}</pre>
                        </details>
                      </div>
                    </div>
                  </div>
                </div>
                <div class="changes-footer">
                  <button
                    type="button"
                    class="changes-footer-link"
                    @click="toggleAllDiffEntries(block.summary.entries)"
                  >
                    {{
                      block.summary.entries.every((e) => Boolean(openDiffKeys[e.key]))
                        ? 'Collapse diffs'
                        : 'View consolidated diff'
                    }}
                  </button>
                  <button
                    type="button"
                    class="changes-footer-review"
                    @click="reviewChangesCard(block.summary.entries)"
                  >
                    Review changes
                  </button>
                </div>
              </div>
              <template v-else>
              <template v-for="item in [block.item]" :key="item.id">
              <div v-if="item.kind === 'user'" class="user-bubble">
                <div v-if="item.textFiles?.length" class="bubble-images">
                  <button
                    v-for="(file, idx) in item.textFiles"
                    :key="`t${idx}`"
                    type="button"
                    class="bubble-att-btn"
                    :title="`View ${file.name}`"
                    @click="viewingTextFile = file"
                  >
                    <span class="bubble-file">FILE · {{ file.name }}</span>
                  </button>
                </div>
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
                <div v-if="item.text" class="bubble-text">{{ item.text }}</div>
              </div>

              <div
                v-else-if="item.kind === 'notice'"
                class="context-notice"
                :class="item.noticeTone ?? 'warn'"
                role="note"
              >
                <span class="context-notice-line" />
                <span class="context-notice-text">
                  <svg
                    v-if="item.noticeTone === 'compact'"
                    class="context-notice-icon"
                    viewBox="0 0 16 16"
                    width="12"
                    height="12"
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
                  <span>{{ item.text }}</span>
                </span>
                <span class="context-notice-line" />
              </div>

              <div v-else-if="item.kind === 'assistant'" class="assistant-msg">
                <!-- eslint-disable-next-line vue/no-v-html -->
                <div
                  class="assistant-text md-chat"
                  @click="onAssistantMarkdownClick"
                  v-html="
                    cachedMarkdownHtml(
                      item.text,
                      agents.loading && virtualWindow.startIndex + vIdx === timelineBlocks.length - 1,
                    )
                  "
                />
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


              </template>
              </template>
            </div>

            <div
              v-if="virtualWindow.bottomSpacerPx > 0"
              class="virtual-spacer"
              :style="{ height: `${virtualWindow.bottomSpacerPx}px` }"
              aria-hidden="true"
            />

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

            <div
              v-if="agents.loading && sessionPermissions.length === 0 && !hideDuplicateTelemetryCard"
              class="telemetry-card"
              role="status"
              aria-live="polite"
            >
              <div class="telemetry-head">
                <span class="telemetry-spinner" aria-hidden="true" />
                <span class="telemetry-headline">{{ turnTelemetry.headline }}</span>
                <span class="telemetry-elapsed mono" :aria-label="`Elapsed ${telemetryElapsed}`">
                  {{ telemetryElapsed }}
                </span>
              </div>
              <div v-if="telemetryStats.length > 0" class="telemetry-stats">
                <span v-for="stat in telemetryStats" :key="stat">{{ stat }}</span>
              </div>
              <button
                v-if="turnTelemetry.currentStep || turnTelemetry.recentSteps.length > 0"
                type="button"
                class="telemetry-step"
                :aria-expanded="telemetryExpanded"
                @click="telemetryExpanded = !telemetryExpanded"
              >
                <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
                  <rect
                    x="2"
                    y="2.5"
                    width="12"
                    height="11"
                    rx="2"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.3"
                  />
                  <path
                    d="M5 6.25L7 8l-2 1.75M8.5 10h2.5"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.3"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
                <span class="telemetry-step-text">
                  {{ turnTelemetry.currentStep ?? `${turnTelemetry.recentSteps.length} steps this turn` }}
                </span>
                <svg
                  class="telemetry-chevron"
                  :class="{ open: telemetryExpanded }"
                  viewBox="0 0 16 16"
                  width="12"
                  height="12"
                  aria-hidden="true"
                >
                  <path
                    d="M6 3.5L10.5 8L6 12.5"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.5"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
              </button>
              <ol v-if="telemetryExpanded" class="telemetry-steps">
                <li
                  v-for="step in turnTelemetry.recentSteps"
                  :key="step.id"
                  :class="`is-${step.status}`"
                >
                  <span class="telemetry-step-status" aria-hidden="true" />
                  <span class="telemetry-step-title">{{ step.title }}</span>
                </li>
              </ol>
            </div>
          </div>

          <button
            v-if="reviewBanner"
            type="button"
            class="review-banner"
            :class="{ ok: !reviewOpenFindings.length }"
            @click="inspectorTab = 'review'; showInspector = true"
          >
            <span class="review-banner-label">Code review</span>
            <span>{{ reviewBanner }}</span>
            <span class="review-banner-view">View</span>
          </button>

          <AgentComposer
            ref="composerRef"
            :can-send-prompt="canSendPrompt"
            :show-jump-to-bottom="!stickToBottom && chatTimeline.length > 0"
            :queued-prompts="sessionQueuedPrompts"
            :active-tab="workspace.activeTab"
            :active-chat-provider="activeChatProvider"
            :current-approval-mode="currentApprovalMode"
            :ai-option-items="aiOptionItems"
            :current-ai-option-label="currentAiOptionLabel"
            :codex-effort-options="codexEffortOptions"
            :compact-suggestion-pct="compactSuggestionPct"
            :slash-command-pool="slashCommandPool"
            :session-state="agents.activeSession?.state ?? null"
            :has-pending-approval="sessionPermissions.length > 0"
            :status-label="loadingStatusLabel === 'Thinking' ? 'Agent running' : loadingStatusLabel"
            :elapsed-label="agents.loading ? telemetryElapsed : null"
            :session-env="sessionEnv?.sessionId === agents.activeSessionId ? sessionEnv : null"
            @send="onSendPrompt"
            @jump-to-bottom="scrollToBottom(true)"
            @open-file="openFileInSplit"
            @view-attachment="viewingAttachment = $event"
            @view-text-file="viewingTextFile = $event"
            @approval-mode-change="onApprovalModeChange"
            @choose-ai="chooseAiOption"
            @open-terminal="openTerminalInspector"
            @interrupt="onInterruptActiveSession"
            @compact-session="onTriggerCompactSuggestion"
          />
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
        <div class="insp-header">
          <span class="insp-header-title">Session inspector</span>
          <button
            type="button"
            class="insp-collapse-btn"
            title="Collapse inspector"
            aria-label="Collapse inspector"
            @click="showInspector = false"
          >
            <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
              <rect
                x="1.75"
                y="2.5"
                width="12.5"
                height="11"
                rx="1.75"
                fill="none"
                stroke="currentColor"
                stroke-width="1.35"
              />
              <path
                d="M10.25 2.5v11M5.5 6.25L7.5 8l-2 1.75"
                fill="none"
                stroke="currentColor"
                stroke-width="1.35"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          </button>
        </div>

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
            :aria-selected="inspectorTab === 'orchestration'"
            class="insp-tab"
            :class="{ active: inspectorTab === 'orchestration' }"
            :aria-label="orchestrationRunning ? 'Orchestration, running' : 'Orchestration'"
            @click="inspectorTab = 'orchestration'"
          >
            <span class="insp-tab-long">Orchestration</span>
            <span class="insp-tab-short" aria-hidden="true">Workflow</span>
            <span
              v-if="orchestrationRunning"
              class="insp-tab-dot"
              aria-label="Orchestration running"
            />
          </button>
          <button
            type="button"
            role="tab"
            :aria-selected="inspectorTab === 'review'"
            class="insp-tab"
            :class="{ active: inspectorTab === 'review' }"
            @click="inspectorTab = 'review'"
          >
            Review
            <span v-if="reviewRun?.status === 'running'" class="insp-tab-dot" aria-label="Review running" />
            <span v-else-if="reviewOpenFindings.length" class="insp-tab-count">{{ reviewOpenFindings.length }}</span>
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

        <div
          v-if="inspectorTab !== 'orchestration' && orchestrationSnapshot.activity.active"
          class="insp-orch-strip"
        >
          <button
            type="button"
            class="insp-orch-strip-btn"
            title="Show orchestration"
            @click="inspectorTab = 'orchestration'"
          >
            <svg viewBox="0 0 24 24" width="12" height="12" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
              <circle cx="12" cy="5.5" r="2.2" /><circle cx="5.5" cy="17.5" r="2" /><circle cx="18.5" cy="17.5" r="2" />
              <path d="M12 7.7v3.8M5.5 11.5h13M5.5 11.5v4M18.5 11.5v4" />
            </svg>
            <span data-testid="orch-activity-summary">{{ orchestrationActivityLabel }}</span>
          </button>
        </div>

        <div v-show="inspectorTab === 'context'" class="insp-scroll">
          <AgentOrchestrationView
            v-if="orchestrationPinned"
            :snapshot="orchestrationSnapshot"
            @expand="orchestrationCanvasOpen = true"
          />
          <section class="insp-section">
            <div class="insp-title">CONTEXT WINDOW</div>
            <div v-if="!inspectorContextSummary" class="insp-empty">
              Send a prompt to measure context window &amp; token usage.
            </div>
            <template v-else>
              <div class="ctx-hero-row">
                <span
                  class="ctx-hero-pct"
                  :class="usageTone(inspectorContextSummary.pct)"
                >
                  {{ inspectorContextSummary.pct }}%
                </span>
                <span class="ctx-hero-tokens">
                  {{ inspectorContextSummary.usedLabel }}
                  <template v-if="inspectorContextSummary.hasWindow">
                    / {{ inspectorContextSummary.windowLabel }}
                  </template>
                </span>
              </div>
              <div v-if="inspectorContextSummary.hasWindow" class="usage-bar-wrap ctx-bar-wrap">
                <div
                  class="usage-bar-fill"
                  :class="usageTone(inspectorContextSummary.pct)"
                  :style="{ width: `${Math.min(100, inspectorContextSummary.pct)}%` }"
                />
              </div>
              <div class="ctx-metrics-grid">
                <div
                  v-for="m in inspectorContextSummary.metrics"
                  :key="m.label"
                  class="ctx-metric-cell"
                >
                  <span class="ctx-metric-label">{{ m.label }}</span>
                  <span class="ctx-metric-val">{{ m.value }}</span>
                </div>
              </div>
              <template v-if="subscriptionMeters.length > 0">
                <div v-for="meter in subscriptionMeters" :key="meter.key" class="usage-meter">
                  <div class="usage-meter-head">
                    <span class="insp-key">{{ meter.label }}</span>
                    <span class="usage-pct mono" :class="`tone-${meter.tone}`">{{ meter.pct }}%</span>
                  </div>
                  <div
                    class="usage-bar-wrap"
                    role="meter"
                    :aria-label="`${meter.label} usage`"
                    aria-valuemin="0"
                    aria-valuemax="100"
                    :aria-valuenow="meter.pct"
                  >
                    <div
                      class="usage-bar-fill"
                      :class="meter.tone"
                      :style="{ width: `${Math.min(100, meter.pct)}%` }"
                    />
                  </div>
                  <div v-if="meter.reset || meter.asOf" class="usage-reset">
                    {{ [meter.reset, meter.asOf].filter(Boolean).join(' · ') }}
                  </div>
                </div>
              </template>
            </template>
          </section>

          <section class="insp-section insp-divider-top">
            <div class="insp-title">ENVIRONMENT</div>
            <div class="insp-row">
              <span class="insp-key">Provider</span>
              <span class="insp-val">
                {{
                  activeChatProvider
                    ? providerShortLabel(activeChatProvider.provider)
                    : (agents.activeSession?.provider ?? 'None')
                }}
              </span>
            </div>
            <div class="insp-row">
              <span class="insp-key">Model</span>
              <span class="insp-val" :title="inspectorContextSummary?.model ?? currentAiOptionLabel">
                {{ inspectorContextSummary?.model ?? currentAiOptionLabel }}
              </span>
            </div>
          </section>

          <section class="insp-section insp-divider-top session-env" aria-label="Session environment">
            <div class="insp-title-row">
              <span class="insp-section-heading session-env-heading">
                <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
                  <circle cx="4.5" cy="3.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
                  <circle cx="4.5" cy="12.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
                  <circle cx="11.5" cy="5.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
                  <path
                    d="M4.5 5.1v5.8M11.5 7.1c0 2.4-3 2.6-6.2 4.2"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.3"
                    stroke-linecap="round"
                  />
                </svg>
                Session environment
              </span>
            </div>
            <div v-if="sessionRepo" class="insp-row" data-testid="session-env-repo">
              <span class="insp-key">Repository</span>
              <span class="insp-val" :title="sessionRepo.path">{{ sessionRepo.name }}</span>
            </div>
            <div v-else-if="workspace.workspace" class="insp-row">
              <span class="insp-key">Workspace</span>
              <span class="insp-val" :title="workspace.workspace.canonicalPath">
                {{ workspace.workspace.name }}
              </span>
            </div>
            <template v-if="sessionEnv">
              <div v-if="sessionEnv.isRepo" class="insp-row">
                <span class="insp-key">Branch</span>
                <span class="insp-val mono" :title="sessionEnv.branch ?? 'detached'">
                  {{ sessionEnv.branch ?? 'detached' }}
                </span>
              </div>
              <div class="insp-row">
                <span class="insp-key">Isolation</span>
                <span class="insp-val" :title="sessionEnv.workdir">
                  {{ sessionEnv.isolated ? `Git worktree (${sessionWorkdirLabel})` : 'Shared working tree' }}
                </span>
              </div>
              <div class="insp-row">
                <span class="insp-key">Session edits</span>
                <span class="insp-val">
                  {{ sessionEditedFilesCount }} {{ sessionEditedFilesCount === 1 ? 'file' : 'files' }}
                </span>
              </div>
              <div v-if="sessionEnv.isRepo" class="insp-row">
                <span class="insp-key">{{ sessionEnv.isolated ? 'Worktree status' : 'Working tree' }}</span>
                <span class="insp-val">
                  {{ sessionEnv.changedFiles }} uncommitted{{ sessionEnv.isolated ? '' : ' in repo' }}
                </span>
              </div>
            </template>
            <div v-else-if="!agents.activeSessionId && workspace.gitSummary?.isRepo" class="insp-row">
              <span class="insp-key">Branch</span>
              <span class="insp-val mono">{{ workspace.gitSummary.branch ?? 'detached' }}</span>
            </div>
            <div class="insp-row">
              <span class="insp-key">Host</span>
              <span class="insp-val">Local machine</span>
            </div>
            <div v-if="sessionRepo?.elsewhere" class="session-env-note muted" data-testid="session-env-elsewhere">
              This chat was started in {{ sessionRepo.name }}. To work in {{ workspace.workspace?.name }}, start a new
              session.
            </div>
            <div v-if="sessionEnv?.isolated" class="session-env-note ok">
              <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
                <path
                  d="M8 1.75l5 2v4c0 3-2.2 5.3-5 6.5-2.8-1.2-5-3.5-5-6.5v-4z"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.3"
                  stroke-linejoin="round"
                />
                <path
                  d="M5.75 8l1.6 1.6 2.9-3.1"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.3"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
              Isolated from main working tree
            </div>
            <div
              v-else-if="sessionEnv?.isRepo && sessionEditedFilesCount === 0 && sessionEnv.changedFiles > 0"
              class="session-env-note muted"
            >
              0 files edited in this session · {{ sessionEnv.changedFiles }} uncommitted changes already in shared repo
            </div>
            <div
              v-else-if="sessionEnv?.isRepo && concurrentSharedSessions > 1"
              class="session-env-note warn"
            >
              {{ concurrentSharedSessions }} sessions share this working tree; their changes mix.
            </div>
          </section>

          <ContextPackageSection
            :workspace-id="workspace.activeGroup?.id ?? null"
            :repo-id="contextRepo?.workspaceId ?? null"
            :repo-name="contextRepo?.name ?? null"
            :strategy="contextStrategy"
            :last-prompt="contextLastPrompt"
            @open-evidence="openContextEvidence"
            @attach="attachContextPackage"
          />
          <p v-if="memoryNotice" class="insp-empty" role="status" data-testid="memory-notice">{{ memoryNotice }}</p>
          <MemorySection v-if="workspace.activeGroup" ref="memorySectionRef" class="insp-divider-top" />

          <section class="insp-section insp-divider-top">
            <div class="insp-title-row">
              <span class="insp-section-heading">Attached context</span>
              <button
                type="button"
                class="insp-add-btn"
                title="Browse workspace files in Explorer"
                aria-label="Browse workspace files"
                @click="openExplorerToAttachContext"
              >
                +
              </button>
            </div>
            <div v-if="workspace.openTabs.length === 0" class="insp-empty">
              No files attached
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

          <details class="insp-section insp-divider-top insp-working-tree">
            <summary class="insp-wt-summary">
              <span class="insp-section-heading">
                {{ sessionEnv?.isolated ? 'Worktree changes' : 'Repo working tree' }}
              </span>
              <span
                class="insp-wt-count"
                :class="{ dirty: (sessionGitSummary?.entries.length ?? 0) > 0 }"
              >
                {{
                  (sessionGitSummary?.entries.length ?? 0) > 0
                    ? `${sessionGitSummary?.entries.length} ${sessionGitSummary?.entries.length === 1 ? 'change' : 'changes'}`
                    : 'Clean'
                }}
                <svg class="insp-wt-chev" viewBox="0 0 16 16" width="11" height="11" aria-hidden="true">
                  <path
                    d="M6 3.5L10.5 8 6 12.5"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.6"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
              </span>
            </summary>
            <div class="insp-wt-body">
              <div class="insp-wt-toolbar">
                <span class="insp-empty">
                  {{
                    sessionGitSummary?.entries.length
                      ? 'Click a file to inspect diff'
                      : 'Working tree clean.'
                  }}
                </span>
                <button
                  type="button"
                  class="mini-refresh"
                  :disabled="!workspace.workspace || workspace.gitLoading"
                  title="Refresh git changes"
                  @click="refreshSessionChanges()"
                >
                  ↻
                </button>
              </div>
              <button
                v-for="entry in sessionGitSummary?.entries ?? []"
                :key="entry.relativePath"
                type="button"
                class="insp-link"
                :title="`Inspect diff for ${entry.relativePath}`"
                @click="openChangeDiffInSplit(entry.relativePath, entry.staged, entry.unstaged)"
              >
                <span class="git-code">{{ entry.indexStatus }}{{ entry.worktreeStatus }}</span>
                <span class="insp-link-name mono">{{ entry.relativePath }}</span>
              </button>
            </div>
          </details>

          <details v-if="agents.activeSession" class="insp-section insp-divider-top insp-diag">
            <summary class="insp-title insp-summary">Diagnostics &amp; Attachments</summary>
            <div class="insp-diag-body">
              <AgentDiagnosticsBox />
            </div>
          </details>
        </div>

        <div v-show="inspectorTab === 'orchestration'" class="insp-scroll">
          <AgentOrchestrationView
            :snapshot="orchestrationSnapshot"
            @expand="orchestrationCanvasOpen = true"
          />
          <label class="orch-pin-toggle">
            <input v-model="orchestrationPinned" type="checkbox" />
            Pin summary to Context
          </label>
        </div>

        <div v-show="inspectorTab === 'review'" class="insp-scroll">
          <CodeReviewPanel
            :run="reviewRun"
            :previous-run="review.previousRound(reviewRun)"
            :current-tree-id="reviewCurrentTreeId"
            :viewing-source="reviewViewingSource"
            :source-open="reviewSourceOpen"
            :git-available="sessionEnv?.sessionId === agents.activeSessionId ? sessionEnv.isRepo : workspace.repoIsGit()"
            :default-depth="reviewDefaultDepth"
            :strategy-label="orchestrationSnapshot.strategyLabel"
            :provider-label="reviewerLabel"
            :reviewer-choice="reviewerChoice"
            :reviewer-options="reviewerOptions"
            :reviewer-billing-note="BILLING_NOTES[reviewerBilling]"
            :can-start="canStartReview"
            :starting="review.starting"
            :error="review.error"
            :reviewer-busy="agents.loading && viewingReviewSession"
            :auto-fix-eligible="reviewAutoFixEligible"
            @set-reviewer="(c) => review.setReviewer(reviewKey, c)"
            :auto-fix-enabled="review.autoFixApi"
            :auto-fix-rounds="review.autoFixRounds"
            :max-auto-fix-rounds="review.maxAutoFixRounds"
            :loop-active="review.isLoopActive(reviewRun)"
            :approval-blocker="review.approvalBlocker(reviewRun)"
            :default-commit-message="review.defaultCommitMessage(reviewRun)"
            :committing="review.committing"
            :default-pull-base="github.repoSummary?.defaultBranch ?? 'main'"
            :default-pull-body="review.defaultPullBody(reviewRun)"
            :publishing="review.publishing"
            @publish="(o) => reviewRun && review.publishApproved(reviewRun.reviewSessionId, o)"
            @open-url="onOpenReviewUrl"
            @approve="(msg) => reviewRun && review.approveAndCommit(reviewRun.reviewSessionId, msg)"
            @set-auto-fix="review.setAutoFix"
            @stop-loop="review.stopLoop"
            @start="onStartReview"
            @open-session="agents.openSession"
            @open-file="onOpenReviewFile"
            @dismiss="(ids, reason) => reviewRun && review.dismiss(reviewRun.reviewSessionId, ids, reason)"
            @resolve="(id) => reviewRun && review.resolveFinding(reviewRun.reviewSessionId, id)"
            @remember="rememberFinding"
            @cancel="review.cancelReview"
            @fix="onFixReviewFindings"
          />
        </div>

        <div v-show="inspectorTab === 'terminal'" class="insp-term-pane">
          <div v-if="!workspace.workspace" class="insp-term-empty">
            Open a project folder to launch a terminal in that directory.
          </div>
          <TerminalPanel
            v-else
            :workspace-path="workspace.workspace.canonicalPath"
            :workdir="agents.activeSession?.workdir ?? null"
            :session-workdirs="agents.sessions.map((s) => s.workdir)"
            :visible="inspectorTab === 'terminal'"
            :theme="resolveTerminalTheme(workspace.settings.terminalTheme, workspace.settings.theme)"
            :font-size="workspace.settings.terminalFontSize"
            embedded
          />
        </div>
      </aside>

      <Teleport to="body">
        <div
          v-if="orchestrationCanvasOpen"
          class="orch-canvas-backdrop"
          @click.self="orchestrationCanvasOpen = false"
        >
          <div class="orch-canvas" role="dialog" aria-modal="true" aria-label="Orchestration canvas">
            <button
              type="button"
              class="orch-canvas-close"
              aria-label="Close orchestration canvas"
              title="Close (Esc)"
              @click="orchestrationCanvasOpen = false"
            >
              <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
                <path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
              </svg>
            </button>
            <AgentOrchestrationView :snapshot="orchestrationSnapshot" expanded />
          </div>
        </div>
      </Teleport>
    </div>
    <AttachmentViewer
      :attachment="viewingAttachment"
      :text-file="viewingTextFile"
      @close="
        viewingAttachment = null;
        viewingTextFile = null;
      "
    />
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
  gap: 12px;
  min-height: 40px;
  padding: 6px 16px;
  box-sizing: border-box;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.dash-header-switcher {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  padding-left: 12px;
  border-left: 1px solid var(--border-subtle);
}

.chat-sessions-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 6px 14px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  overflow: visible;
  flex-shrink: 0;
}

.chat-sessions-pills {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  overflow-x: auto;
}

.session-bar-actions {
  display: inline-flex;
  align-items: center;
  gap: 8px;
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

.chat-pill.transient .chat-pill-open {
  font-style: italic;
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

.title-provider-icon {
  flex: none;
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
  margin-left: auto;
}

.provider-picker-wrap {
  position: relative;
  flex-shrink: 0;
}

.provider-trigger {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 27px;
  padding: 0 9px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  white-space: nowrap;
  max-width: 190px;
}

.provider-trigger:hover {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.provider-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent);
  flex-shrink: 0;
}

.provider-trigger-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.provider-count {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 0 5px;
  border-radius: 999px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  color: var(--text-muted);
  flex-shrink: 0;
}

.provider-caret {
  display: block;
  color: var(--text-secondary);
  flex-shrink: 0;
  transition: transform 120ms ease, color 120ms ease;
}

.provider-trigger:hover .provider-caret,
.provider-caret.open {
  color: var(--text-primary);
}

.provider-caret.open {
  transform: rotate(180deg);
}

.provider-menu {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  width: min(260px, 80vw);
  padding: 6px;
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-elevated);
  box-shadow: 0 12px 28px rgba(0, 0, 0, 0.45);
  z-index: 30;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.provider-search {
  width: 100%;
  box-sizing: border-box;
  padding: 5px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 12px;
  outline: none;
}

.provider-search::placeholder {
  color: var(--text-muted);
  opacity: 1;
}

.provider-search:focus {
  border-color: var(--accent);
}

.provider-list {
  max-height: 220px;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.provider-option {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  width: 100%;
  padding: 6px 8px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.provider-option:hover,
.provider-option.active {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.provider-option-main {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.provider-option-name {
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.provider-option-sub {
  font-size: 10.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.provider-option-meta {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  flex-shrink: 0;
}

.provider-tag {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  color: var(--text-muted);
}

.provider-empty {
  padding: 10px 8px;
  text-align: center;
  font-size: 11.5px;
  color: var(--text-muted);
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
  max-width: 900px;
  margin: 0 auto;
  display: flex;
  flex-direction: column;
  padding-bottom: 12px;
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

.virtual-spacer {
  flex: 0 0 auto;
  width: 100%;
  pointer-events: none;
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

.welcome-git-note {
  margin: 0;
  color: var(--text-secondary);
  font-size: 12px;
}

.welcome-worktree-toggle {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  margin-top: 8px;
  padding: 5px 10px;
  border-radius: 7px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  font-size: 11.5px;
  color: var(--text-secondary);
  cursor: pointer;
}

.welcome-worktree-toggle:hover {
  border-color: var(--border-strong);
  color: var(--text-primary);
}

.welcome-worktree-toggle input {
  margin: 0;
  accent-color: var(--accent);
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
  font-size: 14px;
  line-height: 1.6;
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

.context-notice.compact .context-notice-text,
.context-notice.stopped .context-notice-text {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 3px 10px;
  border-radius: 999px;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  font-size: 11px;
}

.context-notice-icon {
  color: var(--ok);
  flex-shrink: 0;
}

.assistant-msg {
  align-self: stretch;
  padding: 4px 2px;
}

.assistant-text {
  font-size: 14px;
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

.md-chat :deep(.md-ext-link) {
  color: var(--accent);
  text-decoration: underline;
  text-underline-offset: 2px;
  overflow-wrap: anywhere;
  cursor: pointer;
}

.md-chat :deep(.md-ext-link:hover) {
  text-decoration-thickness: 2px;
}

.md-chat :deep(.md-file-link) {
  display: inline-flex;
  align-items: center;
  padding: 0 5px;
  margin: 0 1px;
  border-radius: 4px;
  border: 1px solid color-mix(in srgb, var(--accent) 26%, var(--border-subtle));
  background: color-mix(in srgb, var(--accent) 9%, var(--bg-surface));
  color: var(--accent);
  font-family: var(--font-mono);
  font-size: 12.5px;
  line-height: 1.45;
  cursor: pointer;
  vertical-align: baseline;
}

.md-chat :deep(.md-file-link:hover) {
  background: color-mix(in srgb, var(--accent) 18%, var(--bg-surface));
  border-color: color-mix(in srgb, var(--accent) 50%, var(--border-strong));
}

.icon-action-btn {
  width: 28px;
  height: 28px;
  padding: 0;
  display: grid;
  place-items: center;
}

.icon-action-btn.active {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.session-menu-wrap {
  position: relative;
}

.session-overflow-menu {
  position: absolute;
  top: calc(100% + 6px);
  right: 0;
  z-index: 60;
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
  width: 170px;
  height: 26px;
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
  padding: 0 4px;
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

.md-chat :deep(.mermaid-diagram) {
  display: flex;
  justify-content: center;
  padding: 12px;
  overflow-x: auto;
}

.md-chat :deep(.mermaid-diagram svg) {
  max-width: 100%;
  height: auto;
}

.md-chat :deep(.mermaid-rendered:not(.mermaid-show-source) pre),
.md-chat :deep(.mermaid-show-source .mermaid-diagram) {
  display: none;
}

.md-chat :deep(.mermaid-toggle) {
  margin-left: auto;
  margin-right: 6px;
  padding: 1px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11px;
  cursor: pointer;
}

.md-chat :deep(.mermaid-error) {
  padding: 6px 10px;
  color: var(--status-failed, #e5484d);
  font-size: 12px;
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

.md-chat :deep(.code-copy-btn) {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 20px;
  margin-right: -6px;
  padding: 0 6px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--text-muted);
  font-family: var(--font-sans);
  font-size: 10.5px;
  text-transform: none;
  letter-spacing: 0;
  cursor: pointer;
  transition: background-color 120ms ease, color 120ms ease;
}

.md-chat :deep(.code-copy-btn:hover) {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.md-chat :deep(.code-copy-btn.copied) {
  color: var(--accent);
}

.md-chat :deep(.code-copy-btn.failed) {
  color: var(--warn);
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

.exec-timeline-card {
  flex: 0 0 auto;
  display: flex;
  flex-direction: column;
  min-width: 0;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
  overflow: hidden;
}

.exec-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 10px 14px 4px;
}

.exec-head-left {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.exec-status-spinner {
  flex: none;
  display: grid;
  place-items: center;
  color: var(--accent);
  animation: tool-spin 1.4s linear infinite;
}

.exec-status-circle {
  flex: none;
  display: grid;
  place-items: center;
  width: 15px;
  height: 15px;
  border-radius: 50%;
}

.exec-status-circle.ok {
  color: var(--ok);
  background: color-mix(in srgb, var(--ok) 15%, transparent);
}

.exec-status-circle.fail {
  color: var(--danger);
  background: color-mix(in srgb, var(--danger) 15%, transparent);
}

.exec-headline {
  font-size: 13px;
  font-weight: 500;
  color: var(--text-primary);
}

.exec-headline.run {
  color: var(--accent);
}

.exec-headline.fail {
  color: var(--status-failed);
}

.exec-elapsed {
  flex: none;
  font-size: 11.5px;
  color: var(--text-secondary);
  font-variant-numeric: tabular-nums;
}

.exec-metrics {
  padding: 0 14px 10px;
  font-size: 12px;
  color: var(--text-muted);
}

.exec-phases {
  display: flex;
  flex-direction: column;
  padding: 10px 14px 8px;
  border-top: 1px solid var(--border-subtle);
}

.exec-phase-row {
  display: flex;
  align-items: stretch;
  gap: 10px;
  min-width: 0;
}

.exec-phase-rail {
  flex: none;
  width: 18px;
  display: flex;
  flex-direction: column;
  align-items: center;
}

.exec-phase-spinner {
  flex: none;
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  margin-top: 1px;
  color: var(--accent);
  animation: tool-spin 1.4s linear infinite;
}

.exec-phase-circle {
  flex: none;
  display: grid;
  place-items: center;
  width: 16px;
  height: 16px;
  margin-top: 1px;
  border-radius: 50%;
  border: 1px solid transparent;
}

.exec-phase-circle.ok {
  color: var(--ok);
  border-color: color-mix(in srgb, var(--ok) 45%, transparent);
  background: color-mix(in srgb, var(--ok) 10%, transparent);
}

.exec-phase-circle.fail {
  color: var(--danger);
  border-color: color-mix(in srgb, var(--danger) 45%, transparent);
  background: color-mix(in srgb, var(--danger) 10%, transparent);
}

.exec-phase-line {
  flex: 1;
  width: 1.5px;
  min-height: 14px;
  margin: 3px 0;
  background: var(--border-strong);
  border-radius: 1px;
}

.exec-phase-body {
  flex: 1;
  min-width: 0;
  padding-bottom: 10px;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.exec-phase-row:last-child .exec-phase-body {
  padding-bottom: 2px;
}

.exec-phase-label {
  font-size: 12.5px;
  font-weight: 500;
  color: var(--text-primary);
  line-height: 1.35;
}

.exec-phase-detail {
  font-size: 11.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.exec-details-btn {
  display: flex;
  align-items: center;
  justify-content: space-between;
  width: 100%;
  padding: 9px 14px;
  border: none;
  border-top: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
  text-align: left;
  transition: background-color 120ms ease, color 120ms ease;
}

.exec-details-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.exec-details-chev {
  flex: none;
  color: var(--text-muted);
  transition: transform 140ms ease;
}

.exec-details-chev.open {
  transform: rotate(180deg);
}

.exec-details-body {
  flex: 0 0 auto;
  display: flex;
  flex-direction: column;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
}

.exec-thought-item {
  padding: 8px 12px;
  border-left: 2px solid var(--border-strong);
  margin: 6px 10px;
  background: var(--bg-surface);
  border-radius: 0 6px 6px 0;
}

.exec-thought-badge {
  display: inline-block;
  font-size: 10.5px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-secondary);
}

@media (prefers-reduced-motion: reduce) {
  .exec-status-spinner,
  .exec-phase-spinner {
    animation: none;
  }
}

.changes-card {
  flex: 0 0 auto;
  display: flex;
  flex-direction: column;
  min-width: 0;
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
  background: var(--bg-surface);
  overflow: hidden;
}

.changes-head {
  flex: 0 0 auto;
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 10px 12px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 12px;
}

.changes-head-left {
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.changes-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.changes-files-count {
  font-size: 11.5px;
  color: var(--text-muted);
}

.changes-totals {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 600;
}

.changes-list {
  display: flex;
  flex-direction: column;
}

.changes-row-wrap {
  flex: 0 0 auto;
  min-width: 0;
}

.changes-row-wrap + .changes-row-wrap {
  border-top: 1px solid var(--border-subtle);
}

.changes-row-bar {
  display: flex;
  align-items: center;
  gap: 6px;
  padding-right: 10px;
}

.changes-row-bar:hover {
  background: var(--bg-hover);
}

.changes-row {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 9px 12px;
  border: none;
  background: transparent;
  color: var(--text-primary);
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
}

.changes-chevron {
  margin: 0;
}

.changes-chevron.open {
  transform: rotate(90deg);
}

.changes-code-icon {
  flex: none;
  font-family: var(--font-mono);
  font-size: 11px;
  color: color-mix(in srgb, var(--accent) 65%, var(--text-muted));
}

.changes-file-stack {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.changes-file-name {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  font-size: 12.5px;
  font-weight: 500;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.changes-edit-count {
  font-size: 10.5px;
  font-weight: 500;
  padding: 0 5px;
  border-radius: 4px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  color: var(--text-muted);
}

.changes-file-dir {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.changes-row-stats {
  flex: none;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-family: var(--font-mono);
  font-size: 11px;
}

.diff-stat-add {
  color: var(--ok);
}

.diff-stat-del {
  color: var(--danger);
}

.changes-open-btn {
  flex: none;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  padding: 3px 7px;
  font-size: 11.5px;
  cursor: pointer;
}

.changes-open-btn:hover {
  background: var(--bg-elevated);
  color: var(--text-primary);
}

.changes-diff-body {
  display: flex;
  flex-direction: column;
  gap: 10px;
  padding: 8px 12px 12px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
}

.changes-op-block {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.changes-op-label {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
  font-weight: 500;
  color: var(--text-muted);
}

.changes-op-stats {
  display: inline-flex;
  gap: 6px;
  font-family: var(--font-mono);
}

.changes-footer {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 12px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.changes-footer-link {
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: 11.5px;
  padding: 0;
  cursor: pointer;
}

.changes-footer-link:hover {
  color: var(--text-primary);
}

.changes-footer-review {
  border: none;
  background: transparent;
  color: var(--accent);
  font-size: 11.5px;
  font-weight: 600;
  padding: 0;
  cursor: pointer;
}

.changes-footer-review:hover {
  text-decoration: underline;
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

.tool-status.pending {
  border: 1.5px solid var(--border-strong);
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

.telemetry-card {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 10px 12px;
  border-radius: 10px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  font-size: 12px;
}

.telemetry-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.telemetry-spinner {
  width: 11px;
  height: 11px;
  border-radius: 50%;
  border: 1.5px solid var(--accent-muted);
  border-top-color: var(--status-running);
  animation: tool-spin 0.9s linear infinite;
}

.telemetry-headline {
  flex: 1;
  min-width: 0;
  color: var(--status-running);
  font-weight: 500;
}

.telemetry-elapsed {
  color: var(--text-secondary);
  font-variant-numeric: tabular-nums;
}

.telemetry-stats {
  display: flex;
  flex-wrap: wrap;
  gap: 4px 12px;
  color: var(--text-secondary);
}

.telemetry-step {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 4px 6px;
  margin: 0 -6px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  text-align: left;
  cursor: pointer;
}

.telemetry-step:hover {
  background: var(--bg-hover);
}

.telemetry-step > svg:first-child {
  flex: none;
  color: var(--text-muted);
}

.telemetry-step-text {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.telemetry-chevron {
  flex: none;
  color: var(--text-muted);
  transition: transform 0.15s ease;
}

.telemetry-chevron.open {
  transform: rotate(90deg);
}

.telemetry-steps {
  margin: 0;
  padding: 0 0 0 4px;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 3px;
  color: var(--text-secondary);
}

.telemetry-steps li {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.telemetry-step-title {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.telemetry-step-status {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--status-completed);
}

.telemetry-steps li.is-running .telemetry-step-status {
  background: var(--status-running);
}

.telemetry-steps li.is-failed .telemetry-step-status {
  background: var(--status-failed);
}

@media (prefers-reduced-motion: reduce) {
  .telemetry-spinner {
    animation: none;
  }
}

@media (prefers-reduced-motion: reduce) {
  .tool-status.run {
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


.inspector-rail {
  width: 320px;
  min-width: 260px;
  flex-shrink: 0;
  container: inspector / inline-size;
  border-left: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow: hidden;
}

.insp-header {
  height: 36px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 10px 0 14px;
  border-bottom: 1px solid var(--border-subtle);
  flex-shrink: 0;
}

.insp-header-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.insp-collapse-btn {
  width: 24px;
  height: 24px;
  display: grid;
  place-items: center;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.insp-collapse-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.insp-divider-top {
  padding-top: 16px;
  border-top: 1px solid var(--border-subtle);
}

.ctx-hero-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.ctx-hero-pct {
  font-size: 24px;
  font-weight: 700;
  line-height: 1.1;
  letter-spacing: -0.02em;
  color: var(--accent);
}

.ctx-hero-pct.warn {
  color: var(--warn);
}

.ctx-hero-pct.danger {
  color: var(--danger);
}

.ctx-hero-tokens {
  font-size: 11.5px;
  color: var(--text-secondary);
}

.ctx-bar-wrap {
  height: 5px;
  margin-top: 2px;
}

.ctx-metrics-grid {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 10px 14px;
  margin-top: 6px;
}

.ctx-metric-cell {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.ctx-metric-label {
  font-size: 11px;
  color: var(--text-muted);
}

.ctx-metric-val {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.insp-section-heading {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.insp-add-btn {
  width: 22px;
  height: 22px;
  display: grid;
  place-items: center;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  font-size: 15px;
  line-height: 1;
  cursor: pointer;
}

.insp-add-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.insp-working-tree {
  gap: 0;
}

.insp-wt-summary {
  display: flex;
  align-items: center;
  justify-content: space-between;
  list-style: none;
  cursor: pointer;
  padding: 2px 0;
}

.insp-wt-summary::-webkit-details-marker {
  display: none;
}

.insp-wt-count {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 11.5px;
  color: var(--text-muted);
}

.insp-wt-count.dirty {
  color: var(--warn);
}

.insp-wt-chev {
  transition: transform 0.15s ease;
}

.insp-working-tree[open] .insp-wt-chev {
  transform: rotate(90deg);
}

.insp-wt-body {
  display: flex;
  flex-direction: column;
  gap: 4px;
  margin-top: 8px;
}

.insp-wt-toolbar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 2px;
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
  justify-content: space-between;
  gap: 10px;
  padding: 0 12px;
  border-bottom: 1px solid var(--border-subtle);
  flex-shrink: 0;
  overflow-x: auto;
  scrollbar-width: none;
}

.insp-tab-short {
  display: none;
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

.insp-tab {
  position: relative;
  white-space: nowrap;
}

.insp-tab-dot {
  position: absolute;
  top: 6px;
  right: -7px;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--status-running);
}

.insp-tab-count {
  margin-left: 4px;
  font-size: 10.5px;
  color: var(--status-awaiting);
  font-variant-numeric: tabular-nums;
}

/* Narrow inspector (down to its 260px minimum): keep all four tabs visible. */
@container inspector (max-width: 300px) {
  .insp-tabs {
    gap: 4px;
    padding: 0 10px;
  }

  .insp-tab {
    padding-left: 0;
    padding-right: 0;
    font-size: 11px;
  }

  .insp-tab-long {
    display: none;
  }

  .insp-tab-short {
    display: inline;
  }
}

.review-banner {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0 0 8px;
  padding: 6px 10px;
  border-radius: 8px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  font-size: 11.5px;
  color: var(--status-awaiting);
  cursor: pointer;
  text-align: left;
}

.review-banner.ok {
  color: var(--status-completed);
}

.review-banner-label {
  font-weight: 600;
  color: var(--text-primary);
}

.review-banner-view {
  margin-left: auto;
  color: var(--text-muted);
}

.insp-orch-strip {
  padding: 6px 14px;
  border-bottom: 1px solid var(--border-subtle);
  flex-shrink: 0;
}

.insp-orch-strip-btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 2px 0;
  border: none;
  background: transparent;
  font-size: 11px;
  color: var(--text-secondary);
  cursor: pointer;
}

.insp-orch-strip-btn svg {
  color: var(--accent);
}

.insp-orch-strip-btn:hover {
  color: var(--text-primary);
}

.orch-pin-toggle {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--text-secondary);
  cursor: pointer;
}

.orch-canvas-backdrop {
  position: fixed;
  inset: 0;
  z-index: 1000;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 40px;
  background: rgba(0, 0, 0, 0.55);
}

.orch-canvas {
  position: relative;
  width: min(880px, 100%);
  max-height: 100%;
  overflow: auto;
  padding: 24px 28px;
  border-radius: 14px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.orch-canvas-close {
  position: absolute;
  top: 14px;
  right: 14px;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 26px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.orch-canvas-close:hover {
  background: var(--bg-elevated);
  color: var(--text-primary);
}

.orch-canvas :deep(.orch-head) {
  padding-right: 34px;
}

.insp-scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 16px;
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
  border: 1px solid var(--danger-surface-border);
  background: var(--danger-surface);
  color: var(--on-danger-surface);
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
  background: var(--status-awaiting);
}

.usage-bar-fill.danger {
  background: var(--status-failed);
}

.session-env-heading {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.session-env-heading svg {
  color: var(--status-running);
}

.session-env-note {
  display: flex;
  align-items: center;
  gap: 6px;
  margin-top: 4px;
  font-size: 11px;
}

.session-env-note.ok {
  color: var(--status-completed);
}

.session-env-note.warn {
  color: var(--status-awaiting);
}

.session-env-note.muted {
  color: var(--text-muted);
  line-height: 1.4;
}

.orch-inspector-note {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.5;
  color: var(--text-muted);
}

.orch-inspector-note strong {
  color: var(--text-secondary);
}

.usage-meter-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.usage-pct {
  font-size: 14px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--status-running);
  transition: color 160ms ease;
}

.usage-pct.tone-warn {
  color: var(--status-awaiting);
}

.usage-pct.tone-danger {
  color: var(--status-failed);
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
