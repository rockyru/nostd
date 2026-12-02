<script setup lang="ts">
import { useWorkspaceStore } from '../../stores/workspace';
import ThemeSwitch from '../../components/ThemeSwitch.vue';
import AiWorkflowCard from './AiWorkflowCard.vue';
import AiProvidersCard from './AiProvidersCard.vue';
import RuntimeBudgetCard from './RuntimeBudgetCard.vue';
import ExtensionsCard from './ExtensionsCard.vue';
import ContextIndexCard from './ContextIndexCard.vue';
import RemoteControlCard from './RemoteControlCard.vue';

const store = useWorkspaceStore();

function onEditorFontInput(ev: Event): void {
  const val = Number((ev.target as HTMLInputElement).value);
  if (!Number.isNaN(val)) {
    void store.updateSettings({ editorFontSize: Math.min(24, Math.max(10, val)) });
  }
}

function onTerminalFontInput(ev: Event): void {
  const val = Number((ev.target as HTMLInputElement).value);
  if (!Number.isNaN(val)) {
    void store.updateSettings({ terminalFontSize: Math.min(24, Math.max(10, val)) });
  }
}

function onTerminalThemeChange(ev: Event): void {
  const value = (ev.target as HTMLSelectElement).value;
  if (value === 'match' || value === 'dark' || value === 'light') {
    void store.updateSettings({ terminalTheme: value });
  }
}

function onShowTerminalChange(ev: Event): void {
  const checked = (ev.target as HTMLInputElement).checked;
  void store.updateSettings({ showTerminal: checked });
}
</script>

<template>
  <aside class="panel">
    <div class="panel-header">
      <span>SETTINGS</span>
    </div>

    <div class="scroll-body">
      <section class="section">
        <div class="section-title">APPEARANCE</div>
        <div class="theme-row">
          <span>Theme</span>
          <ThemeSwitch show-label />
        </div>

        <label class="field">
          <span>Editor Font Size ({{ store.settings.editorFontSize }}px)</span>
          <input
            type="number"
            min="10"
            max="24"
            :value="store.settings.editorFontSize"
            @change="onEditorFontInput"
          />
        </label>

        <label class="field">
          <span>Terminal Font Size ({{ store.settings.terminalFontSize }}px)</span>
          <input
            type="number"
            min="10"
            max="24"
            :value="store.settings.terminalFontSize"
            @change="onTerminalFontInput"
          />
        </label>

        <label class="field">
          <span>Terminal Theme</span>
          <select :value="store.settings.terminalTheme" @change="onTerminalThemeChange">
            <option value="match">Match app theme</option>
            <option value="dark">Always dark</option>
            <option value="light">Always light</option>
          </select>
        </label>

        <label class="checkbox-row">
          <input
            type="checkbox"
            :checked="store.settings.showTerminal"
            @change="onShowTerminalChange"
          />
          <span>Show terminal drawer</span>
        </label>
      </section>

      <section class="section">
        <div class="section-title">RECENT WORKSPACES</div>
        <div v-if="store.recentWorkspaces.length === 0" class="empty-inline">
          No recorded workspaces yet.
        </div>
        <div v-for="ws in store.recentWorkspaces" :key="ws.id" class="ws-card">
          <div class="ws-top">
            <span class="ws-name">{{ ws.name }}</span>
            <span v-if="ws.pinned" class="pin-badge">pinned</span>
          </div>
          <div class="ws-path" :title="ws.canonicalPath">{{ ws.canonicalPath }}</div>
          <div class="ws-actions">
            <button type="button" class="mini-btn" @click="store.openWorkspacePath(ws.canonicalPath)">
              Open
            </button>
            <button type="button" class="mini-btn" @click="store.pinWorkspace(ws.id, !ws.pinned)">
              {{ ws.pinned ? 'Unpin' : 'Pin' }}
            </button>
            <button type="button" class="mini-btn danger" @click="store.forgetWorkspace(ws.id)">
              Forget
            </button>
          </div>
        </div>
      </section>

      <AiWorkflowCard />
      <AiProvidersCard />
      <RuntimeBudgetCard />
      <ContextIndexCard />
      <RemoteControlCard />
      <ExtensionsCard />
    </div>
  </aside>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  width: 248px;
  min-width: 180px;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-sidebar);
  overflow: hidden;
}

.panel-header {
  display: flex;
  align-items: center;
  padding: 8px 10px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.scroll-body {
  flex: 1;
  overflow-y: auto;
}

.section {
  padding: 10px;
  border-bottom: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.section-title {
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.05em;
  color: var(--text-muted);
}

.theme-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  font-size: 11px;
  color: var(--text-secondary);
}

.field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  font-size: 11px;
  color: var(--text-secondary);
}

.field input,
.field select {
  padding: 4px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  font-size: 12px;
}

.checkbox-row {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-secondary);
}

.ws-card {
  padding: 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
}

.ws-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.ws-name {
  font-size: 12px;
  font-weight: 600;
}

.pin-badge {
  font-size: 10px;
  color: var(--accent);
}

.ws-path {
  margin-top: 2px;
  font-family: var(--font-mono);
  font-size: 10px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ws-actions {
  margin-top: 6px;
  display: flex;
  gap: 5px;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  border-radius: 3px;
  padding: 1px 6px;
  font-size: 10px;
  cursor: pointer;
}

.mini-btn:hover {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.mini-btn.danger:hover {
  border-color: var(--danger);
  color: var(--danger);
}

.empty-inline {
  font-size: 12px;
  color: var(--text-muted);
}
</style>
