<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type { UnlistenFn } from '@tauri-apps/api/event';
import FileTree from './features/explorer/FileTree.vue';
import SearchPanel from './features/search/SearchPanel.vue';
import GitPanel from './features/git/GitPanel.vue';
import GitHubPanel from './features/github/GitHubPanel.vue';
import GitHubDashboard from './features/github/GitHubDashboard.vue';
import AgentsPanel from './features/agents/AgentsPanel.vue';
import AgentDashboard from './features/agents/AgentDashboard.vue';
import ServersPanel from './features/servers/ServersPanel.vue';
import ServerDashboard from './features/servers/ServerDashboard.vue';
import SettingsPanel from './features/settings/SettingsPanel.vue';
import LocalPreviewPane from './features/preview/LocalPreviewPane.vue';
import MonacoEditor from './features/editor/MonacoEditor.vue';
import TerminalPanel from './features/terminal/TerminalPanel.vue';
import FilePreview from './components/FilePreview.vue';
import CommandPalette, { type PaletteCommand } from './components/CommandPalette.vue';
import ConfirmDialog from './components/ConfirmDialog.vue';
import NostdLogo from './components/NostdLogo.vue';
import RailIcon from './components/RailIcon.vue';
import ThemeSwitch from './components/ThemeSwitch.vue';
import { requestConfirm } from './utils/confirm';
import { onWorkspaceFsChanged } from './ipc/client';
import type { SidebarPanelId } from './ipc/types';
import { useAgentsStore } from './stores/agents';
import { useGitHubStore } from './stores/github';
import { useServersStore } from './stores/servers';
import { useWorkspaceStore } from './stores/workspace';

const store = useWorkspaceStore();
const serversStore = useServersStore();
const githubStore = useGitHubStore();
const agentsStore = useAgentsStore();
const terminalState = ref('idle');
const showPreview = ref(false);
const showCommandPalette = ref(false);
const showRightAiPanel = ref(true);
const rightAiWidth = ref(360);
const sidebarCollapsed = ref(false);
const sidebarWidth = ref(260);
const splitEditorWidth = ref(520);
let unlistenFs: UnlistenFn | null = null;
let activeResizeCleanup: (() => void) | null = null;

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
  beginDragResize(ev.clientX, rightAiWidth.value, -1, 280, 720, (w) => {
    rightAiWidth.value = w;
  });
}

function toggleSidebarPanel(panel: SidebarPanelId): void {
  if (store.settings.sidebarPanel === panel) {
    sidebarCollapsed.value = !sidebarCollapsed.value;
    return;
  }
  sidebarCollapsed.value = false;
  store.setSidebarPanel(panel);
}

const isPreviewableFile = computed(() => {
  const name = store.activeTab?.name.toLowerCase() ?? '';
  return /\.(md|markdown|mdx|json|jsonc|csv|tsv)$/.test(name);
});

function selectAiChatTab(): void {
  agentsStore.splitEditor = false;
  agentsStore.showDashboard = true;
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
  if (!agentsStore.splitEditor) {
    agentsStore.showDashboard = false;
  }
  store.setActiveTab(relativePath);
}

const availableEditors = computed(() =>
  store.externalEditors.filter((editor) => editor.available),
);

const railItems: Array<{ id: SidebarPanelId; label: string; short: string }> = [
  { id: 'explorer', label: 'Explorer', short: 'Files' },
  { id: 'search', label: 'Search', short: 'Find' },
  { id: 'git', label: 'Source Control', short: 'Git' },
  { id: 'github', label: 'GitHub', short: 'GH' },
  { id: 'agents', label: 'AI Agents', short: 'AI' },
  { id: 'servers', label: 'Servers & SSH', short: 'SSH' },
  { id: 'settings', label: 'Settings', short: 'Prefs' },
];

function onSelectRecent(ev: Event): void {
  const path = (ev.target as HTMLSelectElement).value;
  if (path) {
    serversStore.closeDashboard();
    githubStore.closeDashboard();
    void store.openWorkspacePath(path);
  }
}

function toggleTerminalDrawer(): void {
  void store.updateSettings({ showTerminal: !store.settings.showTerminal });
}

const paletteCommands = computed<PaletteCommand[]>(() => {
  const cmds: PaletteCommand[] = [
    {
      id: 'workspace.open',
      category: 'Workspace',
      label: 'Open Project Folder…',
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
      run: () => store.toggleSplitEditor(),
    },
    {
      id: 'editor.diff',
      category: 'Editor',
      label: store.diffMode ? 'Exit Diff View' : 'Toggle Diff View',
      disabled: !store.activeTab,
      run: () => store.toggleDiffMode(),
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
      id: 'view.ai-chat',
      category: 'AI',
      label: agentsStore.showDashboard ? 'Hide Centered AI Chat' : 'Open Centered AI Chat',
      run: () => {
        agentsStore.showDashboard = !agentsStore.showDashboard;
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

  for (const item of railItems) {
    cmds.push({
      id: `panel.${item.id}`,
      category: 'Sidebar',
      label: `Show ${item.label}`,
      run: () => {
        sidebarCollapsed.value = false;
        store.setSidebarPanel(item.id);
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
  if (mod && ev.shiftKey && ev.key.toLowerCase() === 'p') {
    ev.preventDefault();
    showCommandPalette.value = !showCommandPalette.value;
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
    if (nextPath && agentsStore.showDashboard) {
      agentsStore.closeDashboard();
    }
    if (nextPath && serversStore.showDashboard) {
      serversStore.closeDashboard();
    }
    if (nextPath && githubStore.showDashboard) {
      githubStore.closeDashboard();
    }
  },
);

watch(
  () => serversStore.showDashboard,
  (open) => {
    if (open && githubStore.showDashboard) {
      githubStore.closeDashboard();
    }
  },
);

function recentWorkspaceLabel(ws: { name: string; canonicalPath: string; pinned: boolean }): string {
  const prefix = ws.pinned ? '★ ' : '';
  const hasDuplicateName = store.recentWorkspaces.filter((w) => w.name === ws.name).length > 1;
  if (!hasDuplicateName) {
    return `${prefix}${ws.name}`;
  }
  const parts = ws.canonicalPath.split('/').filter(Boolean);
  const parent = parts.length >= 2 ? parts[parts.length - 2] : ws.canonicalPath;
  return `${prefix}${ws.name} (${parent})`;
}

watch(
  () => githubStore.showDashboard,
  (open) => {
    if (open && serversStore.showDashboard) {
      serversStore.closeDashboard();
    }
  },
);

watch(
  () => store.settings.sidebarPanel,
  (panel) => {
    if (panel === 'agents') {
      agentsStore.showDashboard = true;
    }
  },
);

watch(
  () => store.workspace?.canonicalPath,
  async (nextPath, prevPath) => {
    if (prevPath && nextPath !== prevPath) {
      await agentsStore.resetForWorkspaceChange();
    }
    // Reopen the workspace's most recent agent conversation (resumes context).
    if (nextPath && nextPath !== prevPath) {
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
    <header class="topbar">
      <div class="brand">
        <NostdLogo :size="20" />
        <span class="wordmark">nostd.</span>
      </div>

      <button type="button" class="btn primary" @click="store.openWorkspaceFolderDialog()">
        <RailIcon name="folder-open" :size="14" />
        <span>Open Folder</span>
      </button>

      <select
        v-if="store.recentWorkspaces.length > 0"
        class="recent-select"
        :value="store.workspace?.canonicalPath ?? ''"
        aria-label="Recent workspaces"
        @change="onSelectRecent"
      >
        <option value="" disabled>Recent projects...</option>
        <option
          v-for="ws in store.recentWorkspaces"
          :key="ws.id"
          :value="ws.canonicalPath"
        >
          {{ recentWorkspaceLabel(ws) }}
        </option>
      </select>

      <div v-if="store.workspace" class="workspace-pill" :title="store.workspace.canonicalPath">
        {{ store.workspace.canonicalPath }}
      </div>

      <div class="spacer" />

      <button
        type="button"
        class="btn"
        :disabled="!store.activeTab || !store.activeTab.dirty"
        @click="store.saveActiveTab()"
      >
        Save
      </button>

      <button
        type="button"
        class="btn"
        :class="{ toggled: store.diffMode }"
        :disabled="!store.activeTab"
        @click="store.toggleDiffMode()"
      >
        {{ store.diffMode ? 'Exit Diff' : 'Diff View' }}
      </button>

      <button
        type="button"
        class="btn"
        :class="{ toggled: !!store.secondaryTab }"
        :disabled="!store.activeTab"
        title="Split Editor Right (⌘\)"
        @click="store.toggleSplitEditor()"
      >
        Split
      </button>

      <button
        type="button"
        class="btn"
        title="Command Palette (⌘⇧P)"
        @click="showCommandPalette = true"
      >
        ⌘⇧P
      </button>

      <button
        v-for="editor in availableEditors"
        :key="editor.id"
        type="button"
        class="btn"
        :disabled="!store.workspace"
        @click="store.openInExternalEditor(editor.id)"
      >
        Open in {{ editor.id === 'vs-code' ? 'VS Code' : editor.name }}
      </button>

      <button
        type="button"
        class="btn"
        :class="{ toggled: agentsStore.showDashboard }"
        title="Toggle Centered AI Chat (keeps project files on left)"
        @click="agentsStore.showDashboard = !agentsStore.showDashboard"
      >
        AI Chat
      </button>

      <button
        v-if="!agentsStore.showDashboard"
        type="button"
        class="btn"
        :class="{ toggled: showRightAiPanel }"
        title="Toggle Right AI Assistant Panel"
        @click="showRightAiPanel = !showRightAiPanel"
      >
        AI Panel
      </button>

      <button
        type="button"
        class="btn"
        :class="{ toggled: showPreview }"
        title="Toggle Localhost Preview"
        @click="showPreview = !showPreview"
      >
        Preview
      </button>

      <button
        type="button"
        class="btn icon-btn"
        :class="{ toggled: store.settings.showTerminal }"
        title="Toggle Terminal"
        aria-label="Toggle Terminal"
        @click="toggleTerminalDrawer"
      >
        <RailIcon name="terminal" :size="15" />
      </button>

      <ThemeSwitch />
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
            active: !sidebarCollapsed && store.settings.sidebarPanel === item.id,
            'rail-bottom': item.id === 'settings',
          }"
          :title="item.label"
          :aria-label="item.label"
          @click="toggleSidebarPanel(item.id)"
        >
          <RailIcon :name="item.id" />
        </button>
      </nav>

      <template v-if="!sidebarCollapsed">
        <div class="sidebar-shell" :style="{ width: `${sidebarWidth}px` }">
          <FileTree v-if="store.settings.sidebarPanel === 'explorer'" />
          <SearchPanel v-else-if="store.settings.sidebarPanel === 'search'" />
          <GitPanel v-else-if="store.settings.sidebarPanel === 'git'" />
          <GitHubPanel v-else-if="store.settings.sidebarPanel === 'github'" />
          <AgentsPanel v-else-if="store.settings.sidebarPanel === 'agents'" />
          <ServersPanel v-else-if="store.settings.sidebarPanel === 'servers'" />
          <SettingsPanel v-else />
        </div>
        <div
          class="v-resizer"
          title="Drag to resize sidebar"
          @mousedown="startSidebarResize"
        />
      </template>

      <section class="center-pane">
        <ServerDashboard v-if="serversStore.showDashboard && serversStore.selectedServer" />
        <GitHubDashboard v-else-if="githubStore.showDashboard" />
        <template v-else>
          <div
            v-if="store.workspace || store.openTabs.length > 0 || agentsStore.showDashboard"
            class="tabstrip"
          >
            <div
              class="tab ai-tab"
              :class="{ active: agentsStore.showDashboard && !agentsStore.splitEditor }"
              title="Project-aware AI Chat tab"
              @click="selectAiChatTab()"
            >
              <span class="ai-spark">✦</span>
              <span class="tab-name">
                AI Chat{{ store.workspace ? ` · ${store.workspace.name}` : '' }}
              </span>
            </div>
            <div
              v-for="tab in store.openTabs"
              :key="tab.relativePath"
              class="tab"
              :class="{
                active:
                  (!agentsStore.showDashboard || agentsStore.splitEditor) &&
                  tab.relativePath === store.activeTabPath,
              }"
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

          <div class="center-split">
            <AgentDashboard v-if="agentsStore.showDashboard" />

            <div
              v-if="agentsStore.showDashboard && agentsStore.splitEditor"
              class="v-resizer"
              title="Drag to resize split editor"
              @mousedown="startSplitEditorResize"
            />

            <div
              v-if="!agentsStore.showDashboard || agentsStore.splitEditor"
              class="editor-column"
              :style="
                agentsStore.showDashboard && agentsStore.splitEditor
                  ? { width: `${splitEditorWidth}px`, flex: '0 0 auto' }
                  : undefined
              "
            >

          <div
            v-if="store.activeTab && (store.activeTab.externalChangeDetected || store.activeTab.recoveredFromBackup || (store.diffMode && store.activeTab.diffLabel))"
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
            <div v-if="store.diffMode && store.activeTab.diffLabel" class="notice-bar info">
              <span>Comparing {{ store.activeTab.diffLabel }}</span>
            </div>
          </div>

          <div class="editor-area" :class="{ 'split-active': !!store.secondaryTab }">
            <div class="editor-pane primary-pane">
              <FilePreview
                v-if="store.activeTab && isPreviewableFile && store.filePreviewMode && !store.diffMode"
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
                          <span class="start-title">Open AI Chat…</span>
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
                          @click="store.openWorkspacePath(ws.canonicalPath)"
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
                        @click="
                          sidebarCollapsed = false;
                          store.setSidebarPanel('servers');
                        "
                      >
                        <div class="walk-title">Servers &amp; Hardened SSH</div>
                        <div class="walk-desc">
                          Monitor live hosts, inspect logs safely, and open interactive SSH terminals with host-key pinning.
                        </div>
                      </button>
                      <button
                        type="button"
                        class="walk-card"
                        @click="
                          sidebarCollapsed = false;
                          store.setSidebarPanel('settings');
                        "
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
                <MonacoEditor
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

            <template v-if="!agentsStore.showDashboard && showRightAiPanel && store.workspace">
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
          :visible="store.settings.showTerminal"
          :theme="store.settings.theme"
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
      <span>{{ store.statusMessage }}</span>
      <span v-if="store.gitSummary?.isRepo" class="git-pill">
        git: {{ store.gitSummary.branch ?? 'detached' }}{{ store.gitSummary.dirty ? ' *' : '' }}
      </span>
      <div class="spacer" />
      <span v-if="store.activeTab">{{ store.activeTab.language }}</span>
      <span v-if="store.activeTab">
        Ln {{ store.cursorPosition.line }}, Col {{ store.cursorPosition.column }}
      </span>
      <span>PTY: {{ terminalState }}</span>
    </footer>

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

.topbar {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 12px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.brand {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-right: 6px;
}

.wordmark {
  font-weight: 700;
  font-size: 16px;
  letter-spacing: -0.045em;
  line-height: 1;
}

.phase-tag {
  font-size: 10px;
  color: var(--accent);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  padding: 1px 5px;
}

.recent-select {
  max-width: 190px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  border-radius: 5px;
  padding: 4px 8px;
  font-size: 12px;
}

.workspace-pill {
  max-width: 280px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 3px 8px;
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
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
  font-weight: 600;
}

.btn.primary:hover:not(:disabled) {
  background: var(--accent);
  border-color: var(--accent);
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
  background: rgba(224, 108, 117, 0.14);
  border-bottom: 1px solid var(--danger);
  color: var(--danger);
  font-size: 12px;
}

.dismiss-btn {
  border: 1px solid var(--danger);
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
  width: 48px;
  padding: 10px 6px;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  flex-shrink: 0;
}

.rail-btn {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: center;
  width: 36px;
  height: 36px;
  border: 1px solid transparent;
  background: transparent;
  border-radius: 8px;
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
  color: var(--text-primary);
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
  border-left: 1px solid var(--border-subtle);
}

.sidebar-shell {
  display: flex;
  flex-shrink: 0;
  min-width: 180px;
  min-height: 0;
  overflow: hidden;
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
  min-width: 280px;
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
  overflow-x: auto;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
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
  gap: 14px;
  padding: 4px 12px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  font-size: 11px;
  color: var(--text-secondary);
}

.git-pill {
  font-family: var(--font-mono);
  color: var(--text-primary);
}
</style>
