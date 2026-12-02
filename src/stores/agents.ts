import { computed, reactive, ref, shallowRef } from 'vue';
import { defineStore } from 'pinia';
import type { UnlistenFn } from '@tauri-apps/api/event';
import { DEFAULT_STREAM_BATCH_MS, StreamBatcher } from '../utils/streamBatcher';
import { isBusyState } from '../utils/sessionStatus';
import { isHttpChatProvider } from '../features/agents/providerInstall';
import { useWorkspaceStore } from './workspace';
import { splitAttachedFiles } from '../utils/attachments';
import {
  agentBuildDiagnosticPrompt,
  agentCloseSession,
  agentContinueOnProfile,
  agentCreateProfile,
  agentDeleteConversation,
  agentDeleteProfile,
  agentListConversations,
  agentResumeConversation,
  agentSaveConversation,
  agentExtractProposedFixes,
  agentGetSession,
  agentListProfiles,
  agentListProviders,
  agentCancelPrompt,
  agentRespondPermission,
  agentSanitizeAttachment,
  agentSendPrompt,
  agentSetApprovalMode,
  agentSetRemoteShared,
  agentSetModel,
  agentStartAcpSession,
  formatIpcError,
  onAgentPermissionRequest,
  onAgentStateChanged,
  onRemotePermissionAnswered,
  onRemotePrompt,
} from '../ipc/client';
import type {
  AgentAccountProfile,
  AgentConversationSummary,
  AgentApprovalMode,
  AgentProviderId,
  AgentSessionDetail,
  AgentSessionSummary,
  DiagnosticAttachment,
  PromptAttachment,
  DiagnosticSourceKind,
  PendingPermissionItem,
  PermissionDecision,
  ProposedFixPlan,
  ProviderDescriptor,
  RemotePermissionAnsweredEvent,
  RemotePromptEvent,
} from '../ipc/types';

export interface ProviderTerminalLaunchRequest {
  provider: AgentProviderId;
  profileId?: string | null;
  title: string;
  seq: number;
}

const ACTIVE_PROFILE_STORAGE_KEY = 'nostd:activeAgentProfiles:v1';
const SESSION_TITLES_STORAGE_KEY = 'nostd:sessionTitles:v1';
const PINNED_SESSIONS_STORAGE_KEY = 'nostd:pinnedSessions:v1';
const ISOLATE_SESSIONS_STORAGE_KEY = 'nostd:isolateAgentSessions:v1';

function loadStoredIsolatePref(): boolean {
  try {
    return localStorage.getItem(ISOLATE_SESSIONS_STORAGE_KEY) === '1';
  } catch {
    return false;
  }
}

function loadStoredPinnedSessions(): string[] {
  try {
    const raw = localStorage.getItem(PINNED_SESSIONS_STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw) as unknown;
    if (Array.isArray(parsed)) {
      return parsed.filter((v): v is string => typeof v === 'string' && v.length > 0);
    }
  } catch {
    // Non-fatal in headless tests
  }
  return [];
}

function saveStoredPinnedSessions(ids: string[]): void {
  try {
    localStorage.setItem(PINNED_SESSIONS_STORAGE_KEY, JSON.stringify(ids));
  } catch {
    // Non-fatal in headless tests
  }
}

function loadStoredSessionTitles(): Record<string, string> {
  try {
    const raw = localStorage.getItem(SESSION_TITLES_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (parsed && typeof parsed === 'object') {
      const out: Record<string, string> = {};
      for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
        if (typeof v === 'string' && v.trim()) out[k] = v.trim();
      }
      return out;
    }
  } catch {
    // Non-fatal in headless tests
  }
  return {};
}

function saveStoredSessionTitles(map: Record<string, string>): void {
  try {
    localStorage.setItem(SESSION_TITLES_STORAGE_KEY, JSON.stringify(map));
  } catch {
    // Non-fatal in headless tests
  }
}

function loadStoredActiveProfiles(): Partial<Record<AgentProviderId, string>> {
  try {
    const raw = localStorage.getItem(ACTIVE_PROFILE_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (parsed && typeof parsed === 'object') {
      return parsed as Partial<Record<AgentProviderId, string>>;
    }
  } catch {
    // Non-fatal in headless tests
  }
  return {};
}

function saveStoredActiveProfiles(map: Partial<Record<AgentProviderId, string>>): void {
  try {
    localStorage.setItem(ACTIVE_PROFILE_STORAGE_KEY, JSON.stringify(map));
  } catch {
    // Non-fatal in headless tests
  }
}

export interface ChatUserPrompt {
  id: string;
  sessionId: string;
  text: string;
  attachments: PromptAttachment[];
  afterSequence: number;
}

/** Restores saved prompts, dropping anything malformed. */
function parseSavedPrompts(raw: unknown, sessionId: string): ChatUserPrompt[] {
  if (!Array.isArray(raw)) return [];
  return raw.flatMap((p): ChatUserPrompt[] => {
    if (!p || typeof p !== 'object') return [];
    const r = p as Record<string, unknown>;
    if (typeof r.id !== 'string' || typeof r.text !== 'string') return [];
    return [
      {
        id: r.id,
        sessionId,
        text: r.text,
        attachments: Array.isArray(r.attachments) ? (r.attachments as PromptAttachment[]) : [],
        afterSequence: typeof r.afterSequence === 'number' ? r.afterSequence : 0,
      },
    ];
  });
}

export interface QueuedPrompt {
  id: string;
  sessionId: string;
  text: string;
  attachments: PromptAttachment[];
}

export const useAgentsStore = defineStore('agents', () => {
  const providers = ref<ProviderDescriptor[]>([]);
  const sessions = ref<AgentSessionSummary[]>([]);
  const activeSessionId = ref<string | null>(null);
  const activeDetail = shallowRef<AgentSessionDetail | null>(null);
  const pendingPermissions = ref<PendingPermissionItem[]>([]);
  const pendingProviderTerminal = ref<ProviderTerminalLaunchRequest | null>(null);

  const showDashboard = ref(false);
  const splitEditor = ref(false);
  /** A session is being started or resumed. */
  const starting = ref(false);
  /** Sessions with a turn in flight (one entry per session). */
  const turnSessionIds = ref<string[]>([]);
  function isTurnRunning(sessionId: string | null | undefined): boolean {
    return !!sessionId && turnSessionIds.value.includes(sessionId);
  }
  /**
   * True while a session starts, or while the open session has a turn in
   * flight. Per session: another session's turn never shows as running here.
   */
  const loading = computed(() => starting.value || isTurnRunning(activeSessionId.value));
  const error = ref<string | null>(null);
  /** Non-error note about the last session start (e.g. worktree skipped). */
  const notice = ref<string | null>(null);
  const attachments = ref<DiagnosticAttachment[]>([]);
  const lastFixPlan = ref<ProposedFixPlan | null>(null);
  const userPrompts = ref<ChatUserPrompt[]>([]);
  const queuedPrompts = ref<QueuedPrompt[]>([]);
  /** Sessions whose running reply the user asked to stop. */
  const stoppingSessionIds = ref<string[]>([]);
  const claudeModel = ref<string>('default');
  const claudeEffort = ref<string>('default');
  const antigravityModel = ref<string>('default');
  /** Codex model id ('default' = Codex's own default) and reasoning effort. */
  const codexModel = ref<string>('default');
  const codexEffort = ref<string>('default');
  /** Selected model id per HTTP/Ollama provider. */
  const httpModelsByProvider = ref<Partial<Record<AgentProviderId, string>>>({});
  /** Model pinned to one session (e.g. a reviewer), overriding the global pick. */
  const sessionModelOverrides = ref<Record<string, string>>({});
  const preferredProvider = ref<AgentProviderId>('claude-terminal');
  const approvalMode = ref<AgentApprovalMode>('ask');
  const profilesByProvider = ref<Partial<Record<AgentProviderId, AgentAccountProfile[]>>>({});
  const activeProfileByProvider = ref<Partial<Record<AgentProviderId, string>>>(
    loadStoredActiveProfiles(),
  );
  /** Conversations saved for resume in the current workspace (newest first). */
  const savedConversations = ref<AgentConversationSummary[]>([]);
  /** Custom user-assigned titles per session id. */
  const sessionTitles = ref<Record<string, string>>(loadStoredSessionTitles());
  /** Subscription profile each live session was started with (null = default). */
  const sessionProfiles = reactive(new Map<string, string | null>());
  /** Sessions shown as tabs above the conversation (sidebar lists all sessions). */
  const pinnedSessionIds = ref<string[]>(loadStoredPinnedSessions());
  /** Sessions whose turn finished while the user wasn't viewing them. */
  const finishedUnseenIds = ref<string[]>([]);
  /** When the in-flight prompt for a session started (ms epoch). */
  const promptStartedAt = ref<Record<string, number>>({});
  /** Start new sessions in their own git worktree + branch. */
  const isolateNewSessions = ref<boolean>(loadStoredIsolatePref());
  /**
   * Workspace repository new sessions run in (W5). Null means the repository
   * the editor is focused on.
   */
  const newSessionRepoId = ref<string | null>(null);

  function setNewSessionRepoId(id: string | null): void {
    newSessionRepoId.value = id;
  }

  function setIsolateNewSessions(value: boolean): void {
    isolateNewSessions.value = value;
    try {
      localStorage.setItem(ISOLATE_SESSIONS_STORAGE_KEY, value ? '1' : '0');
    } catch {
      // Non-fatal in headless tests
    }
  }

  function isSessionPinned(sessionId: string): boolean {
    return pinnedSessionIds.value.includes(sessionId);
  }

  function togglePinSession(sessionId: string): void {
    pinnedSessionIds.value = isSessionPinned(sessionId)
      ? pinnedSessionIds.value.filter((id) => id !== sessionId)
      : [...pinnedSessionIds.value, sessionId];
    saveStoredPinnedSessions(pinnedSessionIds.value);
  }

  function isFinishedUnseen(sessionId: string): boolean {
    return finishedUnseenIds.value.includes(sessionId);
  }

  function markSessionSeen(sessionId: string): void {
    if (isFinishedUnseen(sessionId)) {
      finishedUnseenIds.value = finishedUnseenIds.value.filter((id) => id !== sessionId);
    }
  }

  function isViewingSession(sessionId: string): boolean {
    return showDashboard.value && activeSessionId.value === sessionId;
  }

  function getSessionTitle(sessionId: string): string | null {
    const custom = sessionTitles.value[sessionId];
    if (custom && custom.trim()) return custom.trim();
    const firstPrompt = userPrompts.value.find((p) => p.sessionId === sessionId)?.text;
    if (firstPrompt) {
      const clean = splitAttachedFiles(firstPrompt).text.replace(/\s+/g, ' ').trim();
      if (clean) return clean;
    }
    const saved = savedConversations.value.find((c) => c.id === sessionId)?.title;
    if (saved && saved.trim()) return saved.trim();
    return null;
  }

  function renameSession(sessionId: string, newTitle: string): void {
    const clean = newTitle.replace(/\s+/g, ' ').trim().slice(0, 120);
    if (!clean) return;
    sessionTitles.value = {
      ...sessionTitles.value,
      [sessionId]: clean,
    };
    saveStoredSessionTitles(sessionTitles.value);
    void persistSession(sessionId);
  }

  async function restartSession(sessionId: string): Promise<AgentSessionSummary | null> {
    const existing = sessions.value.find((s) => s.id === sessionId);
    const provider = existing?.provider;
    await closeSession(sessionId);
    if (!provider) return null;
    return startAcpSession(provider);
  }

  function getActiveProfileId(provider: AgentProviderId): string {
    return activeProfileByProvider.value[provider] ?? 'default';
  }

  async function loadProfiles(provider: AgentProviderId): Promise<void> {
    try {
      const list = await agentListProfiles(provider);
      profilesByProvider.value = {
        ...profilesByProvider.value,
        [provider]: list,
      };
      const currentId = getActiveProfileId(provider);
      if (!list.some((p) => p.id === currentId)) {
        activeProfileByProvider.value = {
          ...activeProfileByProvider.value,
          [provider]: 'default',
        };
        saveStoredActiveProfiles(activeProfileByProvider.value);
      }
    } catch {
      // Non-fatal in headless tests
    }
  }

  /** Ends the live sessions that run on one account profile. */
  async function closeProfileSessions(provider: AgentProviderId, profileId: string): Promise<void> {
    const stored = profileId !== 'default' ? profileId : null;
    const matching = sessions.value
      .filter((s) => s.provider === provider && (sessionProfiles.get(s.id) ?? null) === stored)
      .map((s) => s.id);
    for (const sid of matching) {
      await closeSession(sid);
    }
  }

  /**
   * Picks the account new sessions of this provider start with. Open sessions
   * keep running on the account they started with.
   */
  /** Account profile an open session runs on ('default' for the default account). */
  function sessionProfileId(sessionId: string): string {
    return sessionProfiles.get(sessionId) ?? 'default';
  }

  /**
   * Continues an open chat on another account, keeping its history. The
   * account also becomes the one new chats of this provider start with.
   */
  async function continueOnProfile(sessionId: string, profileId: string): Promise<boolean> {
    const session = sessions.value.find((s) => s.id === sessionId);
    if (!session) return false;
    const from = sessionProfiles.get(sessionId) ?? null;
    const to = profileId !== 'default' ? profileId : null;
    if (from === to) return true;
    try {
      clearError();
      starting.value = true;
      let summary = await agentContinueOnProfile(sessionId, from, to);
      if (session.approvalMode === 'auto') {
        try {
          summary = await agentSetApprovalMode(summary.id, 'auto');
        } catch {
          // Non-fatal if session backend rejects mode update
        }
      }
      sessionProfiles.set(sessionId, to);
      upsertSessionSummary(summary);
      await selectProfile(session.provider, profileId, false);
      const label =
        profilesByProvider.value[session.provider]?.find((p) => p.id === profileId)?.label ??
        'Default';
      notice.value = `This chat now continues on ${label}.`;
      void persistSession(sessionId);
      if (activeSessionId.value === sessionId) await refreshActiveSession(true);
      return true;
    } catch (err) {
      error.value = formatIpcError(err);
      return false;
    } finally {
      starting.value = false;
    }
  }

  async function selectProfile(
    provider: AgentProviderId,
    profileId: string,
    announce = true,
  ): Promise<void> {
    if (getActiveProfileId(provider) === profileId) return;
    activeProfileByProvider.value = {
      ...activeProfileByProvider.value,
      [provider]: profileId,
    };
    saveStoredActiveProfiles(activeProfileByProvider.value);
    const label =
      profilesByProvider.value[provider]?.find((p) => p.id === profileId)?.label ?? 'Default';
    if (announce && sessions.value.some((s) => s.provider === provider)) {
      notice.value = `New chats use ${label}. Open chats keep the account they started with.`;
    }
  }

  function signInProfile(provider: AgentProviderId, profileId: string, label?: string): boolean {
    const desc = providers.value.find((p) => p.provider === provider);
    if (!desc || !desc.enabled) {
      error.value = desc?.disabledReason ?? `Provider ${provider} is not enabled.`;
      return false;
    }
    clearError();
    termSeq += 1;
    const suffix = label ? ` · ${label}` : '';
    pendingProviderTerminal.value = {
      provider,
      profileId,
      title: `${desc.displayName}${suffix} (Sign In)`,
      seq: termSeq,
    };
    return true;
  }

  async function createProfile(
    provider: AgentProviderId,
    label: string,
    launchSignIn = true,
  ): Promise<AgentAccountProfile | null> {
    try {
      clearError();
      const created = await agentCreateProfile(provider, label);
      await loadProfiles(provider);
      await selectProfile(provider, created.id);
      if (launchSignIn) {
        signInProfile(provider, created.id, created.label);
      }
      return created;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
  }

  async function deleteProfile(provider: AgentProviderId, profileId: string): Promise<void> {
    try {
      clearError();
      const wasActive = getActiveProfileId(provider) === profileId;
      // Its config directory is about to be removed.
      await closeProfileSessions(provider, profileId);
      await agentDeleteProfile(provider, profileId);
      await loadProfiles(provider);
      if (wasActive) {
        await selectProfile(provider, 'default');
      }
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  let termSeq = 0;
  let unlistenPerm: UnlistenFn | null = null;
  let unlistenState: UnlistenFn | null = null;
  let unlistenRemote: UnlistenFn[] = [];
  /** Latest thing a paired phone did in a chat, for a short notice. */
  const lastRemoteAction = ref<{ sessionId: string; text: string; at: number } | null>(null);

  /** A phone sent a prompt (ADR 0004): show it in the chat like ours. */
  function addRemotePrompt(ev: RemotePromptEvent): void {
    const id = `remote-${ev.sessionId}-${ev.promptId}`;
    if (userPrompts.value.some((p) => p.id === id)) return;
    userPrompts.value = [
      ...userPrompts.value,
      { id, sessionId: ev.sessionId, text: ev.text, attachments: [], afterSequence: ev.afterSequence },
    ];
    lastRemoteAction.value = { sessionId: ev.sessionId, text: `Sent from ${ev.deviceName}`, at: Date.now() };
  }

  /** A phone answered an approval first: drop it here too. */
  function clearRemoteAnswer(ev: RemotePermissionAnsweredEvent): void {
    const key = JSON.stringify(ev.requestId);
    pendingPermissions.value = pendingPermissions.value.filter(
      (p) => !(p.sessionId === ev.sessionId && JSON.stringify(p.requestId) === key),
    );
    lastRemoteAction.value = {
      sessionId: ev.sessionId,
      text: `${ev.allowed ? 'Allowed' : 'Denied'} from ${ev.deviceName}`,
      at: Date.now(),
    };
  }

  async function initRemoteListeners(): Promise<void> {
    if (unlistenRemote.length > 0) return;
    try {
      unlistenRemote = [await onRemotePrompt(addRemotePrompt), await onRemotePermissionAnswered(clearRemoteAnswer)];
    } catch {
      // Non-fatal in headless tests
    }
  }

  const activeSession = computed(
    () => sessions.value.find((s) => s.id === activeSessionId.value) ?? null,
  );

  function clearError(): void {
    error.value = null;
  }

  async function initListeners(): Promise<void> {
    void initRemoteListeners();
    if (!unlistenPerm) {
      try {
        unlistenPerm = await onAgentPermissionRequest((item) => {
          const exists = pendingPermissions.value.some(
            (p) =>
              p.sessionId === item.sessionId &&
              JSON.stringify(p.requestId) === JSON.stringify(item.requestId),
          );
          if (!exists) {
            pendingPermissions.value = [...pendingPermissions.value, item];
          }
        });
      } catch {
        // Non-fatal in headless tests
      }
    }
    if (!unlistenState) {
      try {
        unlistenState = await onAgentStateChanged((summary) => {
          const prev = sessions.value.find((s) => s.id === summary.id);
          upsertSessionSummary(summary);
          // A turn the agent started by itself (e.g. a Claude background agent
          // reporting back) just ended: save the chat with its new reply.
          if (
            prev &&
            isBusyState(prev.state) &&
            summary.state === 'ready' &&
            !isTurnRunning(summary.id)
          ) {
            void persistSession(summary.id);
          }
          syncBackgroundPoll();
        });
      } catch {
        // Non-fatal in headless tests
      }
    }
  }

  /**
   * Keeps the open chat live while the agent works on a turn it started by
   * itself (no prompt of ours is waiting, so nothing else polls).
   */
  let backgroundPoll: ReturnType<typeof setInterval> | null = null;
  function syncBackgroundPoll(): void {
    const sid = activeSessionId.value;
    const session = sid ? sessions.value.find((s) => s.id === sid) : undefined;
    const workingOnItsOwn = !!session && isBusyState(session.state) && !isTurnRunning(sid);
    if (workingOnItsOwn && !backgroundPoll) {
      backgroundPoll = setInterval(() => {
        void refreshActiveSession(false, false, true);
      }, 300);
    } else if (!workingOnItsOwn && backgroundPoll) {
      clearInterval(backgroundPoll);
      backgroundPoll = null;
      void refreshActiveSession(true);
    }
  }

  function disposeListeners(): void {
    for (const off of unlistenRemote) off();
    unlistenRemote = [];
    if (backgroundPoll) {
      clearInterval(backgroundPoll);
      backgroundPoll = null;
    }
    unlistenPerm?.();
    unlistenPerm = null;
    unlistenState?.();
    unlistenState = null;
  }

  function upsertSessionSummary(summary: AgentSessionSummary): void {
    const idx = sessions.value.findIndex((s) => s.id === summary.id);
    const prev = idx === -1 ? null : sessions.value[idx];
    if (
      prev &&
      isBusyState(prev.state) &&
      summary.state === 'ready' &&
      !isViewingSession(summary.id) &&
      !isFinishedUnseen(summary.id)
    ) {
      finishedUnseenIds.value = [...finishedUnseenIds.value, summary.id];
    }
    if (idx === -1) {
      sessions.value = [summary, ...sessions.value];
    } else {
      const next = [...sessions.value];
      next[idx] = summary;
      sessions.value = next;
    }
  }

  async function refreshProviders(): Promise<void> {
    try {
      clearError();
      providers.value = await agentListProviders();
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  async function startAcpSession(
    provider: AgentProviderId,
    options: {
      workdir?: string | null;
      forceAsk?: boolean;
      /** Workspace repository to run in (overrides the "Run in" pick). */
      repoId?: string | null;
      /** Isolated worktree (overrides the global toggle). */
      isolate?: boolean;
      /** Account profile (overrides the provider's active profile). */
      profileId?: string | null;
      /** Open the new session (default true). */
      focus?: boolean;
    } = {},
  ): Promise<AgentSessionSummary | null> {
    const desc = providers.value.find((p) => p.provider === provider);
    if (desc && !desc.enabled) {
      error.value = desc.disabledReason ?? `Provider ${provider} is disabled.`;
      return null;
    }
    try {
      clearError();
      starting.value = true;
      await initListeners();
      const profileId =
        options.profileId !== undefined
          ? (options.profileId ?? 'default')
          : getActiveProfileId(provider);
      const targetRepoId = options.workdir
        ? null
        : options.repoId !== undefined
          ? options.repoId
          : newSessionRepoId.value;
      let isolate = options.workdir ? false : (options.isolate ?? isolateNewSessions.value);
      notice.value = null;
      if (isolate && !useWorkspaceStore().repoIsGit(targetRepoId)) {
        // A worktree needs Git; run directly in the folder instead of failing.
        isolate = false;
        notice.value =
          "This folder isn't a Git repository, so the session runs directly in it (no isolated worktree, review or commit).";
      }
      let summary = await agentStartAcpSession(
        provider,
        profileId !== 'default' ? profileId : null,
        isolate,
        options.workdir ?? null,
        targetRepoId,
      );
      if (approvalMode.value === 'auto' && !options.forceAsk) {
        try {
          summary = await agentSetApprovalMode(summary.id, 'auto');
        } catch {
          // Non-fatal if session backend rejects mode update
        }
      }
      if (provider === 'antigravity' && antigravityModel.value !== 'default') {
        try {
          await agentSetModel(summary.id, antigravityModel.value);
        } catch {
          // Non-fatal if provider rejects model preset
        }
      } else if (isHttpChatProvider(provider)) {
        const picked = httpModelsByProvider.value[provider];
        if (picked && picked !== 'default') {
          try {
            await agentSetModel(summary.id, picked);
          } catch {
            // Non-fatal if provider rejects model preset
          }
        }
      }
      sessionProfiles.set(summary.id, profileId !== 'default' ? profileId : null);
      upsertSessionSummary(summary);
      if (options.focus === false) return summary;
      activeSessionId.value = summary.id;
      showDashboard.value = true;
      await refreshActiveSession();
      return summary;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    } finally {
      starting.value = false;
    }
  }

  // --- conversation persistence (resume after restart) ---

  async function loadSavedConversations(): Promise<void> {
    try {
      savedConversations.value = await agentListConversations();
    } catch {
      // Non-fatal: no workspace open, or headless tests
    }
  }

  /** Saves a session's transcript + prompts so it can be resumed after restart. */
  async function persistSession(sessionId: string): Promise<void> {
    const prompts = userPrompts.value.filter((p) => p.sessionId === sessionId);
    if (prompts.length === 0) return;
    const customTitle = sessionTitles.value[sessionId]?.trim();
    const title =
      customTitle ||
      splitAttachedFiles(prompts[0].text).text.replace(/\s+/g, ' ').trim().slice(0, 120) ||
      'Conversation';
    try {
      const saved = await agentSaveConversation(
        sessionId,
        sessionProfiles.get(sessionId) ?? null,
        title,
        prompts.map(({ id, text, attachments: atts, afterSequence }) => ({
          id,
          text,
          attachments: atts,
          afterSequence,
        })),
      );
      if (saved) await loadSavedConversations();
    } catch {
      // Saving is best-effort; the live session is unaffected.
    }
  }

  async function resumeConversation(conversationId: string, focus = true): Promise<boolean> {
    if (sessions.value.some((s) => s.id === conversationId)) {
      if (focus) openSession(conversationId);
      return true;
    }
    try {
      clearError();
      starting.value = true;
      await initListeners();
      const resumed = await agentResumeConversation(conversationId);
      let summary = resumed.summary;
      if (approvalMode.value === 'auto') {
        try {
          summary = await agentSetApprovalMode(summary.id, 'auto');
        } catch {
          // Non-fatal if session backend rejects mode update
        }
      }
      sessionProfiles.set(summary.id, resumed.conversation.profileId);
      userPrompts.value = [
        ...userPrompts.value.filter((p) => p.sessionId !== summary.id),
        ...parseSavedPrompts(resumed.prompts, summary.id),
      ];
      upsertSessionSummary(summary);
      activeSessionId.value = summary.id;
      if (focus) showDashboard.value = true;
      await refreshActiveSession();
      return true;
    } catch (err) {
      error.value = formatIpcError(err);
      return false;
    } finally {
      starting.value = false;
    }
  }

  async function deleteConversation(conversationId: string): Promise<void> {
    try {
      clearError();
      await agentDeleteConversation(conversationId);
      savedConversations.value = savedConversations.value.filter((c) => c.id !== conversationId);
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  /**
   * On workspace open: list saved conversations and reopen the most recent one,
   * so the chat (and its context-window counter) continues where it left off.
   */
  async function restoreLastConversation(): Promise<void> {
    await loadSavedConversations();
    if (sessions.value.length > 0) return;
    const latest = savedConversations.value[0];
    if (latest) await resumeConversation(latest.id, false);
  }

  function launchInteractivePtyProvider(provider: AgentProviderId): boolean {
    const desc = providers.value.find((p) => p.provider === provider);
    if (!desc || !desc.enabled || desc.transport !== 'interactive-pty') {
      error.value = desc?.disabledReason ?? `Provider ${provider} is not enabled for PTY launch.`;
      return false;
    }
    clearError();
    termSeq += 1;
    pendingProviderTerminal.value = {
      provider,
      title: desc.displayName.split(' (')[0] ?? provider,
      seq: termSeq,
    };
    return true;
  }

  let refreshInFlight = false;
  let refreshGen = 0;
  let lastDetailFingerprint = '';

  function applyDetailSnapshot(detail: AgentSessionDetail): void {
    activeDetail.value = detail;
    upsertSessionSummary(detail.summary);
    pendingPermissions.value = [
      ...pendingPermissions.value.filter((p) => p.sessionId !== detail.summary.id),
      ...detail.pendingPermissions,
    ];
  }

  const detailBatcher = new StreamBatcher<AgentSessionDetail>(
    applyDetailSnapshot,
    DEFAULT_STREAM_BATCH_MS,
  );

  function payloadFingerprintSize(payload: unknown): number {
    if (payload == null) return 0;
    if (typeof payload === 'string') return payload.length;
    if (typeof payload !== 'object') return 1;
    const rec = payload as Record<string, unknown>;
    const upd =
      rec.update && typeof rec.update === 'object'
        ? (rec.update as Record<string, unknown>)
        : rec;
    const content = upd.content;
    if (typeof content === 'string') return content.length;
    if (content && typeof content === 'object' && !Array.isArray(content)) {
      const txt = (content as Record<string, unknown>).text;
      if (typeof txt === 'string') return txt.length;
    }
    if (typeof upd.text === 'string') return upd.text.length;
    const status = typeof upd.status === 'string' ? upd.status.length : 0;
    const keys = Object.keys(upd).length;
    return keys * 31 + status;
  }

  function detailFingerprint(detail: AgentSessionDetail): string {
    const evs = detail.events;
    const last = evs[evs.length - 1];
    const lastLen = last ? payloadFingerprintSize(last.payload) : 0;
    return `${detail.summary.id}|${detail.summary.state}|${evs.length}|${last?.sequence ?? 0}|${lastLen}|${detail.pendingPermissions.length}`;
  }

  async function refreshActiveSession(
    force = false,
    bypassInFlight = false,
    batch = false,
  ): Promise<void> {
    if (!activeSessionId.value) return;
    if (refreshInFlight && !force && !bypassInFlight) return;
    refreshInFlight = true;
    refreshGen += 1;
    const myGen = refreshGen;
    try {
      const existing = activeDetail.value;
      const canDelta =
        !force &&
        existing &&
        existing.summary.id === activeSessionId.value &&
        existing.events.length > 0;
      const sinceSeq = canDelta
        ? existing.events[existing.events.length - 1].sequence
        : undefined;

      const detail = await agentGetSession(activeSessionId.value, sinceSeq);
      if (myGen !== refreshGen) return;

      let mergedDetail: AgentSessionDetail = detail;
      if (canDelta && sinceSeq !== undefined) {
        const prev = existing.events;
        const delta = detail.events;
        if (delta.length === 0) {
          mergedDetail = { ...detail, events: prev };
        } else {
          // Replace the tail event if coalesced in place, then append newer events
          const base =
            prev.length > 0 && prev[prev.length - 1].sequence === delta[0].sequence
              ? prev.slice(0, -1)
              : prev;
          const combined = base.concat(delta);
          mergedDetail = {
            ...detail,
            events: combined.length > 800 ? combined.slice(combined.length - 800) : combined,
          };
        }
      }

      const fp = detailFingerprint(mergedDetail);
      if (force || fp !== lastDetailFingerprint) {
        lastDetailFingerprint = fp;
        if (batch && !force && !bypassInFlight) {
          detailBatcher.schedule(mergedDetail);
        } else {
          detailBatcher.flushNow(mergedDetail);
        }
      }
    } catch (err) {
      if (myGen === refreshGen) {
        error.value = formatIpcError(err);
      }
    } finally {
      if (myGen === refreshGen) {
        refreshInFlight = false;
      }
    }
  }

  /** Stops the active session's running reply (all providers). */
  async function stopPrompt(sessionId: string | null = activeSessionId.value): Promise<void> {
    if (!sessionId || stoppingSessionIds.value.includes(sessionId)) return;
    stoppingSessionIds.value = [...stoppingSessionIds.value, sessionId];
    try {
      clearError();
      upsertSessionSummary(await agentCancelPrompt(sessionId));
    } catch (err) {
      error.value = formatIpcError(err);
      stoppingSessionIds.value = stoppingSessionIds.value.filter((id) => id !== sessionId);
    }
  }

  function removeQueuedPrompt(id: string): void {
    queuedPrompts.value = queuedPrompts.value.filter((q) => q.id !== id);
  }

  /** Last event sequence of a session, so a new prompt lands in the right place. */
  async function lastSequenceOf(sid: string): Promise<number> {
    if (activeSessionId.value === sid) {
      return activeDetail.value?.events[activeDetail.value.events.length - 1]?.sequence ?? 0;
    }
    try {
      const detail = await agentGetSession(sid);
      return detail.events[detail.events.length - 1]?.sequence ?? 0;
    } catch {
      return 0;
    }
  }

  /** Names a session in an error shown while another session is open. */
  function sessionErrorLabel(sid: string): string {
    const title = sessionTitles.value[sid]?.trim();
    return title ? `Session "${title}"` : 'A background session';
  }

  async function sendPrompt(prompt: string, attachments: PromptAttachment[] = []): Promise<void> {
    if (!activeSessionId.value || !prompt.trim()) return;
    const sid = activeSessionId.value;
    const cleanPrompt = prompt.trim();

    if (loading.value) {
      queuedPrompts.value = [
        ...queuedPrompts.value,
        {
          id: `q-${sid}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
          sessionId: sid,
          text: cleanPrompt,
          attachments,
        },
      ];
      return;
    }

    let nextText: string | null = cleanPrompt;
    let nextAttachments: PromptAttachment[] = attachments;
    let stoppedTurn = false;
    turnSessionIds.value = [...turnSessionIds.value.filter((id) => id !== sid), sid];
    promptStartedAt.value = { ...promptStartedAt.value, [sid]: Date.now() };

    try {
      // Runs to the end of this session's queue even if you open another
      // session meanwhile; each session's queue drains on its own.
      while (nextText) {
        const lastSeq = await lastSequenceOf(sid);
        userPrompts.value = [
          ...userPrompts.value,
          {
            id: `${sid}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
            sessionId: sid,
            text: nextText,
            attachments: nextAttachments,
            afterSequence: lastSeq,
          },
        ];

        // Live updates only matter while this session is on screen.
        const pollTimer = setInterval(() => {
          if (activeSessionId.value === sid) void refreshActiveSession(false, false, true);
        }, 150);

        try {
          if (activeSessionId.value === sid) clearError();
          const sessProvider = sessions.value.find((s) => s.id === sid)?.provider;
          const pickedModel =
            sessionModelOverrides.value[sid] ??
            (sessProvider === 'codex'
              ? codexModel.value
              : sessProvider === 'claude-terminal'
                ? claudeModel.value
                : sessProvider && isHttpChatProvider(sessProvider)
                  ? (httpModelsByProvider.value[sessProvider] ?? 'default')
                  : 'default');
          const pickedEffort = sessProvider === 'codex' ? codexEffort.value : claudeEffort.value;
          const res = await agentSendPrompt(
            sid,
            nextText,
            pickedModel !== 'default' ? pickedModel : null,
            pickedEffort !== 'default' ? pickedEffort : null,
            nextAttachments,
          );
          if ((res.result as { stopReason?: unknown } | null)?.stopReason === 'cancelled') {
            stoppedTurn = true;
          }
          clearInterval(pollTimer);
          if (activeSessionId.value === sid) await refreshActiveSession(false, true);
        } catch (err) {
          clearInterval(pollTimer);
          const msg = formatIpcError(err);
          error.value =
            activeSessionId.value === sid ? msg : `${sessionErrorLabel(sid)}: ${msg}`;
          if (activeSessionId.value === sid) await refreshActiveSession(false, true);
        } finally {
          clearInterval(pollTimer);
        }
        // Save after every turn so a restart can resume this conversation.
        void persistSession(sid);

        // Session closed meanwhile: nothing left to send to.
        if (!sessions.value.some((s) => s.id === sid)) {
          nextText = null;
          break;
        }
        // Stopped: leave queued messages waiting instead of starting the next one.
        if (stoppedTurn || stoppingSessionIds.value.includes(sid)) {
          nextText = null;
          break;
        }
        const nextIdx = queuedPrompts.value.findIndex((q) => q.sessionId === sid);
        if (nextIdx !== -1) {
          const nextItem = queuedPrompts.value[nextIdx];
          queuedPrompts.value = queuedPrompts.value.filter((q) => q.id !== nextItem.id);
          nextText = nextItem.text;
          nextAttachments = nextItem.attachments;
          promptStartedAt.value = { ...promptStartedAt.value, [sid]: Date.now() };
        } else {
          nextText = null;
        }
      }
    } finally {
      turnSessionIds.value = turnSessionIds.value.filter((id) => id !== sid);
      stoppingSessionIds.value = stoppingSessionIds.value.filter((id) => id !== sid);
      const nextStarts = { ...promptStartedAt.value };
      delete nextStarts[sid];
      promptStartedAt.value = nextStarts;
      if (!isViewingSession(sid) && !isFinishedUnseen(sid)) {
        finishedUnseenIds.value = [...finishedUnseenIds.value, sid];
      }
    }
  }

  /**
   * Sends one prompt to a session in the background (it need not be the open
   * one). Resolves true when the turn finished, false when it failed or was
   * cancelled. Used by workspace tasks; permissions still go through the
   * normal approval flow.
   */
  async function sendPromptToSession(sid: string, text: string): Promise<boolean> {
    const lastSeq =
      activeSessionId.value === sid
        ? (activeDetail.value?.events[activeDetail.value.events.length - 1]?.sequence ?? 0)
        : 0;
    userPrompts.value = [
      ...userPrompts.value,
      {
        id: `${sid}-${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        sessionId: sid,
        text,
        attachments: [],
        afterSequence: lastSeq,
      },
    ];
    promptStartedAt.value = { ...promptStartedAt.value, [sid]: Date.now() };
    turnSessionIds.value = [...turnSessionIds.value.filter((id) => id !== sid), sid];
    let ok = false;
    try {
      await initListeners();
      const res = await agentSendPrompt(sid, text, null, null, []);
      ok = (res.result as { stopReason?: unknown } | null)?.stopReason !== 'cancelled';
    } catch (err) {
      error.value = formatIpcError(err);
    } finally {
      turnSessionIds.value = turnSessionIds.value.filter((id) => id !== sid);
      const nextStarts = { ...promptStartedAt.value };
      delete nextStarts[sid];
      promptStartedAt.value = nextStarts;
      if (!isViewingSession(sid) && !isFinishedUnseen(sid)) {
        finishedUnseenIds.value = [...finishedUnseenIds.value, sid];
      }
      if (activeSessionId.value === sid) void refreshActiveSession(false, true);
    }
    void persistSession(sid);
    return ok;
  }

  async function respondPermission(
    sessionId: string,
    requestId: unknown,
    decision: PermissionDecision,
  ): Promise<void> {
    try {
      clearError();
      await agentRespondPermission(sessionId, requestId, decision);
      pendingPermissions.value = pendingPermissions.value.filter(
        (p) =>
          !(
            p.sessionId === sessionId &&
            JSON.stringify(p.requestId) === JSON.stringify(requestId)
          ),
      );
      if (activeSessionId.value === sessionId) {
        await refreshActiveSession();
      }
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  async function closeSession(sessionId: string): Promise<void> {
    try {
      clearError();
      await agentCloseSession(sessionId);
      // The saved copy stays resumable from "Saved conversations".
      sessionProfiles.delete(sessionId);
      sessions.value = sessions.value.filter((s) => s.id !== sessionId);
      markSessionSeen(sessionId);
      pendingPermissions.value = pendingPermissions.value.filter((p) => p.sessionId !== sessionId);
      userPrompts.value = userPrompts.value.filter((u) => u.sessionId !== sessionId);
      queuedPrompts.value = queuedPrompts.value.filter((q) => q.sessionId !== sessionId);
      if (activeSessionId.value === sessionId) {
        detailBatcher.cancel();
        activeSessionId.value = sessions.value[0]?.id ?? null;
        activeDetail.value = null;
        lastDetailFingerprint = '';
        if (activeSessionId.value) {
          void refreshActiveSession(true);
        }
      }
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  function openSession(sessionId: string): void {
    detailBatcher.cancel();
    activeSessionId.value = sessionId;
    syncBackgroundPoll();
    lastDetailFingerprint = '';
    showDashboard.value = true;
    markSessionSeen(sessionId);
    void refreshActiveSession(true);
  }

  function closeDashboard(): void {
    showDashboard.value = false;
  }

  function startNewChat(): void {
    detailBatcher.cancel();
    activeSessionId.value = null;
    activeDetail.value = null;
    lastDetailFingerprint = '';
    showDashboard.value = true;
  }

  /**
   * Picks the provider for the next chat. Switching between existing sessions
   * lives in the sidebar (and pinned tabs), so this never jumps to another session.
   */
  function selectChatProvider(provider: AgentProviderId): void {
    preferredProvider.value = provider;
    if (activeSession.value?.provider === provider) return;
    startNewChat();
  }

  function setSessionModelOverride(sessionId: string, modelId: string | null): void {
    const next = { ...sessionModelOverrides.value };
    if (modelId) next[sessionId] = modelId;
    else delete next[sessionId];
    sessionModelOverrides.value = next;
  }

  async function setSessionModel(sessionId: string, modelId: string): Promise<void> {
    try {
      clearError();
      await agentSetModel(sessionId, modelId);
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  async function setApprovalMode(mode: AgentApprovalMode): Promise<void> {
    approvalMode.value = mode;
    if (!activeSessionId.value) return;
    try {
      clearError();
      const sid = activeSessionId.value;
      const updated = await agentSetApprovalMode(sid, mode);
      upsertSessionSummary(updated);
      if (mode === 'auto') {
        pendingPermissions.value = pendingPermissions.value.filter((p) => p.sessionId !== sid);
      }
      await refreshActiveSession();
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  /** Shares a chat with paired phones, or stops sharing it (ADR 0004). */
  async function setRemoteShared(sessionId: string, shared: boolean): Promise<boolean> {
    try {
      clearError();
      upsertSessionSummary(await agentSetRemoteShared(sessionId, shared));
      return true;
    } catch (err) {
      error.value = formatIpcError(err);
      return false;
    }
  }

  /**
   * Focus moved to another folder or workspace. Running sessions, their
   * transcripts, queued prompts and pending approvals are kept: switching
   * only moves editor focus and never stops agents. Only the per-folder
   * saved-conversation list and the last error are reset.
   */
  function onWorkspaceFocusChange(): void {
    savedConversations.value = [];
    clearError();
    notice.value = null;
  }

  async function attachDiagnosticLog(
    label: string,
    sourceKind: DiagnosticSourceKind,
    rawContent: string,
  ): Promise<DiagnosticAttachment | null> {
    try {
      clearError();
      const att = await agentSanitizeAttachment(label, sourceKind, rawContent);
      attachments.value = [...attachments.value, att];
      return att;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
  }

  function removeDiagnosticAttachment(id: string): void {
    attachments.value = attachments.value.filter((a) => a.id !== id);
  }

  /**
   * Starts a new session (optionally inside an existing worktree, e.g. a PR
   * checkout), names it, pins it as a tab and sends the first prompt.
   */
  async function startTaskSession(
    provider: AgentProviderId,
    title: string,
    prompt: string,
    options: { workdir?: string | null } = {},
  ): Promise<AgentSessionSummary | null> {
    const summary = await startAcpSession(provider, options);
    if (!summary) return null;
    renameSession(summary.id, title);
    if (!isSessionPinned(summary.id)) togglePinSession(summary.id);
    void sendPrompt(prompt);
    return summary;
  }

  /**
   * Sanitizes logs for a preview without sending anything; the caller shows
   * the result and calls `startDiagnosisSession` only after user consent.
   */
  async function prepareDiagnosticAttachment(
    label: string,
    sourceKind: DiagnosticSourceKind,
    rawContent: string,
  ): Promise<DiagnosticAttachment | null> {
    try {
      clearError();
      return await agentSanitizeAttachment(label, sourceKind, rawContent);
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
  }

  /** Sends an already previewed and approved attachment to a new session. */
  async function startDiagnosisSession(
    provider: AgentProviderId,
    title: string,
    att: DiagnosticAttachment,
    question: string,
  ): Promise<AgentSessionSummary | null> {
    let prompt: string;
    try {
      clearError();
      prompt = await agentBuildDiagnosticPrompt(question, [att]);
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
    const summary = await startAcpSession(provider);
    if (!summary) return null;
    renameSession(summary.id, title);
    if (!isSessionPinned(summary.id)) togglePinSession(summary.id);
    void sendPrompt(prompt);
    return summary;
  }

  async function sendDiagnosticPrompt(userQuestion: string): Promise<void> {
    try {
      clearError();
      const prompt = await agentBuildDiagnosticPrompt(userQuestion, attachments.value);
      await sendPrompt(prompt);
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  async function extractProposedFixes(agentOutput: string): Promise<ProposedFixPlan | null> {
    try {
      clearError();
      const plan = await agentExtractProposedFixes(agentOutput);
      lastFixPlan.value = plan;
      return plan;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
  }

  return {
    providers,
    sessions,
    activeSessionId,
    activeSession,
    pinnedSessionIds,
    isSessionPinned,
    togglePinSession,
    finishedUnseenIds,
    isFinishedUnseen,
    markSessionSeen,
    promptStartedAt,
    isolateNewSessions,
    newSessionRepoId,
    setNewSessionRepoId,
    setIsolateNewSessions,
    activeDetail,
    pendingPermissions,
    pendingProviderTerminal,
    showDashboard,
    splitEditor,
    loading,
    isTurnRunning,
    error,
    notice,
    attachments,
    lastFixPlan,
    userPrompts,
    queuedPrompts,
    stoppingSessionIds,
    stopPrompt,
    removeQueuedPrompt,
    claudeModel,
    sessionModelOverrides,
    setSessionModelOverride,
    claudeEffort,
    codexModel,
    codexEffort,
    antigravityModel,
    httpModelsByProvider,
    preferredProvider,
    selectChatProvider,
    approvalMode,
    setApprovalMode,
    setRemoteShared,
    lastRemoteAction,
    addRemotePrompt,
    clearRemoteAnswer,
    profilesByProvider,
    activeProfileByProvider,
    getActiveProfileId,
    loadProfiles,
    selectProfile,
    sessionProfileId,
    continueOnProfile,
    createProfile,
    deleteProfile,
    signInProfile,
    setSessionModel,
    clearError,
    initListeners,
    disposeListeners,
    refreshProviders,
    startAcpSession,
    launchInteractivePtyProvider,
    refreshActiveSession,
    sendPrompt,
    sendPromptToSession,
    respondPermission,
    closeSession,
    openSession,
    closeDashboard,
    startNewChat,
    onWorkspaceFocusChange,
    savedConversations,
    sessionTitles,
    getSessionTitle,
    renameSession,
    restartSession,
    loadSavedConversations,
    persistSession,
    resumeConversation,
    deleteConversation,
    restoreLastConversation,
    attachDiagnosticLog,
    removeDiagnosticAttachment,
    sendDiagnosticPrompt,
    extractProposedFixes,
    startTaskSession,
    prepareDiagnosticAttachment,
    startDiagnosisSession,
  };
});
