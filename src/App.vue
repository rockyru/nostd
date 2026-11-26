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
import NostdLogo from './components/NostdLogo.vue';
import RailIcon from './components/RailIcon.vue';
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
const filePreviewMode = ref(false);
let unlistenFs: UnlistenFn | null = null;

const isPreviewableFile = computed(() => {
  const name = store.activeTab?.name.toLowerCase() ?? '';
  return /\.(md|markdown|mdx|json|jsonc|csv|tsv)$/.test(name);
});

function selectAiChatTab(): void {
  agentsStore.splitEditor = false;
  agentsStore.showDashboard = true;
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
  () => serversStore.pendingSshTerminal?.seq,
  (seq) => {
    if (seq && !store.settings.showTerminal) {
      void store.updateSettings({ showTerminal: true });
    }
  },
);

onMounted(async () => {
  await store.initApp();
  await serversStore.refreshProfiles(store.workspaceId);
  try {
    unlistenFs = await onWorkspaceFsChanged((payload) => {
      void store.handleFsChanged(payload);
    });
  } catch {
    // Non-fatal in headless test environments
  }
});

onBeforeUnmount(() => {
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
        <span class="phase-tag">Phase 5</span>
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
        v-if="isPreviewableFile"
        type="button"
        class="btn"
        :class="{ toggled: filePreviewMode }"
        title="Toggle Markdown / JSON / CSV Preview"
        @click="filePreviewMode = !filePreviewMode"
      >
        {{ filePreviewMode ? 'Source' : 'File Preview' }}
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
            active: store.settings.sidebarPanel === item.id,
            'rail-bottom': item.id === 'settings',
          }"
          :title="item.label"
          :aria-label="item.label"
          @click="store.setSidebarPanel(item.id)"
        >
          <RailIcon :name="item.id" />
        </button>
      </nav>

      <FileTree v-if="store.settings.sidebarPanel === 'explorer'" />
      <SearchPanel v-else-if="store.settings.sidebarPanel === 'search'" />
      <GitPanel v-else-if="store.settings.sidebarPanel === 'git'" />
      <GitHubPanel v-else-if="store.settings.sidebarPanel === 'github'" />
      <AgentsPanel v-else-if="store.settings.sidebarPanel === 'agents'" />
      <ServersPanel v-else-if="store.settings.sidebarPanel === 'servers'" />
      <SettingsPanel v-else />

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
                @click.stop="store.closeTab(tab.relativePath)"
              >
                ×
              </button>
            </div>
          </div>

          <div class="center-split">
            <AgentDashboard v-if="agentsStore.showDashboard" />

            <div
              v-if="!agentsStore.showDashboard || agentsStore.splitEditor"
              class="editor-column"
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

          <div class="editor-area">
            <FilePreview
              v-if="store.activeTab && isPreviewableFile && filePreviewMode && !store.diffMode"
              :tab="store.activeTab"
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
              <NostdLogo :size="44" />
              <h1>nostd.</h1>
              <p class="tagline">Beyond the standard.</p>
              <p>Local-First Engineering Control Plane + Monaco + Supervised PTY</p>
              <button
                v-if="!store.workspace"
                type="button"
                class="btn primary"
                @click="store.openWorkspaceFolderDialog()"
              >
                Open Project Folder
              </button>
              <p v-else class="hint">Select a file from the explorer to edit or inspect diffs.</p>

              <div
                v-if="!store.workspace && store.recentWorkspaces.length > 0"
                class="recent-welcome"
              >
                <div class="recent-title">Recent Projects</div>
                <button
                  v-for="ws in store.recentWorkspaces"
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
          </div>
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
  min-width: 320px;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border-left: 1px solid var(--border-subtle);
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
}

.empty-editor {
  height: 100%;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 10px;
  color: var(--text-secondary);
  text-align: center;
  padding: 24px;
  overflow-y: auto;
}

.empty-editor h1 {
  margin: 0;
  font-size: 36px;
  font-weight: 700;
  letter-spacing: -0.045em;
  line-height: 1;
  color: var(--text-primary);
}

.tagline {
  margin: 0;
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--text-muted);
}

.empty-editor p {
  margin: 0;
  font-size: 13px;
}

.hint {
  color: var(--text-muted);
}

.recent-welcome {
  margin-top: 12px;
  width: 100%;
  max-width: 440px;
  display: flex;
  flex-direction: column;
  gap: 6px;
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
