<script setup lang="ts">
import { useWorkspaceStore } from '../../stores/workspace';
import ThemeSwitch from '../../components/ThemeSwitch.vue';

const store = useWorkspaceStore();

const MIN_FONT = 10;
const MAX_FONT = 24;

function clampFont(n: number): number {
  return Math.min(MAX_FONT, Math.max(MIN_FONT, Math.round(n)));
}

function setFont(key: 'editorFontSize' | 'terminalFontSize', value: number): void {
  if (Number.isNaN(value)) return;
  const next = clampFont(value);
  if (next !== store.settings[key]) void store.updateSettings({ [key]: next });
}

function onFontInput(key: 'editorFontSize' | 'terminalFontSize', ev: Event): void {
  const input = ev.target as HTMLInputElement;
  setFont(key, Number(input.value));
  input.value = String(store.settings[key]);
}

function onTerminalThemeChange(ev: Event): void {
  const value = (ev.target as HTMLSelectElement).value;
  if (value === 'match' || value === 'dark' || value === 'light') {
    void store.updateSettings({ terminalTheme: value });
  }
}

function onShowTerminalChange(ev: Event): void {
  void store.updateSettings({ showTerminal: (ev.target as HTMLInputElement).checked });
}
</script>

<template>
  <section class="section" aria-labelledby="settings-appearance">
    <div id="settings-appearance" class="section-title">Appearance</div>

    <div class="pref-row">
      <div class="pref-text">
        <span class="pref-label">Theme</span>
        <span class="pref-hint">Light or dark interface.</span>
      </div>
      <ThemeSwitch show-label />
    </div>

    <div class="pref-row">
      <div class="pref-text">
        <span id="pref-editor-font" class="pref-label">Editor font size</span>
        <span class="pref-hint">{{ MIN_FONT }}–{{ MAX_FONT }} px.</span>
      </div>
      <div class="stepper" role="group" aria-labelledby="pref-editor-font">
        <button
          type="button"
          aria-label="Smaller editor font"
          :disabled="store.settings.editorFontSize <= MIN_FONT"
          @click="setFont('editorFontSize', store.settings.editorFontSize - 1)"
        >
          −
        </button>
        <input
          type="number"
          :min="MIN_FONT"
          :max="MAX_FONT"
          aria-label="Editor font size"
          :value="store.settings.editorFontSize"
          @change="onFontInput('editorFontSize', $event)"
        />
        <button
          type="button"
          aria-label="Larger editor font"
          :disabled="store.settings.editorFontSize >= MAX_FONT"
          @click="setFont('editorFontSize', store.settings.editorFontSize + 1)"
        >
          +
        </button>
      </div>
    </div>
  </section>

  <section class="section" aria-labelledby="settings-terminal">
    <div id="settings-terminal" class="section-title">Terminal</div>

    <label class="pref-row">
      <div class="pref-text">
        <span class="pref-label">Show terminal drawer</span>
        <span class="pref-hint">Toggle anytime with Ctrl+`.</span>
      </div>
      <input
        type="checkbox"
        class="switch"
        :checked="store.settings.showTerminal"
        @change="onShowTerminalChange"
      />
    </label>

    <div class="pref-row">
      <div class="pref-text">
        <span id="pref-terminal-font" class="pref-label">Terminal font size</span>
        <span class="pref-hint">{{ MIN_FONT }}–{{ MAX_FONT }} px.</span>
      </div>
      <div class="stepper" role="group" aria-labelledby="pref-terminal-font">
        <button
          type="button"
          aria-label="Smaller terminal font"
          :disabled="store.settings.terminalFontSize <= MIN_FONT"
          @click="setFont('terminalFontSize', store.settings.terminalFontSize - 1)"
        >
          −
        </button>
        <input
          type="number"
          :min="MIN_FONT"
          :max="MAX_FONT"
          aria-label="Terminal font size"
          :value="store.settings.terminalFontSize"
          @change="onFontInput('terminalFontSize', $event)"
        />
        <button
          type="button"
          aria-label="Larger terminal font"
          :disabled="store.settings.terminalFontSize >= MAX_FONT"
          @click="setFont('terminalFontSize', store.settings.terminalFontSize + 1)"
        >
          +
        </button>
      </div>
    </div>

    <label class="pref-row">
      <div class="pref-text">
        <span class="pref-label">Terminal colours</span>
        <span class="pref-hint">Follow the app theme or keep one.</span>
      </div>
      <select :value="store.settings.terminalTheme" @change="onTerminalThemeChange">
        <option value="match">Match app theme</option>
        <option value="dark">Always dark</option>
        <option value="light">Always light</option>
      </select>
    </label>
  </section>

  <section class="section" aria-labelledby="settings-recent">
    <div id="settings-recent" class="section-title">Recent workspaces</div>
    <div v-if="store.recentWorkspaces.length === 0" class="pref-hint">
      No recorded workspaces yet.
    </div>
    <ul v-else class="ws-list">
      <li v-for="ws in store.recentWorkspaces" :key="ws.id" class="ws-row">
        <div class="ws-text">
          <span class="ws-name">
            {{ ws.name }}
            <span v-if="ws.pinned" class="pin-badge">Pinned</span>
          </span>
          <span class="ws-path" :title="ws.canonicalPath">{{ ws.canonicalPath }}</span>
        </div>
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
      </li>
    </ul>
  </section>
</template>

<style scoped>
.pref-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 16px;
  padding: 10px 0;
  border-top: 1px solid var(--border-subtle);
}

.section-title + .pref-row {
  border-top: none;
  padding-top: 4px;
}

.pref-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.pref-label {
  font-size: 12.5px;
  color: var(--text-primary);
}

.pref-hint {
  font-size: 11.5px;
  color: var(--text-muted);
}

select {
  min-width: 170px;
  padding: 5px 28px 5px 9px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-input) var(--select-caret) no-repeat right 8px center;
  color: var(--text-primary);
  font-size: 12px;
  appearance: none;
  cursor: pointer;
}

.stepper {
  display: inline-flex;
  align-items: stretch;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  overflow: hidden;
  background: var(--bg-input);
}

.stepper button {
  width: 28px;
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
}

.stepper button:hover:not(:disabled) {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.stepper button:disabled {
  opacity: 0.4;
  cursor: default;
}

.stepper input {
  width: 42px;
  border: none;
  border-left: 1px solid var(--border-subtle);
  border-right: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  text-align: center;
  appearance: textfield;
  -moz-appearance: textfield;
}

.stepper input::-webkit-inner-spin-button,
.stepper input::-webkit-outer-spin-button {
  -webkit-appearance: none;
  margin: 0;
}

.switch {
  appearance: none;
  position: relative;
  flex-shrink: 0;
  width: 32px;
  height: 18px;
  margin: 0;
  border-radius: 999px;
  background: var(--border-strong);
  cursor: pointer;
  transition: background 0.15s ease;
}

.switch::after {
  content: '';
  position: absolute;
  top: 2px;
  left: 2px;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  background: var(--text-primary);
  transition: transform 0.15s ease;
}

.switch:checked {
  background: var(--accent);
}

.switch:checked::after {
  background: var(--on-accent);
  transform: translateX(14px);
}

.switch:focus-visible,
.stepper button:focus-visible,
select:focus-visible {
  outline: 2px solid var(--accent-border);
  outline-offset: 2px;
}

.ws-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
}

.ws-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 9px 0;
  border-top: 1px solid var(--border-subtle);
}

.ws-row:first-child {
  border-top: none;
  padding-top: 2px;
}

.ws-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.ws-name {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.pin-badge {
  padding: 0 6px;
  border-radius: 999px;
  background: var(--accent-muted);
  color: var(--accent);
  font-size: 10px;
  font-weight: 500;
}

.ws-path {
  font-family: var(--font-mono);
  font-size: 10.5px;
  color: var(--text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ws-actions {
  display: flex;
  flex-shrink: 0;
  gap: 6px;
  opacity: 0.85;
}

.ws-row:hover .ws-actions,
.ws-row:focus-within .ws-actions {
  opacity: 1;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-secondary);
  border-radius: 5px;
  padding: 3px 9px;
  font-size: 11px;
  cursor: pointer;
}

.mini-btn:hover {
  background: var(--bg-hover);
  border-color: var(--border-strong);
  color: var(--text-primary);
}

.mini-btn.danger:hover {
  border-color: var(--danger);
  color: var(--danger);
}
</style>
