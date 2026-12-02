<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type { UnlistenFn } from '@tauri-apps/api/event';
import FileTree from './features/explorer/FileTree.vue';
import SearchPanel from './features/search/SearchPanel.vue';
import GitPanel from './features/git/GitPanel.vue';
import AgentsPanel from './features/agents/AgentsPanel.vue';
import AgentDashboard from './features/agents/AgentDashboard.vue';
import OpsPanel from './features/ops/OpsPanel.vue';
import OpsWorkspace from './features/ops/OpsWorkspace.vue';
import SettingsDialog from './features/settings/SettingsDialog.vue';
import { openSettings, settingsOpen } from './utils/settingsDialog';
import LocalPreviewPane from './features/preview/LocalPreviewPane.vue';
import MonacoEditor from './features/editor/MonacoEditor.vue';
import TerminalPanel from './features/terminal/TerminalPanel.vue';
import { resolveTerminalTheme } from './features/terminal/terminalThemes';
import FilePreview from './components/FilePreview.vue';
import MediaViewer from './components/MediaViewer.vue';
import { fileOpenKind, hasFilePreview } from './utils/fileKind';
import CommandPalette, { type PaletteCommand } from './components/CommandPalette.vue';
import ConfirmDialog from './components/ConfirmDialog.vue';
import NostdLogo from './components/NostdLogo.vue';
import RailIcon from './components/RailIcon.vue';
import ThemeSwitch from './components/ThemeSwitch.vue';
import ModeSwitcher from './components/ModeSwitcher.vue';
import WorkspaceSwitcher from './components/WorkspaceSwitcher.vue';
import AgentProviderPicker from './components/AgentProviderPicker.vue';
import AgentSessionMenu from './components/AgentSessionMenu.vue';
import ProviderIcon from './components/ProviderIcon.vue';
import { requestConfirm } from './utils/confirm';
import { onWorkspaceFsChanged } from './ipc/client';
import type { SidebarPanelId } from './ipc/types';
import { useAgentsStore } from './stores/agents';
import { useReviewStore } from './stores/review';
import { formatSeveritySummary, reviewMarkersForFile } from './utils/codeReview';
import { useGitHubStore } from './stores/github';
import { useOpsStore } from './stores/ops';
import { useServersStore } from './stores/servers';
import { resolveSessionStatus } from './utils/sessionStatus';
import { useWorkspaceStore, type AppMode } from './stores/workspace';
import { isChatProvider } from './features/agents/providerInstall';

const store = useWorkspaceStore();
const reviewStore = useReviewStore();
const activeReviewFindings = computed(() => {
  const tab = store.activeTab;
  if (!tab) return [];
  const all = reviewStore.editorFindings(store.workspace?.canonicalPath ?? null);
  const markers = reviewMarkersForFile(all, tab.relativePath);
  return all.filter((f) => markers.some((m) => m.id === f.id));
});
const activeReviewMarkers = computed(() =>
  store.activeTab ? reviewMarkersForFile(activeReviewFindings.value, store.activeTab.relativePath) : [],
);
const serversStore = useServersStore();
const githubStore = useGitHubStore();
const agentsStore = useAgentsStore();
const opsStore = useOpsStore();
const terminalState = ref('idle');
const showPreview = ref(false);
const showCommandPalette = ref(false);
const showRightAiPanel = ref(true);
const rightAiWidth = ref(400);
const sidebarCollapsed = ref(false);
const sidebarWidth = ref(260);
const splitEditorWidth = ref(520);
let unlistenFs: UnlistenFn | null = null;
let activeResizeCleanup: (() => void) | null = null;

const localModeFallback = ref<AppMode>('editor');
const currentMode = computed<AppMode>(() => store.mode ?? localModeFallback.value);

function beginDragResize(
  startX: number,
  initialWidth: number,
  direction: 1 | -1,
  minWidth: number,
  maxWidth: number,
  applyWidth: (next: number) => void,
): void {
  activeResizeCleanup?.();
  const onMove = (ev: MouseEvent) => {
    const delta = (ev.clientX - startX) * direction;
    applyWidth(Math.max(minWidth, Math.min(maxWidth, initialWidth + delta)));
  };
  const onUp = () => {
    window.removeEventListener('mousemove', onMove);
    window.removeEventListener('mouseup', onUp);
    activeResizeCleanup = null;
  };
  window.addEventListener('mousemove', onMove);
  window.addEventListener('mouseup', onUp);
  activeResizeCleanup = onUp;
}

function startSidebarResize(ev: MouseEvent): void {
  ev.preventDefault();
  beginDragResize(ev.clientX, sidebarWidth.value, 1, 180, 520, (w) => {
    sidebarWidth.value = w;
  });
}

function startSplitEditorResize(ev: MouseEvent): void {
  ev.preventDefault();
  beginDragResize(ev.clientX, splitEditorWidth.value, -1, 260, 960, (w) => {
    splitEditorWidth.value = w;
  });
}

function startRightAiResize(ev: MouseEvent): void {
  ev.preventDefault();
  beginDragResize(ev.clientX, rightAiWidth.value, -1, 320, 640, (w) => {
    rightAiWidth.value = w;
  });
}

const WORKSPACE_LAYOUT_KEY = 'nostd:workspaceLayout:v1';

interface WorkspaceLayoutMemory {
  sidebarByMode: Partial<Record<AppMode, SidebarPanelId>>;
  collapsedByMode: Partial<Record<AppMode, boolean>>;
}

function defaultSidebarForMode(mode: AppMode): SidebarPanelId {
  if (mode === 'agents') return 'agents';
  if (mode === 'ops') return 'servers';
  return 'explorer';
}

function loadWorkspaceLayouts(): Record<string, WorkspaceLayoutMemory> {
  try {
    const raw = localStorage.getItem(WORKSPACE_LAYOUT_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as unknown;
    if (parsed && typeof parsed === 'object') {
      return parsed as Record<string, WorkspaceLayoutMemory>;
    }
  } catch {
    // Non-fatal in headless tests
  }
  return {};
}

function saveWorkspaceLayouts(all: Record<string, WorkspaceLayoutMemory>): void {
  try {
    localStorage.setItem(WORKSPACE_LAYOUT_KEY, JSON.stringify(all));
  } catch {
    // Non-fatal in headless tests
  }
}

function layoutWorkspaceKey(): string {
  return store.workspace?.canonicalPath ?? '__default__';
}

function rememberSidebarForMode(
  mode: AppMode,
  panel: SidebarPanelId,
  collapsed: boolean,
): void {
  const all = loadWorkspaceLayouts();
  const key = layoutWorkspaceKey();
  const prev = all[key] ?? { sidebarByMode: {}, collapsedByMode: {} };
  all[key] = {
    sidebarByMode: { ...prev.sidebarByMode, [mode]: panel },
    collapsedByMode: { ...prev.collapsedByMode, [mode]: collapsed },
  };
  saveWorkspaceLayouts(all);
}

function recallSidebarForMode(mode: AppMode): {
  panel: SidebarPanelId;
  collapsed: boolean;
} {
  const all = loadWorkspaceLayouts();
  const entry = all[layoutWorkspaceKey()];
  // Settings moved to a dialog; an old remembered 'settings' panel falls back.
  const saved = entry?.sidebarByMode?.[mode];
  const remembered = saved === 'settings' ? undefined : saved;
  const collapsed = entry?.collapsedByMode?.[mode] ?? false;
  return {
    panel: remembered ?? defaultSidebarForMode(mode),
    collapsed,
  };
}

function applyAppModeState(mode: AppMode): void {
  localModeFallback.value = mode;
  store.setMode?.(mode);
}

function switchMode(mode: AppMode, keepCurrentSidebar = false): void {
  const prevMode = currentMode.value;
  if (prevMode !== mode) {
    rememberSidebarForMode(prevMode, store.settings.sidebarPanel, sidebarCollapsed.value);
  }
  applyAppModeState(mode);

  const recalled = recallSidebarForMode(mode);
  if (!keepCurrentSidebar && prevMode !== mode) {
    sidebarCollapsed.value = recalled.collapsed;
    if (store.settings.sidebarPanel !== recalled.panel) {
      store.setSidebarPanel(recalled.panel);
    }
  }

  if (mode === 'editor') {
    agentsStore.showDashboard = false;
    agentsStore.splitEditor = false;
    serversStore.closeDashboard();
    githubStore.closeDashboard();
    if (
      store.settings.sidebarPanel === 'agents' ||
      store.settings.sidebarPanel === 'servers' ||
      store.settings.sidebarPanel === 'github'
    ) {
      store.setSidebarPanel('explorer');
    }
    return;
  }

  if (mode === 'agents') {
    serversStore.closeDashboard();
    githubStore.closeDashboard();
    agentsStore.showDashboard = true;
    if (
      store.settings.sidebarPanel === 'servers' ||
      store.settings.sidebarPanel === 'github'
    ) {
      store.setSidebarPanel('agents');
    }
    return;
  }

  // mode === 'ops'
  agentsStore.showDashboard = false;
  agentsStore.splitEditor = false;
  if (
    store.settings.sidebarPanel !== 'servers' &&
    store.settings.sidebarPanel !== 'github'
  ) {
    store.setSidebarPanel('servers');
  }
  // The Ops sidebar (ops store) decides which module is shown.
}

function openOpsSection(section: 'servers' | 'github'): void {
  sidebarCollapsed.value = false;
  opsStore.openModule(section === 'github' ? 'pulls' : 'servers');
  store.setSidebarPanel(section);
  rememberSidebarForMode('ops', section, false);
  switchMode('ops', true);
}

function syncModeForSidebarPanel(panel: SidebarPanelId): void {
  if (panel === 'agents') {
    switchMode('agents', true);
  } else if (panel === 'servers' || panel === 'github') {
    applyAppModeState('ops');
    agentsStore.showDashboard = false;
    agentsStore.splitEditor = false;
  } else if (
    (panel === 'explorer' || panel === 'search' || panel === 'git') &&
    currentMode.value === 'ops'
  ) {
    switchMode('editor', true);
  }
  rememberSidebarForMode(currentMode.value, panel, sidebarCollapsed.value);
}

function toggleSidebarPanel(panel: SidebarPanelId): void {
  if (store.settings.sidebarPanel === panel) {
    sidebarCollapsed.value = !sidebarCollapsed.value;
    if (!sidebarCollapsed.value) {
      syncModeForSidebarPanel(panel);
    } else {
      rememberSidebarForMode(currentMode.value, panel, true);
    }
    return;
  }
  sidebarCollapsed.value = false;
  store.setSidebarPanel(panel);
  syncModeForSidebarPanel(panel);
}

const isPreviewableFile = computed(() => hasFilePreview(store.activeTab?.name ?? ''));
/** Image, PDF and unsupported-binary tabs use the media viewer, not Monaco. */
const activeIsViewerTab = computed(() => !!store.activeTab?.view && store.activeTab.view !== 'text');
const activeIsHtml = computed(
  () => !activeIsViewerTab.value && fileOpenKind(store.activeTab?.name ?? '') === 'html',
);

/** Global indicator for agents working in the background, from any workspace. */
const topbarAgentStatus = computed(() => {
  const live = agentsStore.sessions.filter((sess) => sess.state !== 'closed');
  const statuses = live.map((sess) =>
    resolveSessionStatus({
      state: sess.state,
      promptInFlight: agentsStore.isTurnRunning(sess.id),
      hasPendingPermission: agentsStore.pendingPermissions.some((p) => p.sessionId === sess.id),
      finishedUnseen: agentsStore.isFinishedUnseen(sess.id),
    }),
  );
  const count = (kind: string) => statuses.filter((st) => st.kind === kind).length;
  // Distinct providers with live sessions (active session first), else the preferred one.
  const providerIds = [
    ...new Set(
      [agentsStore.activeSession, ...live]
        .filter((sess): sess is NonNullable<typeof sess> => Boolean(sess))
        .map((sess) => sess.provider),
    ),
  ].slice(0, 3);
  const awaiting = count('awaiting');
  const running = count('running');
  const failed = count('failed');
  const completed = count('completed');
  if (live.length === 0) {
    const anyProvider = agentsStore.providers.some((p) => isChatProvider(p) && p.enabled);
    return {
      label: 'No agents running',
      detail: anyProvider ? 'Start one from Agents' : 'No agent CLI installed',
      tone: 'idle',
      providers: anyProvider ? [agentsStore.preferredProvider] : [],
    };
  }
  const parts: string[] = [];
  if (running) parts.push(`${running} running`);
  if (awaiting) parts.push(`${awaiting} need${awaiting === 1 ? 's' : ''} you`);
  if (completed) parts.push(`${completed} finished`);
  if (failed) parts.push(`${failed} failed`);
  return {
    label: `${live.length} agent${live.length === 1 ? '' : 's'}`,
    detail: parts.length > 0 ? parts.join(' · ') : 'all ready',
    tone: awaiting ? 'awaiting' : failed ? 'failed' : running ? 'running' : completed ? 'completed' : 'ready',
    providers: providerIds,
  };
});

function selectAiChatTab(): void {
  switchMode('agents');
}

async function closeTabWithConfirm(relativePath: string, dirty: boolean): Promise<void> {
  if (dirty) {
    const ok = await requestConfirm({
      title: 'Close unsaved file',
      message: `"${relativePath}" has unsaved changes. Discard changes and close?`,
      confirmLabel: 'Discard & Close',
      danger: true,
    });
    if (!ok) return;
  }
  await store.closeTab(relativePath);
}

function selectEditorTab(relativePath: string): void {
  if (
    currentMode.value === 'ops' ||
    (currentMode.value === 'agents' && !agentsStore.splitEditor)
  ) {
    switchMode('editor');
  }
  store.setActiveTab(relativePath);
}

/**
 * In Agents mode the terminal follows the selected chat: its shells open in
 * that session's folder (repository or worktree). Elsewhere it uses the
 * workspace root.
 */
const terminalWorkdir = computed(() =>
  currentMode.value === 'agents' ? (agentsStore.activeSession?.workdir ?? null) : null,
);

/** Folders of the open chats; the terminal closes shells of chats that are gone. */
const sessionWorkdirs = computed(() => agentsStore.sessions.map((s) => s.workdir));

const availableEditors = computed(() =>
  store.externalEditors.filter((editor) => editor.available),
);

const railItems: Array<{ id: SidebarPanelId; label: string; short: string }> = [
  { id: 'explorer', label: 'Explorer', short: 'Files' },
  { id: 'search', label: 'Search', short: 'Find' },
  { id: 'git', label: 'Source Control', short: 'Git' },
  { id: 'agents', label: 'AI Agents', short: 'AI' },
  { id: 'servers', label: 'Operations', short: 'Ops' },
  { id: 'settings', label: 'Settings', short: 'Prefs' },
];

function onWorkspaceSwitched(): void {
  serversStore.closeDashboard();
  githubStore.closeDashboard();
}

function toggleTerminalDrawer(): void {
  void store.updateSettings({ showTerminal: !store.settings.showTerminal });
}

const paletteCommands = computed<PaletteCommand[]>(() => {
  const cmds: PaletteCommand[] = [
    {
      id: 'app.settings',
      category: 'App',
      label: 'Open Settings',
      shortcut: '⌘,',
      run: () => openSettings(),
    },
    {
      id: 'mode.editor',
      category: 'Mode',
      label: 'Switch to Editor Mode',
      shortcut: '⌘1',
      run: () => switchMode('editor'),
    },
    {
      id: 'mode.agents',
      category: 'Mode',
      label: 'Switch to Agents Mode',
      shortcut: '⌘2',
      run: () => switchMode('agents'),
    },
    {
      id: 'mode.ops',
      category: 'Mode',
      label: 'Switch to Ops Mode',
      shortcut: '⌘3',
      run: () => switchMode('ops'),
    },
    {
      id: 'workspace.open',
      category: 'Workspace',
      label: 'Add Repository to Workspace…',
      run: () => store.openWorkspaceFolderDialog(),
    },
    {
      id: 'editor.save',
      category: 'Editor',
      label: 'Save Active File',
      shortcut: '⌘S',
      disabled: !store.activeTab || !store.activeTab.dirty,
      run: () => store.saveActiveTab(),
    },
    {
      id: 'editor.split',
      category: 'Editor',
      label: store.secondaryTab ? 'Close Split Editor' : 'Split Editor Right',
      shortcut: '⌘\\',
      disabled: !store.activeTab,
      run: () => {
        if (currentMode.value !== 'editor') switchMode('editor');
        store.toggleSplitEditor();
      },
    },
    {
      id: 'editor.diff',
      category: 'Editor',
      label: store.diffMode ? 'Exit Diff View' : 'Toggle Diff View',
      disabled: !store.activeTab,
      run: () => {
        if (currentMode.value !== 'editor') switchMode('editor');
        store.toggleDiffMode();
      },
    },
    {
      id: 'view.ai-panel',
      category: 'View',
      label: showRightAiPanel.value ? 'Hide Right AI Side Panel' : 'Show Right AI Side Panel',
      run: () => {
        if (currentMode.value !== 'editor') switchMode('editor');
        showRightAiPanel.value = !showRightAiPanel.value;
      },
    },
    {
      id: 'view.terminal',
      category: 'View',
      label: store.settings.showTerminal ? 'Hide Terminal' : 'Show Terminal',
      shortcut: '⌃`',
      run: () => toggleTerminalDrawer(),
    },
    {
      id: 'view.preview',
      category: 'View',
      label: showPreview.value ? 'Hide Localhost Preview' : 'Show Localhost Preview',
      run: () => {
        showPreview.value = !showPreview.value;
      },
    },
    {
      id: 'view.theme',
      category: 'Appearance',
      label: `Switch Theme to ${store.settings.theme === 'dark' ? 'Light' : 'Dark'}`,
      run: () =>
        store.updateSettings({
          theme: store.settings.theme === 'dark' ? 'light' : 'dark',
        }),
    },
  ];

  for (const editor of availableEditors.value) {
    cmds.push({
      id: `external.${editor.id}`,
      category: 'External',
      label: `Open in ${editor.id === 'vs-code' ? 'VS Code' : editor.name}`,
      disabled: !store.workspace,
      run: () => store.openInExternalEditor(editor.id),
    });
  }

  for (const item of railItems) {
    cmds.push({
      id: `panel.${item.id}`,
      category: 'Sidebar',
      label: `Show ${item.label}`,
      run: () => {
        sidebarCollapsed.value = false;
        store.setSidebarPanel(item.id);
        syncModeForSidebarPanel(item.id);
      },
    });
  }

  for (const tab of store.openTabs) {
    cmds.push({
      id: `tab.${tab.relativePath}`,
      category: 'Open Tab',
      label: tab.relativePath,
      run: () => selectEditorTab(tab.relativePath),
    });
  }

  return cmds;
});

function onGlobalKeydown(ev: KeyboardEvent): void {
  const mod = ev.metaKey || ev.ctrlKey;
  const key = ev.key.toLowerCase();
  if ((mod && !ev.shiftKey && key === 'k') || (mod && ev.shiftKey && key === 'p')) {
    ev.preventDefault();
    showCommandPalette.value = !showCommandPalette.value;
    return;
  }
  if (mod && !ev.shiftKey && ev.key === ',') {
    ev.preventDefault();
    openSettings();
    return;
  }
  if (mod && !ev.shiftKey && ev.key === '1') {
    ev.preventDefault();
    switchMode('editor');
    return;
  }
  if (mod && !ev.shiftKey && ev.key === '2') {
    ev.preventDefault();
    switchMode('agents');
    return;
  }
  if (mod && !ev.shiftKey && ev.key === '3') {
    ev.preventDefault();
    switchMode('ops');
    return;
  }
  if (mod && ev.key === '\\') {
    ev.preventDefault();
    store.toggleSplitEditor();
    return;
  }
  if (ev.ctrlKey && ev.key === '`') {
    ev.preventDefault();
    toggleTerminalDrawer();
  }
}

watch(
  () => store.workspaceId,
  (wsId) => {
    void serversStore.refreshProfiles(wsId);
    void githubStore.loadWorkspaceBinding();
    githubStore.closeDashboard();
    opsStore.reset();
  },
);

watch(
  () => agentsStore.pendingProviderTerminal?.seq,
  (seq) => {
    if (seq && !store.settings.showTerminal) {
      void store.updateSettings({ showTerminal: true });
    }
  },
);

watch(
  () => store.activeTabPath,
  (nextPath) => {
    if (
      nextPath &&
      (currentMode.value === 'ops' ||
        (currentMode.value === 'agents' && !agentsStore.splitEditor))
    ) {
      switchMode('editor');
    }
  },
);

// Closing the last file in the panel beside the agent chat closes the panel,
// instead of leaving an empty welcome screen next to the chat.
watch(
  () => store.openTabs.length,
  (count) => {
    if (count === 0 && agentsStore.splitEditor) {
      agentsStore.splitEditor = false;
    }
  },
);

watch(
  () => serversStore.showDashboard,
  (open) => {
    if (open) {
      opsStore.openModule('servers');
      githubStore.closeDashboard();
      agentsStore.showDashboard = false;
      agentsStore.splitEditor = false;
      applyAppModeState('ops');
    }
  },
);

watch(
  () => githubStore.showDashboard,
  (open) => {
    if (open) {
      opsStore.openModule(
        githubStore.activeTab === 'pulls'
          ? 'pulls'
          : githubStore.activeTab === 'actions'
            ? 'actions'
            : 'deployments',
      );
      serversStore.closeDashboard();
      agentsStore.showDashboard = false;
      agentsStore.splitEditor = false;
      applyAppModeState('ops');
    }
  },
);

watch(
  () => agentsStore.showDashboard,
  (open) => {
    if (open && currentMode.value !== 'agents') {
      switchMode('agents');
    } else if (!open && currentMode.value === 'agents') {
      switchMode('editor');
    }
  },
);

watch(
  () => store.workspace?.canonicalPath,
  async (nextPath, prevPath) => {
    if (prevPath && nextPath !== prevPath) {
      // Never stop agents on a switch; they keep running in their own folders.
      agentsStore.onWorkspaceFocusChange();
    }
    // Reopen the workspace's most recent agent conversation (resumes context)
    // and recall this workspace's sidebar selection for the active mode.
    if (nextPath && nextPath !== prevPath) {
      const recalled = recallSidebarForMode(currentMode.value);
      sidebarCollapsed.value = recalled.collapsed;
      if (store.settings.sidebarPanel !== recalled.panel) {
        store.setSidebarPanel(recalled.panel);
      }
      await agentsStore.restoreLastConversation();
    }
  },
  { immediate: true },
);

watch(
  () => serversStore.pendingSshTerminal?.seq,
  (seq) => {
    if (seq && !store.settings.showTerminal) {
      void store.updateSettings({ showTerminal: true });
    }
  },
);

onMounted(async () => {
  window.addEventListener('keydown', onGlobalKeydown);
  await store.initApp();
  await Promise.allSettled([
    serversStore.refreshProfiles(store.workspaceId),
    agentsStore.refreshProviders(),
  ]);
  try {
    unlistenFs = await onWorkspaceFsChanged((payload) => {
      void store.handleFsChanged(payload);
    });
  } catch {
    // Non-fatal in headless test environments
  }
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onGlobalKeydown);
  activeResizeCleanup?.();
  unlistenFs?.();
  serversStore.disposePolling();
  agentsStore.disposeListeners();
});
</script>

<template>
  <div class="shell">
    <div class="top-search-bar" data-tauri-drag-region>
      <button
        type="button"
        class="topbar-search"
        title="Search commands, open tabs, or switch workspace (⌘K)"
        @click="showCommandPalette = true"
      >
        <RailIcon name="search" :size="13" class="topbar-search-icon" />
        <span class="topbar-search-text">
          {{ store.workspace ? `Search ${store.workspace.name} or run command…` : 'Search commands or open project…' }}
        </span>
        <kbd class="cmd-kbd">⌘K</kbd>
      </button>
    </div>

    <header class="topbar">
      <div class="topbar-left">
        <div class="brand">
          <NostdLogo :size="18" />
          <span class="wordmark">nostd.</span>
        </div>

        <WorkspaceSwitcher
          v-if="store.workspaceGroups.length > 0 || store.recentWorkspaces.length > 0"
          @switched="onWorkspaceSwitched"
        />
        <button
          v-else
          type="button"
          class="btn primary"
          @click="store.openWorkspaceFolderDialog()"
        >
          <RailIcon name="folder-open" :size="14" />
          <span>Open Folder</span>
        </button>

        <span class="topbar-sep" aria-hidden="true" />

        <button
          type="button"
          class="topbar-agent-status"
          :title="`${topbarAgentStatus.label}: ${topbarAgentStatus.detail} (open Agents)`"
          @click="switchMode('agents')"
        >
          <span class="agent-status-dot" :class="`is-${topbarAgentStatus.tone}`" aria-hidden="true" />
          <span v-if="topbarAgentStatus.providers.length" class="topbar-agent-icons" aria-hidden="true">
            <ProviderIcon
              v-for="pid in topbarAgentStatus.providers"
              :key="pid"
              :provider="pid"
              :size="14"
            />
          </span>
          <span class="topbar-agent-name">{{ topbarAgentStatus.label }}</span>
          <span class="topbar-agent-detail">{{ topbarAgentStatus.detail }}</span>
        </button>
      </div>

      <div class="topbar-center">
        <ModeSwitcher :model-value="currentMode" @select="switchMode" />
      </div>

      <div class="topbar-right">
        <AgentProviderPicker @selected="switchMode('agents')" />
        <AgentSessionMenu />

        <button
          type="button"
          class="btn icon-btn"
          :class="{ toggled: store.settings.showTerminal }"
          title="Toggle Terminal (⌃`)"
          aria-label="Toggle Terminal"
          @click="toggleTerminalDrawer"
        >
          <RailIcon name="terminal" :size="15" />
        </button>

        <ThemeSwitch />
      </div>
    </header>

    <div v-if="store.errorBanner" class="error-banner">
      <span>{{ store.errorBanner }}</span>
      <button type="button" class="dismiss-btn" @click="store.clearError()">Dismiss</button>
    </div>

    <main class="workspace-main">
      <nav class="activity-rail" aria-label="Primary sidebar">
        <button
          v-for="item in railItems"
          :key="item.id"
          type="button"
          class="rail-btn"
          :class="{
            active:
              item.id === 'settings'
                ? settingsOpen
                : !sidebarCollapsed &&
                  (store.settings.sidebarPanel === item.id ||
                    (item.id === 'servers' && store.settings.sidebarPanel === 'github')),
            'rail-bottom': item.id === 'settings',
          }"
          :title="item.label"
          :aria-label="item.label"
          @click="item.id === 'settings' ? openSettings() : toggleSidebarPanel(item.id)"
        >
          <RailIcon :name="item.id" />
        </button>
      </nav>

      <template v-if="!sidebarCollapsed">
        <div class="sidebar-shell" :style="{ width: `${sidebarWidth}px` }">
          <SearchPanel v-if="store.settings.sidebarPanel === 'search'" />
          <GitPanel v-else-if="store.settings.sidebarPanel === 'git'" />
          <AgentsPanel v-else-if="store.settings.sidebarPanel === 'agents'" />
          <OpsPanel
            v-else-if="store.settings.sidebarPanel === 'servers' || store.settings.sidebarPanel === 'github'"
          />
          <FileTree v-else />
        </div>
        <div
          class="v-resizer"
          title="Drag to resize sidebar"
          @mousedown="startSidebarResize"
        />
      </template>

      <section class="center-pane">
        <template v-if="currentMode === 'ops'">
          <OpsWorkspace />
        </template>

        <template v-else>
          <div v-if="currentMode === 'editor'" class="tabstrip">
            <div class="tabs-scroll">
              <div
                v-for="tab in store.openTabs"
                :key="tab.relativePath"
                class="tab"
                :class="{ active: tab.relativePath === store.activeTabPath }"
                @click="selectEditorTab(tab.relativePath)"
              >
                <span class="tab-name">{{ tab.name }}</span>
                <span v-if="tab.dirty" class="dirty-dot" title="Unsaved changes">●</span>
                <button
                  type="button"
                  class="close-tab"
                  aria-label="Close tab"
                  @click.stop="closeTabWithConfirm(tab.relativePath, tab.dirty)"
                >
                  ×
                </button>
              </div>
            </div>

            <div v-if="store.workspace || store.openTabs.length > 0" class="editor-actions">
              <button
                type="button"
                class="tab-action"
                :class="{ primary: store.activeTab?.dirty }"
                :disabled="!store.activeTab || !store.activeTab.dirty"
                title="Save Active File (⌘S)"
                @click="store.saveActiveTab()"
              >
                Save
              </button>
              <button
                type="button"
                class="tab-action"
                :class="{ toggled: store.diffMode }"
                :disabled="!store.activeTab"
                title="Toggle Diff View"
                @click="store.toggleDiffMode()"
              >
                {{ store.diffMode ? 'Exit Diff' : 'Diff' }}
              </button>
              <button
                type="button"
                class="tab-action"
                :class="{ toggled: !!store.secondaryTab }"
                :disabled="!store.activeTab"
                title="Split Editor Right (⌘\)"
                @click="store.toggleSplitEditor()"
              >
                Split
              </button>
              <button
                type="button"
                class="tab-action"
                :class="{ toggled: showPreview }"
                title="Toggle Localhost Preview"
                @click="showPreview = !showPreview"
              >
                Preview
              </button>
              <button
                v-if="store.workspace"
                type="button"
                class="tab-action"
                :class="{ toggled: showRightAiPanel }"
                title="Toggle Right AI Side Panel"
                @click="showRightAiPanel = !showRightAiPanel"
              >
                AI Panel
              </button>
            </div>
          </div>

          <div class="center-split">
            <AgentDashboard v-if="currentMode === 'agents'" />

            <div
              v-if="currentMode === 'agents' && agentsStore.splitEditor"
              class="v-resizer"
              title="Drag to resize split editor"
              @mousedown="startSplitEditorResize"
            />

            <div
              v-if="currentMode === 'editor' || agentsStore.splitEditor"
              class="editor-column"
              :class="{
                'split-beside-agent':
                  currentMode === 'agents' && agentsStore.splitEditor,
              }"
              :style="
                currentMode === 'agents' && agentsStore.splitEditor
                  ? { width: `${splitEditorWidth}px`, flex: '0 0 auto' }
                  : undefined
              "
            >
              <div
                v-if="currentMode === 'agents' && agentsStore.splitEditor"
                class="tabstrip split-agent-tabstrip"
                data-testid="split-agent-tabstrip"
              >
                <div class="tabs-scroll">
                  <div
                    v-for="tab in store.openTabs"
                    :key="tab.relativePath"
                    class="tab"
                    :class="{ active: tab.relativePath === store.activeTabPath }"
                    :title="tab.relativePath"
                    @click="store.setActiveTab(tab.relativePath)"
                  >
                    <span class="tab-name">{{ tab.name }}</span>
                    <span v-if="tab.dirty" class="dirty-dot" title="Unsaved changes">●</span>
                    <button
                      type="button"
                      class="close-tab"
                      :aria-label="`Close ${tab.name}`"
                      @click.stop="closeTabWithConfirm(tab.relativePath, tab.dirty)"
                    >
                      ×
                    </button>
                  </div>
                </div>
                <div class="editor-actions">
                  <button
                    type="button"
                    class="tab-action split-panel-close"
                    title="Close panel (files stay open)"
                    aria-label="Close file panel"
                    data-testid="split-agent-close"
                    @click="agentsStore.splitEditor = false"
                  >
                    <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
                      <path d="M4 4l8 8M12 4l-8 8" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
                    </svg>
                  </button>
                </div>
              </div>

              <div
                v-if="store.activeTab && (store.activeTab.externalChangeDetected || store.activeTab.recoveredFromBackup || (store.diffMode && store.activeTab.diffLabel) || activeReviewFindings.length)"
                class="editor-notices"
              >
                <div v-if="store.activeTab.externalChangeDetected" class="notice-bar warn">
                  <span>File changed on disk outside nostd.</span>
                  <div class="notice-actions">
                    <button
                      type="button"
                      class="notice-btn"
                      @click="store.reloadTabFromDisk(store.activeTab.relativePath)"
                    >
                      Reload from Disk
                    </button>
                    <button
                      type="button"
                      class="notice-btn"
                      @click="store.saveActiveTab(true)"
                    >
                      Overwrite Disk
                    </button>
                  </div>
                </div>
                <div v-if="store.activeTab.recoveredFromBackup" class="notice-bar info">
                  <span>Recovered unsaved changes from local backup.</span>
                </div>
                <div v-if="activeIsHtml" class="notice-bar info" data-testid="html-open-bar">
                  <span>HTML file</span>
                  <button
                    type="button"
                    class="notice-btn"
                    @click="store.openInBrowser(store.activeTab!.relativePath)"
                  >
                    Open in browser
                  </button>
                </div>
                <div v-if="store.diffMode && store.activeTab.diffLabel" class="notice-bar info">
                  <span>Comparing {{ store.activeTab.diffLabel }}</span>
                </div>
                <div v-if="activeReviewFindings.length" class="notice-bar info review-findings-bar">
                  <span>
                    ◈ Code review: {{ formatSeveritySummary(activeReviewFindings) }} in this file.
                    Hover the marked lines for details.
                  </span>
                  <button
                    v-for="f in activeReviewFindings.slice(0, 5)"
                    :key="f.id"
                    type="button"
                    class="notice-btn"
                    :title="f.title"
                    @click="store.openFile(store.activeTab!.relativePath, f.line ?? 1)"
                  >
                    L{{ f.line ?? 1 }}
                  </button>
                </div>
              </div>

              <div class="editor-area" :class="{ 'split-active': !!store.secondaryTab }">
                <div class="editor-pane primary-pane">
                  <MediaViewer v-if="store.activeTab && activeIsViewerTab" :tab="store.activeTab" />
                  <FilePreview
                    v-else-if="store.activeTab && isPreviewableFile && store.filePreviewMode && !store.diffMode"
                    :tab="store.activeTab"
                    @open-source="store.filePreviewMode = false"
                  />
                  <MonacoEditor
                    v-else-if="store.activeTab"
                    :tab="store.activeTab"
                    :diff-mode="store.diffMode"
                    :theme="store.settings.theme"
                    :font-size="store.settings.editorFontSize"
                    :diff-original-content="store.activeTab.diffOriginalContent"
                    :reveal-line="store.revealLine"
                    :reveal-seq="store.revealSeq"
                    :review-markers="activeReviewMarkers"
                    @update:content="(val) => store.updateTabContent(store.activeTab!.relativePath, val)"
                    @save="store.saveActiveTab()"
                    @cursor="(line, col) => store.setCursorPosition(line, col)"
                  />
                  <div v-else class="empty-editor">
                    <div class="welcome-shell">
                      <div class="welcome-hero">
                        <NostdLogo :size="36" />
                        <div>
                          <h1>nostd.</h1>
                          <p class="tagline">Beyond the standard · Local-First Engineering Control Plane</p>
                        </div>
                      </div>

                      <div class="welcome-grid">
                        <div class="welcome-top-row">
                          <div class="welcome-section">
                            <h2>Start</h2>
                            <div class="start-links">
                              <button
                                type="button"
                                class="start-link"
                                @click="store.openWorkspaceFolderDialog()"
                              >
                                <span class="start-title">Open Project Folder…</span>
                                <span class="start-hint">Browse local codebase</span>
                              </button>
                              <button
                                type="button"
                                class="start-link"
                                @click="selectAiChatTab()"
                              >
                                <span class="start-title">Open Agents Workspace…</span>
                                <span class="start-hint">Claude Code &amp; Antigravity ACP</span>
                              </button>
                              <button
                                v-if="store.workspace"
                                type="button"
                                class="start-link"
                                @click="
                                  store.pendingCreateMode = 'file';
                                  store.pendingNewFileDir = '';
                                  sidebarCollapsed = false;
                                  store.setSidebarPanel('explorer');
                                "
                              >
                                <span class="start-title">New File…</span>
                                <span class="start-hint">Create in {{ store.workspace.name }}</span>
                              </button>
                              <button
                                type="button"
                                class="start-link"
                                @click="store.updateSettings({ showTerminal: true })"
                              >
                                <span class="start-title">Open Terminal…</span>
                                <span class="start-hint">Launch supervised shell PTY</span>
                              </button>
                            </div>
                          </div>

                          <div v-if="store.recentWorkspaces.length > 0" class="welcome-section">
                            <h2>Recent</h2>
                            <div class="recent-welcome">
                              <button
                                v-for="ws in store.recentWorkspaces.slice(0, 6)"
                                :key="ws.id"
                                type="button"
                                class="recent-item"
                                @click="store.addRepositoryPath(ws.canonicalPath)"
                              >
                                <span class="recent-name">{{ ws.pinned ? '★ ' : '' }}{{ ws.name }}</span>
                                <span class="recent-path">{{ ws.canonicalPath }}</span>
                              </button>
                            </div>
                          </div>
                        </div>

                        <div class="welcome-section welcome-walkthroughs">
                          <h2>Walkthroughs</h2>
                          <div class="walkthrough-list">
                            <button type="button" class="walk-card" @click="selectAiChatTab()">
                              <div class="walk-title">Project-Aware AI Workspace</div>
                              <div class="walk-desc">
                                Use Claude Code or Antigravity ACP with searchable models, live context meter, and inline diffs.
                              </div>
                            </button>
                            <button
                              type="button"
                              class="walk-card"
                              @click="
                                sidebarCollapsed = false;
                                store.setSidebarPanel('git');
                              "
                            >
                              <div class="walk-title">Git, Worktrees &amp; GitHub</div>
                              <div class="walk-desc">
                                Inspect diffs, manage isolated branches, and check Pull Requests &amp; Actions without leaving nostd.
                              </div>
                            </button>
                            <button
                              type="button"
                              class="walk-card"
                              @click="openOpsSection('servers')"
                            >
                              <div class="walk-title">Servers &amp; Hardened SSH</div>
                              <div class="walk-desc">
                                Monitor live hosts, inspect logs safely, and open interactive SSH terminals with host-key pinning.
                              </div>
                            </button>
                            <button
                              type="button"
                              class="walk-card"
                              @click="openSettings()"
                            >
                              <div class="walk-title">Customize nostd.</div>
                              <div class="walk-desc">
                                Configure editor font size, theme, LSP diagnostics, and capability-scoped extensions.
                              </div>
                            </button>
                          </div>
                        </div>
                      </div>
                    </div>
                  </div>
                </div>

                <div v-if="store.secondaryTab" class="editor-pane secondary-pane">
                  <div class="split-header">
                    <select
                      class="split-select"
                      :value="store.secondaryTab.relativePath"
                      aria-label="Secondary editor file"
                      @change="store.setSecondaryTab(($event.target as HTMLSelectElement).value)"
                    >
                      <option
                        v-for="tab in store.openTabs"
                        :key="tab.relativePath"
                        :value="tab.relativePath"
                      >
                        {{ tab.relativePath }}
                      </option>
                    </select>
                    <button
                      type="button"
                      class="close-tab"
                      title="Close Split Editor"
                      aria-label="Close Split Editor"
                      @click="store.setSecondaryTab(null)"
                    >
                      ×
                    </button>
                  </div>
                  <div class="split-editor-host">
                    <MediaViewer
                      v-if="store.secondaryTab.view && store.secondaryTab.view !== 'text'"
                      :tab="store.secondaryTab"
                    />
                    <MonacoEditor
                      v-else
                      :tab="store.secondaryTab"
                      :diff-mode="false"
                      :theme="store.settings.theme"
                      :font-size="store.settings.editorFontSize"
                      @update:content="(val) => store.updateTabContent(store.secondaryTab!.relativePath, val)"
                      @save="store.saveActiveTab()"
                    />
                  </div>
                </div>
              </div>
            </div>

            <template v-if="currentMode === 'editor' && showRightAiPanel && store.workspace">
              <div
                class="v-resizer"
                title="Drag to resize AI panel"
                @mousedown="startRightAiResize"
              />
              <aside class="right-ai-panel" :style="{ width: `${rightAiWidth}px` }">
                <AgentDashboard compact @close="showRightAiPanel = false" />
              </aside>
            </template>
          </div>
        </template>

        <TerminalPanel
          :workspace-path="store.workspace?.canonicalPath ?? null"
          :workdir="terminalWorkdir"
          :session-workdirs="sessionWorkdirs"
          :visible="store.settings.showTerminal"
          :theme="resolveTerminalTheme(store.settings.terminalTheme, store.settings.theme)"
          :font-size="store.settings.terminalFontSize"
          :ssh-launch-request="serversStore.pendingSshTerminal"
          :provider-launch-request="agentsStore.pendingProviderTerminal"
          @close="store.updateSettings({ showTerminal: false })"
          @state-change="(label) => (terminalState = label)"
        />
      </section>

      <LocalPreviewPane v-if="showPreview" @close="showPreview = false" />
    </main>

    <footer class="statusbar">
      <span class="status-mode-pill">{{ currentMode }}</span>
      <span
        v-if="store.workspace"
        class="status-workspace"
        :title="store.workspace.canonicalPath"
      >
        {{ store.workspace.canonicalPath }}
      </span>
      <span v-else>{{ store.statusMessage }}</span>
      <span v-if="store.gitSummary?.isRepo" class="git-pill">
        git: {{ store.gitSummary.branch ?? 'detached' }}{{ store.gitSummary.dirty ? ' *' : '' }}
      </span>
      <div class="spacer" />
      <span
        v-if="store.workspace && store.statusMessage && store.statusMessage !== 'Ready'"
        class="status-note"
      >
        {{ store.statusMessage }}
      </span>
      <span v-if="store.activeTab">{{ store.activeTab.language }}</span>
      <span v-if="store.activeTab">
        Ln {{ store.cursorPosition.line }}, Col {{ store.cursorPosition.column }}
      </span>
      <span>PTY: {{ terminalState }}</span>
    </footer>

    <SettingsDialog />
    <ConfirmDialog />
    <CommandPalette
      :open="showCommandPalette"
      :commands="paletteCommands"
      @close="showCommandPalette = false"
    />
  </div>
</template>

<style scoped>
.shell {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  overflow: hidden;
}

.top-search-bar {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 36px;
  padding: 0 84px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  user-select: none;
  -webkit-user-select: none;
  flex-shrink: 0;
}

.topbar {
  display: grid;
  grid-template-columns: 1fr auto 1fr;
  align-items: center;
  gap: 12px;
  padding: 6px 12px;
  min-height: 40px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  flex-shrink: 0;
}

.topbar-left {
  display: flex;
  align-items: center;
  gap: 8px;
  min-width: 0;
}

.topbar-center {
  display: flex;
  align-items: stretch;
  justify-content: center;
  align-self: stretch;
  /* Cancel the topbar's vertical padding so tab underlines sit on its bottom border. */
  margin: -6px 0;
}

.topbar-right {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  gap: 6px;
}

.topbar-sep {
  width: 1px;
  height: 16px;
  background: var(--border-subtle);
  flex-shrink: 0;
}

.topbar-agent-status {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
  padding: 2px 6px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  cursor: pointer;
}

.topbar-agent-status:hover {
  background: var(--bg-hover);
}

.topbar-agent-name {
  font-size: 12.5px;
  font-weight: 600;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 185px;
}

.topbar-agent-icons {
  display: inline-flex;
  align-items: center;
  gap: 3px;
  flex: none;
}

.topbar-agent-detail {
  font-size: 11.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 200px;
}

.topbar-search {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  width: min(480px, 52vw);
  height: 26px;
  padding: 0 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 7px;
  background: var(--bg-surface);
  color: var(--text-muted);
  font-size: 12px;
  cursor: pointer;
  transition: background-color 120ms ease, border-color 120ms ease, color 120ms ease;
}

.topbar-search:hover {
  background: var(--bg-elevated);
  border-color: var(--border-strong);
  color: var(--text-secondary);
}

.topbar-search:focus-visible {
  outline: none;
  border-color: var(--accent);
  color: var(--text-primary);
}

.topbar-search-icon {
  flex-shrink: 0;
  color: var(--text-muted);
}

.topbar-search-text {
  flex: 1;
  min-width: 0;
  text-align: left;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.cmd-kbd {
  flex-shrink: 0;
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  color: var(--text-muted);
}

.brand {
  display: flex;
  align-items: center;
  gap: 7px;
  margin-right: 4px;
}

.wordmark {
  font-weight: 700;
  font-size: 15px;
  letter-spacing: -0.045em;
  line-height: 1;
}


.spacer {
  flex: 1;
}

.btn {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  border-radius: 5px;
  padding: 4px 10px;
  font-size: 12px;
  cursor: pointer;
}

.icon-btn {
  padding: 5px 7px;
}

.btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.btn.primary {
  background: var(--brand-accent);
  border-color: var(--brand-accent);
  color: var(--on-brand);
  font-weight: 600;
}

.btn.primary:hover:not(:disabled) {
  background: var(--brand-accent);
  border-color: var(--brand-accent);
  opacity: 0.9;
}

.btn.toggled {
  background: var(--accent-muted);
  border-color: transparent;
  color: var(--text-primary);
}

.btn.toggled:hover:not(:disabled) {
  background: var(--accent-muted);
  border-color: transparent;
  opacity: 0.9;
}

.error-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 12px;
  background: var(--danger-surface);
  border-bottom: 1px solid var(--danger-surface-border);
  color: var(--on-danger-surface);
  font-size: 12px;
}

.dismiss-btn {
  border: 1px solid var(--danger-surface-border);
  color: inherit;
  background: transparent;
  border-radius: 4px;
  padding: 2px 8px;
  cursor: pointer;
  font-size: 11px;
}

.workspace-main {
  flex: 1;
  min-height: 0;
  display: flex;
  overflow: hidden;
}

.activity-rail {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: 6px;
  width: 44px;
  padding: 10px 6px;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  flex-shrink: 0;
}

.rail-btn {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 32px;
  height: 32px;
  border: 1px solid transparent;
  background: transparent;
  border-radius: 6px;
  color: var(--text-muted);
  cursor: pointer;
  transition: background-color 120ms ease, color 120ms ease, border-color 120ms ease;
}

.rail-btn.rail-bottom {
  margin-top: auto;
}

.rail-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.rail-btn.active {
  background: var(--accent-muted);
  border-color: transparent;
  color: var(--accent);
}

.center-pane {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.center-split {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  overflow: hidden;
}

.editor-column {
  flex: 1;
  min-width: 260px;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.editor-column.split-beside-agent {
  border-left: 1px solid var(--border-subtle);
}

.sidebar-shell {
  display: flex;
  flex-shrink: 0;
  min-width: 180px;
  min-height: 0;
  overflow: hidden;
  background: var(--bg-sidebar);
}

.sidebar-shell > :deep(*) {
  width: 100% !important;
  min-width: 0 !important;
  flex: 1;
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

.right-ai-panel {
  flex-shrink: 0;
  min-width: 320px;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border-left: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
}

.tabstrip {
  display: flex;
  align-items: stretch;
  min-height: 40px;
  box-sizing: border-box;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
}

.tabstrip-switcher {
  display: flex;
  align-items: center;
  flex-shrink: 0;
  padding: 6px 12px 6px 16px;
  border-right: 1px solid var(--border-subtle);
}

.tabs-scroll {
  display: flex;
  align-items: stretch;
  flex: 1;
  min-width: 0;
  overflow-x: auto;
}

.editor-actions {
  display: flex;
  align-items: center;
  gap: 4px;
  padding: 3px 8px;
  flex-shrink: 0;
  margin-left: auto;
  border-left: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
}

.tab-action {
  border: 1px solid transparent;
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  padding: 3px 8px;
  font-size: 11.5px;
  font-weight: 500;
  cursor: pointer;
}

.tab-action:hover:not(:disabled) {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.tab-action:disabled {
  opacity: 0.4;
  cursor: default;
}

.tab-action.toggled {
  background: var(--bg-elevated);
  border-color: var(--border-strong);
  color: var(--text-primary);
}

.tab-action.primary {
  background: var(--brand-accent);
  color: var(--on-brand);
  font-weight: 600;
}

.tab {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 10px;
  border-right: 1px solid var(--border-subtle);
  cursor: pointer;
  color: var(--text-secondary);
  font-size: 12px;
  user-select: none;
}

.tab.active {
  background: var(--bg-canvas);
  color: var(--text-primary);
  box-shadow: inset 0 2px 0 var(--accent);
}

.ai-tab .ai-spark {
  color: var(--accent);
  font-size: 11px;
}

.dirty-dot {
  color: var(--warn);
  font-size: 10px;
}

.close-tab {
  border: 0;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
  padding: 0 2px;
  font-size: 14px;
  line-height: 1;
}

.close-tab:hover {
  color: var(--text-primary);
}

.split-panel-close {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  padding: 4px 6px;
}

.editor-notices {
  display: flex;
  flex-direction: column;
}

.notice-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 5px 12px;
  font-size: 11px;
  border-bottom: 1px solid var(--border-subtle);
}

.notice-bar.warn {
  background: rgba(229, 181, 103, 0.14);
  color: var(--warn);
}

.notice-bar.info {
  background: var(--accent-muted);
  color: var(--text-primary);
}

.notice-actions {
  display: flex;
  gap: 6px;
}

.notice-btn {
  border: 1px solid var(--border-strong);
  background: var(--bg-elevated);
  border-radius: 4px;
  padding: 2px 8px;
  font-size: 11px;
  cursor: pointer;
}

.editor-area {
  flex: 1;
  min-height: 0;
  position: relative;
  overflow: hidden;
  display: flex;
}

.editor-pane {
  flex: 1;
  min-width: 0;
  min-height: 0;
  position: relative;
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.secondary-pane {
  border-left: 1px solid var(--border-subtle);
}

.split-header {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 4px 10px;
  background: var(--bg-surface);
  border-bottom: 1px solid var(--border-subtle);
}

.split-select {
  flex: 1;
  min-width: 0;
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  color: var(--text-primary);
  font-size: 11px;
  padding: 2px 6px;
}

.split-editor-host {
  flex: 1;
  min-height: 0;
  position: relative;
  overflow: hidden;
}

.empty-editor {
  height: 100%;
  display: flex;
  flex-direction: column;
  align-items: center;
  color: var(--text-secondary);
  padding: 28px 24px;
  overflow-y: auto;
  box-sizing: border-box;
}

.welcome-shell {
  width: 100%;
  max-width: 720px;
  margin: auto 0;
  display: flex;
  flex-direction: column;
  gap: 24px;
}

.welcome-hero {
  display: flex;
  flex-direction: row;
  align-items: center;
  justify-content: center;
  text-align: left;
  gap: 14px;
}

.welcome-hero h1 {
  margin: 0 0 4px;
  font-size: 28px;
  font-weight: 700;
  letter-spacing: -0.04em;
  line-height: 1;
  color: var(--text-primary);
}

.tagline {
  margin: 0;
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--text-muted);
  white-space: normal;
  word-break: break-word;
}

.welcome-grid {
  display: flex;
  flex-direction: column;
  gap: 24px;
}

.welcome-top-row {
  display: flex;
  flex-direction: column;
  gap: 24px;
}

.welcome-section {
  min-width: 0;
}

.welcome-walkthroughs h2 {
  text-align: center;
}

.welcome-section h2 {
  margin: 0 0 10px;
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.start-links {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.start-link {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 12px;
  background: transparent;
  border: none;
  border-radius: 6px;
  padding: 6px 8px;
  cursor: pointer;
  text-align: left;
}

.start-link:hover {
  background: var(--bg-surface);
}

.start-title {
  color: var(--accent);
  font-size: 13px;
  font-weight: 500;
}

.start-hint {
  color: var(--text-muted);
  font-size: 11px;
}

.walkthrough-list {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: 12px;
  align-items: stretch;
}

@media (max-width: 520px) {
  .walkthrough-list {
    grid-template-columns: 1fr;
  }
}

.walk-card {
  display: flex;
  flex-direction: column;
  gap: 4px;
  text-align: left;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
  padding: 12px 14px;
  cursor: pointer;
}

.walk-card:hover {
  background: var(--bg-elevated);
  border-color: var(--accent);
}

.walk-title {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.walk-desc {
  font-size: 12px;
  line-height: 1.45;
  color: var(--text-secondary);
}

.recent-welcome {
  width: 100%;
  display: flex;
  flex-direction: column;
  gap: 4px;
  text-align: left;
}

.recent-title {
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--text-muted);
}

.recent-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 7px 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  cursor: pointer;
  text-align: left;
}

.recent-item:hover {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.recent-name {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-primary);
}

.recent-path {
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-muted);
}

.statusbar {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 4px 12px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  font-size: 11px;
  color: var(--text-secondary);
}

.status-mode-pill {
  text-transform: uppercase;
  letter-spacing: 0.05em;
  font-size: 10px;
  font-weight: 600;
  color: var(--accent);
  background: var(--accent-muted);
  border-radius: 4px;
  padding: 1px 6px;
}

.status-workspace {
  max-width: 280px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-mono);
  color: var(--text-secondary);
}

.status-note {
  color: var(--text-muted);
}

.git-pill {
  font-family: var(--font-mono);
  color: var(--text-primary);
}
</style>
