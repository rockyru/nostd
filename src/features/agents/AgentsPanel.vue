<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue';
import type { AgentSessionSummary, ProviderDescriptor } from '../../ipc/types';
import { resolveSessionStatus, type SessionStatus } from '../../utils/sessionStatus';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import { useSpecsStore } from '../../stores/specs';
import { useTasksStore } from '../../stores/tasks';
import RepoScopePicker from '../../components/RepoScopePicker.vue';
import WorkspaceTaskPanel from './WorkspaceTaskPanel.vue';
import TasksView from './TasksView.vue';
import SpecsView from './SpecsView.vue';
import { groupSessionsByLocation } from '../../utils/sessionGroups';
import { agentRevealSessionFolder, formatIpcError } from '../../ipc/client';
import SessionGroupMenu from './SessionGroupMenu.vue';
import { isChatProvider, providerShortLabel } from './providerInstall';
import ProviderIcon from '../../components/ProviderIcon.vue';

const agents = useAgentsStore();
const workspace = useWorkspaceStore();

/** Sidebar sub-navigation; Sessions is the default view. */
const view = ref<'sessions' | 'tasks' | 'specs'>('sessions');
const tasksView = ref<InstanceType<typeof TasksView> | null>(null);
const specsView = ref<InstanceType<typeof SpecsView> | null>(null);

/** SC-16: an Ops link chip opens its task or spec here. */
const tasksStore = useTasksStore();
watch(
  () => tasksStore.agentsFocus,
  async (f) => {
    if (!f) return;
    view.value = f.view;
    if (f.view === 'tasks') await tasksStore.select(f.id);
    else await useSpecsStore().select(f.id);
  },
  { immediate: true },
);

/** A task's drift action opens its spec (overview or evidence tab). */
async function openSpecFromTask(specId: string, tab: 'overview' | 'evidence'): Promise<void> {
  view.value = 'specs';
  await useSpecsStore().select(specId);
  await nextTick();
  specsView.value?.openTab(tab);
}

function onHeaderNew(): void {
  if (view.value === 'tasks') tasksView.value?.openComposer();
  else if (view.value === 'specs') specsView.value?.openComposer();
  else startNewAgentSession();
}

const COLLAPSED_GROUPS_KEY = 'nostd.agents.collapsedSessionGroups';
const PINNED_GROUPS_KEY = 'nostd.agents.pinnedSessionGroups';

function loadKeySet(storageKey: string): Set<string> {
  try {
    const raw = JSON.parse(localStorage.getItem(storageKey) ?? '[]');
    return new Set(Array.isArray(raw) ? raw.filter((k): k is string => typeof k === 'string') : []);
  } catch {
    return new Set();
  }
}

/** Toggles `key` in a persisted set and returns the new set. */
function toggleInKeySet(current: Set<string>, key: string, storageKey: string): Set<string> {
  const next = new Set(current);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  try {
    localStorage.setItem(storageKey, JSON.stringify([...next]));
  } catch {
    // Storage full or unavailable: the toggle still works for this run.
  }
  return next;
}

const collapsedGroups = ref<Set<string>>(loadKeySet(COLLAPSED_GROUPS_KEY));
const pinnedGroups = ref<Set<string>>(loadKeySet(PINNED_GROUPS_KEY));

/** Sessions grouped by the workspace or folder they run in; pinned groups first. */
const sessionGroups = computed(() => {
  const groups = groupSessionsByLocation(
    agents.sessions,
    workspace.workspaceGroups,
    workspace.activeGroupId,
  );
  const pinned = pinnedGroups.value;
  return [...groups.filter((g) => pinned.has(g.key)), ...groups.filter((g) => !pinned.has(g.key))];
});

function isGroupCollapsed(key: string): boolean {
  return collapsedGroups.value.has(key);
}

function toggleGroup(key: string): void {
  collapsedGroups.value = toggleInKeySet(collapsedGroups.value, key, COLLAPSED_GROUPS_KEY);
}

function togglePinGroup(key: string): void {
  pinnedGroups.value = toggleInKeySet(pinnedGroups.value, key, PINNED_GROUPS_KEY);
}

type GroupItems = { session: AgentSessionSummary; location: { worktreeName: string | null } }[];

/**
 * The session whose folder stands for the group in "Reveal" and "Copy path":
 * one running in the main checkout if any, else the first (a worktree).
 */
function representativeSession(items: GroupItems): AgentSessionSummary | null {
  return (items.find((i) => !i.location.worktreeName) ?? items[0])?.session ?? null;
}

async function revealGroupFolder(items: GroupItems): Promise<void> {
  const s = representativeSession(items);
  if (!s) return;
  try {
    await agentRevealSessionFolder(s.id);
  } catch (err) {
    agents.error = formatIpcError(err);
  }
}

async function copyGroupPath(items: GroupItems): Promise<void> {
  const path = representativeSession(items)?.workdir;
  if (!path) return;
  try {
    await navigator.clipboard.writeText(path);
  } catch {
    agents.error = 'Could not copy the path to the clipboard.';
  }
}

/** Ends every session in a group; their chats stay in Saved conversations. */
async function endGroupSessions(items: GroupItems): Promise<void> {
  for (const { session } of items) {
    await agents.closeSession(session.id);
  }
}

/**
 * Moves the editor to a group's workspace or folder (running sessions
 * elsewhere keep running). Returns false if it couldn't be opened.
 */
async function focusGroup(key: string): Promise<boolean> {
  if (key.startsWith('ws:')) {
    const groupId = key.slice(3);
    if (workspace.activeGroupId !== groupId) await workspace.switchWorkspaceGroup(groupId);
    return workspace.activeGroupId === groupId;
  }
  if (key.startsWith('dir:')) {
    const folder = key.slice(4);
    if (workspace.workspace?.canonicalPath !== folder) await workspace.openWorkspacePath(folder);
    return workspace.workspace?.canonicalPath === folder;
  }
  return false;
}

/** Running / needs-approval counts shown on a group header. */
function groupActivity(items: { session: AgentSessionSummary }[]): { running: number; awaiting: number } {
  let running = 0;
  let awaiting = 0;
  for (const { session } of items) {
    const kind = sessionStatus(session).kind;
    if (kind === 'running') running += 1;
    else if (kind === 'awaiting') awaiting += 1;
  }
  return { running, awaiting };
}

/**
 * Opens a new chat in a group's workspace or folder. The editor moves there
 * first (running sessions elsewhere keep running), so the composer's
 * "Run in" picker and worktree toggle apply to that location.
 */
async function startSessionInGroup(key: string): Promise<void> {
  if (!(await focusGroup(key))) return;
  agents.setNewSessionRepoId(null);
  agents.startNewChat();
}

/** Position of a session in the overall list, for the "Claude #2" fallback title. */
function sessionIndex(id: string): number {
  return agents.sessions.findIndex((s) => s.id === id);
}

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
  return providerShortLabel(provider);
}

function sessionStatus(s: AgentSessionSummary): SessionStatus {
  return resolveSessionStatus({
    state: s.state,
    promptInFlight: agents.isTurnRunning(s.id),
    hasPendingPermission: agents.pendingPermissions.some((p) => p.sessionId === s.id),
    finishedUnseen: agents.isFinishedUnseen(s.id),
  });
}

function displaySessionTitle(sessionId: string, provider: string, idx: number): string {
  const title = agents.getSessionTitle(sessionId);
  if (title) return title;
  return `${providerLabel(provider)} #${idx + 1}`;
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

function startNewAgentSession(): void {
  agents.startNewChat();
}

function onLaunchProvider(desc: ProviderDescriptor): void {
  if (!desc.enabled) return;
  if (isChatProvider(desc)) {
    void agents.startAcpSession(desc.provider);
  } else if (desc.transport === 'interactive-pty') {
    agents.launchInteractivePtyProvider(desc.provider);
  }
}
</script>

<template>
  <aside class="panel">
    <div class="panel-header">
      <div class="panel-tabs" role="tablist" aria-label="Agents sidebar">
        <button
          type="button"
          role="tab"
          class="panel-tab"
          :class="{ active: view === 'sessions' }"
          :aria-selected="view === 'sessions'"
          aria-label="Sessions"
          data-testid="agents-tab-sessions"
          @click="view = 'sessions'"
        >
          SESSIONS
        </button>
        <span class="panel-tab-sep" aria-hidden="true">/</span>
        <button
          type="button"
          role="tab"
          class="panel-tab"
          :class="{ active: view === 'tasks' }"
          :aria-selected="view === 'tasks'"
          aria-label="Tasks"
          data-testid="agents-tab-tasks"
          @click="view = 'tasks'"
        >
          TASKS
        </button>
        <span class="panel-tab-sep" aria-hidden="true">/</span>
        <button
          type="button"
          role="tab"
          class="panel-tab"
          :class="{ active: view === 'specs' }"
          :aria-selected="view === 'specs'"
          aria-label="Specs"
          data-testid="agents-tab-specs"
          @click="view = 'specs'"
        >
          SPECS
        </button>
      </div>
      <button
        type="button"
        class="header-icon-btn"
        :title="view === 'tasks' ? 'New task' : view === 'specs' ? 'New spec' : 'New agent session'"
        :aria-label="view === 'tasks' ? 'New task' : view === 'specs' ? 'New spec' : 'New agent session'"
        @click="onHeaderNew"
      >
        <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
          <path
            d="M8 3.25v9.5M3.25 8h9.5"
            fill="none"
            stroke="currentColor"
            stroke-width="1.6"
            stroke-linecap="round"
          />
        </svg>
      </button>
    </div>

    <div v-if="view === 'tasks'" class="scroll-body">
      <TasksView ref="tasksView" @open-spec="openSpecFromTask" />
    </div>

    <div v-else-if="view === 'specs'" class="scroll-body">
      <SpecsView ref="specsView" />
    </div>

    <div v-else class="scroll-body">
      <div v-if="agents.error" class="error-box">
        {{ agents.error }}
      </div>

      <div v-if="agents.sessions.length > 0" class="sessions-list">
        <section
          v-for="group in sessionGroups"
          :key="group.key"
          class="session-group"
          data-testid="session-group"
        >
          <div class="session-group-head-row">
          <button
            type="button"
            class="session-group-head"
            :title="group.title"
            :aria-expanded="!isGroupCollapsed(group.key)"
            @click="toggleGroup(group.key)"
          >
            <svg
              class="group-chevron"
              :class="{ collapsed: isGroupCollapsed(group.key) }"
              viewBox="0 0 16 16"
              width="10"
              height="10"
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
            <svg class="group-kind" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
              <path
                v-if="group.kind === 'workspace'"
                d="M2.5 5.5h11v7a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1zM4 3.5h8M5.5 1.75h5"
                fill="none"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
              <path
                v-else
                d="M1.75 4.25a1 1 0 0 1 1-1h3.2l1.5 1.5h5.8a1 1 0 0 1 1 1v6.5a1 1 0 0 1-1 1H2.75a1 1 0 0 1-1-1z"
                fill="none"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linejoin="round"
              />
            </svg>
            <span class="group-label">{{ group.label }}</span>
            <svg
              v-if="pinnedGroups.has(group.key)"
              class="group-pinned"
              viewBox="0 0 16 16"
              width="10"
              height="10"
              role="img"
              aria-label="Pinned"
            >
              <path
                d="M6 2.5h4l-.5 4 2 2v1H4.5v-1l2-2zM8 9.5v4"
                fill="none"
                stroke="currentColor"
                stroke-width="1.4"
                stroke-linejoin="round"
                stroke-linecap="round"
              />
            </svg>
            <span
              v-if="groupActivity(group.items).awaiting"
              class="group-badge is-awaiting"
              :title="`${groupActivity(group.items).awaiting} waiting for approval`"
            >
              {{ groupActivity(group.items).awaiting }} waiting
            </span>
            <span
              v-if="groupActivity(group.items).running"
              class="group-badge is-running"
              :title="`${groupActivity(group.items).running} running`"
            >
              {{ groupActivity(group.items).running }} running
            </span>
            <span class="group-count">{{ group.items.length }}</span>
          </button>
          <SessionGroupMenu
            :label="group.label"
            :pinned="pinnedGroups.has(group.key)"
            :session-count="group.items.length"
            :has-folder="group.kind !== 'other'"
            @toggle-pin="togglePinGroup(group.key)"
            @open-in-editor="focusGroup(group.key)"
            @reveal="revealGroupFolder(group.items)"
            @copy-path="copyGroupPath(group.items)"
            @end-all="endGroupSessions(group.items)"
          />
          <button
            v-if="group.kind !== 'other'"
            type="button"
            class="group-new-btn"
            :title="`New agent session in ${group.label}`"
            :aria-label="`New agent session in ${group.label}`"
            data-testid="session-group-new"
            @click="startSessionInGroup(group.key)"
          >
            <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
              <path
                d="M8.5 2.5H4A1.5 1.5 0 0 0 2.5 4v8A1.5 1.5 0 0 0 4 13.5h8a1.5 1.5 0 0 0 1.5-1.5V7.5M6.5 9.5l.4-2L12.4 2a1 1 0 0 1 1.5 1.5L8.4 9z"
                fill="none"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linejoin="round"
                stroke-linecap="round"
              />
            </svg>
          </button>
          </div>
        <template v-if="!isGroupCollapsed(group.key)">
        <div
          v-for="{ session: s, location } in group.items"
          :key="s.id"
          class="session-row"
          :class="{
            active: s.id === agents.activeSessionId && agents.showDashboard,
            [`is-${sessionStatus(s).kind}`]: true,
          }"
          role="button"
          tabindex="0"
          @click="agents.openSession(s.id)"
          @keydown.enter.prevent="agents.openSession(s.id)"
        >
          <span class="session-icon-tile" aria-hidden="true">
            <ProviderIcon :provider="s.provider" :size="17" />
          </span>
          <div class="session-body">
          <div class="session-row-top">
            <span class="session-title" :title="displaySessionTitle(s.id, s.provider, sessionIndex(s.id))">
              {{ displaySessionTitle(s.id, s.provider, sessionIndex(s.id)) }}
            </span>
            <span
              v-if="location.repoName"
              class="session-repo-tag"
              :title="s.workdir"
              data-testid="session-repo-tag"
            >
              {{ location.repoName }}
            </span>
          </div>
          <div class="session-meta">
            {{ providerLabel(s.provider) }}
            <span class="session-meta-sep" aria-hidden="true">·</span>
            <span class="session-state" :class="`is-${sessionStatus(s).kind}`">{{
              sessionStatus(s).label
            }}</span>
          </div>
          <div
            v-if="location.worktreeName"
            class="session-branch"
            :title="s.workdir"
          >
            <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
              <circle cx="4.5" cy="3.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
              <circle cx="4.5" cy="12.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
              <circle cx="11.5" cy="5.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
              <path
                d="M4.5 5.1v5.8M11.5 7.1c0 2.4-2.2 3-5.6 3.9"
                fill="none"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linecap="round"
              />
            </svg>
            <span>worktree</span>
            <span class="session-meta-sep" aria-hidden="true">/</span>
            <span class="session-branch-name">{{ location.worktreeName }}</span>
          </div>
          </div>
            <span class="session-row-end">
              <span
                class="agent-status-dot"
                :class="`is-${sessionStatus(s).kind}`"
                role="img"
                :aria-label="sessionStatus(s).label"
                :title="`${sessionStatus(s).label} · ${sessionStatus(s).detail}`"
              />
              <button
                type="button"
                class="row-pin-btn"
                :class="{ pinned: agents.isSessionPinned(s.id) }"
                :title="agents.isSessionPinned(s.id) ? 'Unpin tab' : 'Pin as tab'"
                :aria-label="agents.isSessionPinned(s.id) ? 'Unpin tab' : 'Pin as tab'"
                :aria-pressed="agents.isSessionPinned(s.id)"
                @click.stop="agents.togglePinSession(s.id)"
              >
                <svg viewBox="0 0 16 16" width="11" height="11" aria-hidden="true">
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
                type="button"
                class="row-close-btn"
                title="End session"
                aria-label="End session"
                @click.stop="agents.closeSession(s.id)"
              >
                ×
              </button>
            </span>
        </div>
        </template>
        </section>
      </div>

      <div v-else class="empty-hint">
        No active agent sessions in this workspace yet.
      </div>

      <div v-if="agents.pendingPermissions.length > 0" class="pending-box">
        <div class="section-label">NEEDS APPROVAL</div>
        <div
          v-for="perm in agents.pendingPermissions"
          :key="JSON.stringify(perm.requestId)"
          class="inline-perm"
        >
          <span class="perm-title">{{ perm.toolName }}: {{ perm.title }}</span>
          <div class="perm-actions">
            <button
              type="button"
              class="mini-btn allow"
              @click="agents.respondPermission(perm.sessionId, perm.requestId, 'allow-once')"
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

      <div v-if="resumableConversations.length > 0" class="recent-section">
        <div class="section-label">RECENT SESSIONS</div>
        <div class="recent-list">
          <div
            v-for="c in resumableConversations"
            :key="c.id"
            class="recent-row"
            role="button"
            tabindex="0"
            :title="`${c.title} · ${providerLabel(c.provider)} · ${relativeTime(c.updatedAtMs)}`"
            @click="agents.resumeConversation(c.id)"
            @keydown.enter.prevent="agents.resumeConversation(c.id)"
          >
            <span class="recent-title">{{ c.title }}</span>
            <button
              type="button"
              class="row-close-btn"
              title="Delete saved session"
              aria-label="Delete saved session"
              @click.stop="agents.deleteConversation(c.id)"
            >
              ×
            </button>
          </div>
        </div>
      </div>

      <button
        type="button"
        class="new-session-btn"
        data-testid="new-session-btn"
        :disabled="!workspace.workspace"
        @click="startNewAgentSession"
      >
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <path
            d="M8 3v10M3 8h10"
            fill="none"
            stroke="currentColor"
            stroke-width="1.7"
            stroke-linecap="round"
          />
        </svg>
        New agent session
      </button>

      <label
        v-if="workspace.repoIsGit(agents.newSessionRepoId)"
        class="new-session-worktree-toggle"
      >
        <input
          type="checkbox"
          :checked="agents.isolateNewSessions"
          @change="agents.setIsolateNewSessions(($event.target as HTMLInputElement).checked)"
        />
        <span>Start new sessions in their own Git worktree</span>
      </label>
      <div v-else class="info-card" data-testid="non-git-note">
        <svg class="info-card-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
          <circle cx="8" cy="8" r="6.4" fill="none" stroke="currentColor" stroke-width="1.3" />
          <path
            d="M8 7.2v4M8 4.9v.1"
            fill="none"
            stroke="currentColor"
            stroke-width="1.5"
            stroke-linecap="round"
          />
        </svg>
        <div>
          <div class="info-card-title">Not a Git repository?</div>
          <p class="info-card-text">
            Sessions run directly in this folder when it isn't a Git repo (no worktree, review,
            or commit).
          </p>
        </div>
      </div>
      <p v-if="agents.notice" class="new-session-git-note" role="status">{{ agents.notice }}</p>
      <RepoScopePicker class="new-session-repo-scope" />
      <WorkspaceTaskPanel />

      <details class="providers-drawer">
        <summary class="providers-summary">
          <span>Providers ({{ agents.providers.filter((p) => p.enabled).length }})</span>
          <span class="providers-summary-actions">
            <button
              type="button"
              class="mini-btn"
              title="Refresh installed CLIs"
              @click.stop.prevent="agents.refreshProviders()"
            >
              ↻
            </button>
            <!-- Up when collapsed (the list opens upward), down when expanded. -->
            <svg class="providers-caret" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
              <path
                d="M4 10l4-4 4 4"
                fill="none"
                stroke="currentColor"
                stroke-width="1.75"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          </span>
        </summary>
        <div class="providers-list">
          <div v-for="p in agents.providers" :key="p.provider" class="provider-row">
            <div class="provider-row-info">
              <span class="provider-row-name">{{ providerLabel(p.provider) }}</span>
              <span class="provider-row-sub">
                {{ p.enabled ? p.billingMode : (p.disabledReason ?? 'Unavailable') }}
              </span>
            </div>
            <button
              type="button"
              class="mini-btn"
              :disabled="!p.enabled || !workspace.workspace || agents.loading"
              @click="onLaunchProvider(p)"
            >
              {{ p.transport === 'interactive-pty' && p.provider !== 'claude-terminal' ? 'Terminal' : 'Start' }}
            </button>
          </div>
        </div>
      </details>
    </div>
  </aside>
</template>

<style scoped>
.panel {
  position: relative;
  width: 270px;
  min-width: 220px;
  display: flex;
  flex-direction: column;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
}

.panel-header {
  height: 44px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 10px 0 14px;
  font-size: 11px;
  font-weight: 700;
  letter-spacing: 0.12em;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
  flex-shrink: 0;
}

.panel-tabs {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.panel-tab {
  padding: 2px 0;
  border: none;
  background: none;
  color: var(--text-muted);
  font: inherit;
  letter-spacing: inherit;
  cursor: pointer;
}

.panel-tab:hover,
.panel-tab.active {
  color: var(--text-primary);
}

.panel-tab.active {
  text-decoration: underline;
  text-underline-offset: 4px;
}

.panel-tab-sep {
  color: var(--border-strong);
}

.header-icon-btn {
  width: 26px;
  height: 26px;
  display: grid;
  place-items: center;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-secondary);
  cursor: pointer;
}

.header-icon-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.scroll-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.error-box {
  padding: 8px 10px;
  border-radius: 6px;
  border: 1px solid color-mix(in srgb, var(--danger) 50%, transparent);
  background: color-mix(in srgb, var(--danger) 12%, transparent);
  color: var(--text-primary);
  font-size: 11.5px;
  line-height: 1.4;
}

.sessions-list {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.session-group {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.session-group-head-row {
  display: flex;
  align-items: center;
  gap: 2px;
}

.group-new-btn {
  flex: none;
  display: grid;
  place-items: center;
  width: 22px;
  height: 22px;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.group-new-btn:hover {
  background: var(--bg-surface);
  color: var(--text-primary);
}

.session-group-head {
  flex: 1;
  min-width: 0;
  display: flex;
  align-items: center;
  gap: 6px;
  width: 100%;
  padding: 4px 6px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.02em;
  text-align: left;
  cursor: pointer;
}

.session-group-head:hover {
  background: var(--bg-surface);
  color: var(--text-primary);
}

.group-chevron {
  flex: none;
  transition: transform 0.12s ease;
}

.group-chevron.collapsed {
  transform: rotate(-90deg);
}

.group-pinned {
  flex: none;
  color: var(--accent);
}

.group-kind {
  flex: none;
  color: var(--text-secondary);
}

.group-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.group-badge {
  flex: none;
  padding: 0 5px;
  border-radius: 8px;
  font-size: 10px;
  font-weight: 500;
  background: var(--bg-elevated);
}

.group-badge.is-running {
  color: var(--status-running);
}

.group-badge.is-awaiting {
  color: var(--status-awaiting);
}

.group-count {
  flex: none;
  min-width: 16px;
  text-align: right;
  color: var(--text-muted);
  font-weight: 500;
}

.session-row {
  padding: 10px 10px 10px 9px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: color-mix(in srgb, var(--bg-surface) 55%, transparent);
  cursor: pointer;
  display: flex;
  align-items: flex-start;
  gap: 10px;
  transition:
    background-color 0.12s ease,
    border-color 0.12s ease,
    box-shadow 0.12s ease;
}

.session-row + .session-row {
  margin-top: 6px;
}

.session-row:hover {
  background: var(--bg-surface);
  border-color: var(--border-strong);
}

.session-row:focus-visible {
  outline: 2px solid color-mix(in srgb, var(--accent) 60%, transparent);
  outline-offset: 1px;
}

.session-row.active {
  background: color-mix(in srgb, var(--accent) 7%, var(--bg-surface));
  border-color: color-mix(in srgb, var(--accent) 70%, var(--border-subtle));
  box-shadow: 0 0 0 1px color-mix(in srgb, var(--accent) 18%, transparent);
}

.session-row.is-running:not(.active) {
  border-color: color-mix(in srgb, var(--status-running) 35%, var(--border-subtle));
}

.session-icon-tile {
  flex: none;
  width: 34px;
  height: 34px;
  display: grid;
  place-items: center;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
}

.session-body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.session-row-top {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.session-title {
  flex: 1;
  min-width: 0;
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.session-repo-tag {
  flex: none;
  max-width: 40%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  padding: 0 5px;
  border-radius: 3px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-size: 10.5px;
}

.new-session-git-note {
  margin: 4px 0 2px;
  color: var(--text-secondary);
  font-size: 11px;
  line-height: 1.4;
}

.new-session-repo-scope {
  margin: 4px 0 2px;
}

.session-row-end {
  flex: none;
  align-self: center;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  min-width: 18px;
  justify-content: flex-end;
}

.session-row .agent-status-dot {
  width: 9px;
  height: 9px;
}

.session-row .agent-status-dot.is-running {
  box-shadow: 0 0 8px 1px color-mix(in srgb, var(--status-running) 55%, transparent);
}

.session-state.is-running {
  color: var(--status-running);
}

.session-state.is-awaiting {
  color: var(--status-awaiting);
}

.session-state.is-completed {
  color: var(--status-completed);
}

.session-state.is-failed {
  color: var(--status-failed);
}

.row-pin-btn {
  display: none;
  width: 18px;
  height: 18px;
  padding: 0;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.row-pin-btn.pinned {
  display: grid;
  place-items: center;
  color: var(--accent);
}

.session-row:hover .row-pin-btn {
  display: grid;
  place-items: center;
}

.row-pin-btn:hover {
  background: var(--bg-hover, rgba(255, 255, 255, 0.06));
  color: var(--text-primary);
}

.row-close-btn {
  display: none;
  width: 18px;
  height: 18px;
  padding: 0;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--text-muted);
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
}

.session-row:hover .row-close-btn,
.recent-row:hover .row-close-btn {
  display: grid;
  place-items: center;
}

.session-row:hover .agent-status-dot {
  display: none;
}

.row-close-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.session-meta,
.session-branch {
  font-size: 11.5px;
  color: var(--text-secondary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.session-meta-sep {
  margin: 0 3px;
  color: var(--text-muted);
}

.session-state {
  font-weight: 500;
}

.session-branch {
  display: flex;
  align-items: center;
  gap: 4px;
  margin-top: 3px;
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}

.session-branch svg {
  flex: none;
}

.session-branch-name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.info-card {
  display: flex;
  gap: 10px;
  padding: 10px 12px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.info-card-icon {
  flex: none;
  margin-top: 1px;
  color: var(--text-secondary);
}

.info-card-title {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-primary);
}

.info-card-text {
  margin: 3px 0 0;
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--text-secondary);
}

.empty-hint {
  padding: 12px 8px;
  font-size: 12px;
  color: var(--text-muted);
  line-height: 1.45;
}

.pending-box {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding-top: 10px;
  border-top: 1px solid var(--border-subtle);
}

.inline-perm {
  padding: 8px;
  border-radius: 6px;
  background: var(--bg-surface);
  border: 1px solid color-mix(in srgb, var(--warn) 35%, var(--border-subtle));
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.perm-title {
  font-size: 11.5px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.perm-actions {
  display: flex;
  gap: 6px;
}

.recent-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding-top: 12px;
  border-top: 1px solid var(--border-subtle);
}

.section-label {
  padding: 0 4px;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.08em;
  color: var(--text-muted);
}

.recent-list {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.recent-row {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 8px;
  border-radius: 6px;
  cursor: pointer;
  color: var(--text-primary);
  opacity: 0.85;
}

.recent-row:hover {
  background: var(--bg-surface);
  color: var(--text-primary);
  opacity: 1;
}

.recent-title {
  flex: 1;
  min-width: 0;
  font-size: 12.5px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.new-session-btn {
  width: 100%;
  display: flex;
  align-items: center;
  justify-content: center;
  gap: 8px;
  padding: 10px 12px;
  border-radius: 6px;
  border: 1px solid color-mix(in srgb, var(--accent) 30%, var(--border-subtle));
  background: color-mix(in srgb, var(--accent) 9%, var(--bg-surface));
  color: var(--text-primary);
  font-size: 13px;
  font-weight: 600;
  cursor: pointer;
  transition: background-color 0.12s ease, border-color 0.12s ease;
}

.new-session-btn:hover:not(:disabled) {
  background: color-mix(in srgb, var(--accent) 15%, var(--bg-surface));
  border-color: color-mix(in srgb, var(--accent) 50%, var(--border-subtle));
}

.new-session-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.new-session-worktree-toggle {
  display: flex;
  align-items: flex-start;
  gap: 6px;
  padding: 0 2px;
  font-size: 11px;
  line-height: 1.35;
  color: var(--text-secondary);
  cursor: pointer;
}

.new-session-worktree-toggle input {
  margin: 1px 0 0;
  accent-color: var(--accent);
}

.providers-drawer {
  margin-top: auto;
  padding-top: 10px;
  border-top: 1px solid var(--border-subtle);
}

.providers-summary {
  display: flex;
  align-items: center;
  justify-content: space-between;
  list-style: none;
  cursor: pointer;
  padding: 4px;
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--text-muted);
}

.providers-summary::-webkit-details-marker {
  display: none;
}

.providers-summary-actions {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.providers-caret {
  color: var(--text-muted);
  transition: transform 140ms ease;
}

.providers-drawer[open] .providers-caret {
  transform: rotate(180deg);
}

.providers-list {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 8px;
}

.provider-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 6px 8px;
  border-radius: 6px;
  background: var(--bg-surface);
}

.provider-row-info {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.provider-row-name {
  font-size: 12px;
  font-weight: 500;
  color: var(--text-primary);
}

.provider-row-sub {
  font-size: 10.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  padding: 2px 8px;
  font-size: 11px;
  cursor: pointer;
}

.mini-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.mini-btn.allow {
  border-color: color-mix(in srgb, var(--accent) 45%, transparent);
  color: var(--accent);
}

.mini-btn:disabled {
  opacity: 0.4;
  cursor: not-allowed;
}
</style>
