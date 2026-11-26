import { computed, ref, shallowRef } from 'vue';
import { defineStore } from 'pinia';
import type { UnlistenFn } from '@tauri-apps/api/event';
import {
  agentBuildDiagnosticPrompt,
  agentCloseSession,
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
  agentRespondPermission,
  agentSanitizeAttachment,
  agentSendPrompt,
  agentSetApprovalMode,
  agentSetModel,
  agentStartAcpSession,
  formatIpcError,
  onAgentPermissionRequest,
  onAgentStateChanged,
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
} from '../ipc/types';

export interface ProviderTerminalLaunchRequest {
  provider: AgentProviderId;
  profileId?: string | null;
  title: string;
  seq: number;
}

const ACTIVE_PROFILE_STORAGE_KEY = 'nostd:activeAgentProfiles:v1';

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
  const loading = ref(false);
  const error = ref<string | null>(null);
  const attachments = ref<DiagnosticAttachment[]>([]);
  const lastFixPlan = ref<ProposedFixPlan | null>(null);
  const userPrompts = ref<ChatUserPrompt[]>([]);
  const queuedPrompts = ref<QueuedPrompt[]>([]);
  const claudeModel = ref<string>('default');
  const claudeEffort = ref<string>('default');
  const antigravityModel = ref<string>('default');
  const approvalMode = ref<AgentApprovalMode>('ask');
  const profilesByProvider = ref<Partial<Record<AgentProviderId, AgentAccountProfile[]>>>({});
  const activeProfileByProvider = ref<Partial<Record<AgentProviderId, string>>>(
    loadStoredActiveProfiles(),
  );
  /** Conversations saved for resume in the current workspace (newest first). */
  const savedConversations = ref<AgentConversationSummary[]>([]);
  /** Subscription profile each live session was started with (null = default). */
  const sessionProfiles = new Map<string, string | null>();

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

  async function closeProviderSessions(provider: AgentProviderId): Promise<void> {
    const matching = sessions.value.filter((s) => s.provider === provider).map((s) => s.id);
    for (const sid of matching) {
      await closeSession(sid);
    }
  }

  async function selectProfile(provider: AgentProviderId, profileId: string): Promise<void> {
    if (getActiveProfileId(provider) === profileId) return;
    activeProfileByProvider.value = {
      ...activeProfileByProvider.value,
      [provider]: profileId,
    };
    saveStoredActiveProfiles(activeProfileByProvider.value);
    await closeProviderSessions(provider);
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

  const activeSession = computed(
    () => sessions.value.find((s) => s.id === activeSessionId.value) ?? null,
  );

  function clearError(): void {
    error.value = null;
  }

  async function initListeners(): Promise<void> {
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
          upsertSessionSummary(summary);
        });
      } catch {
        // Non-fatal in headless tests
      }
    }
  }

  function disposeListeners(): void {
    unlistenPerm?.();
    unlistenPerm = null;
    unlistenState?.();
    unlistenState = null;
  }

  function upsertSessionSummary(summary: AgentSessionSummary): void {
    const idx = sessions.value.findIndex((s) => s.id === summary.id);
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

  async function startAcpSession(provider: AgentProviderId): Promise<AgentSessionSummary | null> {
    const desc = providers.value.find((p) => p.provider === provider);
    if (desc && !desc.enabled) {
      error.value = desc.disabledReason ?? `Provider ${provider} is disabled.`;
      return null;
    }
    try {
      clearError();
      loading.value = true;
      await initListeners();
      const profileId = getActiveProfileId(provider);
      let summary = await agentStartAcpSession(
        provider,
        profileId !== 'default' ? profileId : null,
      );
      if (approvalMode.value === 'auto') {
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
      }
      sessionProfiles.set(summary.id, profileId !== 'default' ? profileId : null);
      upsertSessionSummary(summary);
      activeSessionId.value = summary.id;
      showDashboard.value = true;
      await refreshActiveSession();
      return summary;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    } finally {
      loading.value = false;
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
    const title = prompts[0].text.replace(/\s+/g, ' ').trim().slice(0, 120) || 'Conversation';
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
      loading.value = true;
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
      loading.value = false;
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
  let lastDetailFingerprint = '';

  function detailFingerprint(detail: AgentSessionDetail): string {
    const evs = detail.events;
    const last = evs[evs.length - 1];
    const lastLen = last ? JSON.stringify(last.payload).length : 0;
    return `${detail.summary.id}|${detail.summary.state}|${evs.length}|${last?.sequence ?? 0}|${lastLen}|${detail.pendingPermissions.length}`;
  }

  async function refreshActiveSession(force = false): Promise<void> {
    if (!activeSessionId.value) return;
    if (refreshInFlight && !force) return;
    refreshInFlight = true;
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
        activeDetail.value = mergedDetail;
        upsertSessionSummary(mergedDetail.summary);
        pendingPermissions.value = [
          ...pendingPermissions.value.filter((p) => p.sessionId !== mergedDetail.summary.id),
          ...mergedDetail.pendingPermissions,
        ];
      }
    } catch (err) {
      error.value = formatIpcError(err);
    } finally {
      refreshInFlight = false;
    }
  }

  function removeQueuedPrompt(id: string): void {
    queuedPrompts.value = queuedPrompts.value.filter((q) => q.id !== id);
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
    loading.value = true;

    try {
      while (nextText && activeSessionId.value === sid) {
        const lastSeq = activeDetail.value?.events[activeDetail.value.events.length - 1]?.sequence ?? 0;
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

        const pollTimer = setInterval(() => {
          void refreshActiveSession();
        }, 800);

        try {
          clearError();
          await agentSendPrompt(
            sid,
            nextText,
            claudeModel.value !== 'default' ? claudeModel.value : null,
            claudeEffort.value !== 'default' ? claudeEffort.value : null,
            nextAttachments,
          );
          await refreshActiveSession();
        } catch (err) {
          error.value = formatIpcError(err);
          await refreshActiveSession();
        } finally {
          clearInterval(pollTimer);
        }
        // Save after every turn so a restart can resume this conversation.
        void persistSession(sid);

        if (activeSessionId.value !== sid) {
          nextText = null;
          break;
        }
        const nextIdx = queuedPrompts.value.findIndex((q) => q.sessionId === sid);
        if (nextIdx !== -1) {
          const nextItem = queuedPrompts.value[nextIdx];
          queuedPrompts.value = queuedPrompts.value.filter((q) => q.id !== nextItem.id);
          nextText = nextItem.text;
          nextAttachments = nextItem.attachments;
        } else {
          nextText = null;
        }
      }
    } finally {
      loading.value = false;
    }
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
      pendingPermissions.value = pendingPermissions.value.filter((p) => p.sessionId !== sessionId);
      userPrompts.value = userPrompts.value.filter((u) => u.sessionId !== sessionId);
      queuedPrompts.value = queuedPrompts.value.filter((q) => q.sessionId !== sessionId);
      if (activeSessionId.value === sessionId) {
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
    activeSessionId.value = sessionId;
    lastDetailFingerprint = '';
    showDashboard.value = true;
    void refreshActiveSession(true);
  }

  function closeDashboard(): void {
    showDashboard.value = false;
  }

  function startNewChat(): void {
    activeSessionId.value = null;
    activeDetail.value = null;
    lastDetailFingerprint = '';
    showDashboard.value = true;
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

  async function resetForWorkspaceChange(): Promise<void> {
    const ids = sessions.value.map((s) => s.id);
    activeSessionId.value = null;
    activeDetail.value = null;
    lastDetailFingerprint = '';
    sessions.value = [];
    userPrompts.value = [];
    queuedPrompts.value = [];
    pendingPermissions.value = [];
    savedConversations.value = [];
    sessionProfiles.clear();
    clearError();
    if (ids.length > 0) {
      await Promise.allSettled(ids.map((id) => agentCloseSession(id)));
    }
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
    activeDetail,
    pendingPermissions,
    pendingProviderTerminal,
    showDashboard,
    splitEditor,
    loading,
    error,
    attachments,
    lastFixPlan,
    userPrompts,
    queuedPrompts,
    removeQueuedPrompt,
    claudeModel,
    claudeEffort,
    antigravityModel,
    approvalMode,
    setApprovalMode,
    profilesByProvider,
    activeProfileByProvider,
    getActiveProfileId,
    loadProfiles,
    selectProfile,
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
    respondPermission,
    closeSession,
    openSession,
    closeDashboard,
    startNewChat,
    resetForWorkspaceChange,
    savedConversations,
    loadSavedConversations,
    persistSession,
    resumeConversation,
    deleteConversation,
    restoreLastConversation,
    attachDiagnosticLog,
    removeDiagnosticAttachment,
    sendDiagnosticPrompt,
    extractProposedFixes,
  };
});
