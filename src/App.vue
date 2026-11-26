<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import FileTree from './features/explorer/FileTree.vue';
import MonacoEditor from './features/editor/MonacoEditor.vue';
import TerminalPanel from './features/terminal/TerminalPanel.vue';
import { useWorkspaceStore } from './stores/workspace';

const store = useWorkspaceStore();
const showTerminal = ref(true);
const terminalState = ref('idle');

const availableEditors = computed(() =>
  store.externalEditors.filter((editor) => editor.available),
);

onMounted(() => {
  void store.refreshExternalEditors();
});
</script>

<template>
  <div class="shell">
    <header class="topbar">
      <div class="brand">
        <span class="wordmark">nostd.</span>
        <span class="phase-tag">Phase 0A</span>
      </div>

      <button type="button" class="btn primary" @click="store.openWorkspaceFolderDialog()">
        Open Folder
      </button>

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
        v-for="editor in availableEditors"
        :key="editor.id"
        type="button"
        class="btn"
        :disabled="!store.workspace"
        @click="store.openInExternalEditor(editor.id)"
      >
        Open in {{ editor.name }}
      </button>

      <button
        type="button"
        class="btn"
        :class="{ toggled: showTerminal }"
        @click="showTerminal = !showTerminal"
      >
        Terminal
      </button>
    </header>

    <div v-if="store.errorBanner" class="error-banner">
      <span>{{ store.errorBanner }}</span>
      <button type="button" class="dismiss-btn" @click="store.clearError()">Dismiss</button>
    </div>

    <main class="workspace-main">
      <FileTree />

      <section class="center-pane">
        <div v-if="store.openTabs.length > 0" class="tabstrip">
          <div
            v-for="tab in store.openTabs"
            :key="tab.relativePath"
            class="tab"
            :class="{ active: tab.relativePath === store.activeTabPath }"
            @click="store.setActiveTab(tab.relativePath)"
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

        <div class="editor-area">
          <MonacoEditor
            v-if="store.activeTab"
            :tab="store.activeTab"
            :diff-mode="store.diffMode"
            @update:content="(val) => store.updateTabContent(store.activeTab!.relativePath, val)"
            @save="store.saveActiveTab()"
            @cursor="(line, col) => store.setCursorPosition(line, col)"
          />
          <div v-else class="empty-editor">
            <h1>nostd.</h1>
            <p>Beyond the standard — Engineering Control Plane + Monaco + Supervised PTY</p>
            <button
              v-if="!store.workspace"
              type="button"
              class="btn primary"
              @click="store.openWorkspaceFolderDialog()"
            >
              Open Project Folder
            </button>
            <p v-else class="hint">Select a file from the explorer to edit or inspect diffs.</p>
          </div>
        </div>

        <TerminalPanel
          :workspace-path="store.workspace?.canonicalPath ?? null"
          :visible="showTerminal"
          @close="showTerminal = false"
          @state-change="(label) => (terminalState = label)"
        />
      </section>
    </main>

    <footer class="statusbar">
      <span>{{ store.statusMessage }}</span>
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
  align-items: baseline;
  gap: 6px;
  margin-right: 6px;
}

.wordmark {
  font-weight: 700;
  font-size: 14px;
  letter-spacing: -0.02em;
}

.phase-tag {
  font-size: 10px;
  color: var(--accent);
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  padding: 1px 5px;
}

.workspace-pill {
  max-width: 320px;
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
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  border-radius: 5px;
  padding: 4px 10px;
  font-size: 12px;
  cursor: pointer;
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
  background: var(--accent-muted);
  border-color: var(--accent);
  color: var(--text-primary);
}

.btn.toggled {
  border-color: var(--accent);
  color: var(--accent);
}

.error-banner {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 6px 12px;
  background: rgba(224, 108, 117, 0.14);
  border-bottom: 1px solid var(--danger);
  color: #f4b6bc;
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

.center-pane {
  flex: 1;
  min-width: 0;
  min-height: 0;
  display: flex;
  flex-direction: column;
  overflow: hidden;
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
}

.empty-editor h1 {
  margin: 0;
  font-size: 28px;
  letter-spacing: -0.03em;
  color: var(--text-primary);
}

.empty-editor p {
  margin: 0;
  font-size: 13px;
}

.hint {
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
</style>
