<script setup lang="ts">
import { computed, markRaw, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import type { UnlistenFn } from '@tauri-apps/api/event';
import type { AgentProviderId, ThemeMode } from '../../ipc/types';
import { xtermTheme } from './terminalThemes';
import {
  formatIpcError,
  onPtyData,
  onPtyExit,
  ptyClose,
  ptyInterrupt,
  ptyResize,
  ptySpawn,
  ptySpawnProvider,
  ptySpawnSsh,
  ptyWrite,
} from '../../ipc/client';
import type { ProviderTerminalLaunchRequest } from '../../stores/agents';
import type { SshLaunchRequest } from '../../stores/servers';

interface TerminalTabMeta {
  id: string;
  title: string;
  sessionId: string | null;
  status: string;
  sshServerId: string | null;
  providerId: AgentProviderId | null;
  profileId: string | null;
  /**
   * Folder the shell runs in (an agent session's folder, or null for the
   * workspace root). SSH tabs have none and show in every folder.
   */
  workdir: string | null;
  /** Folder group this tab belongs to; null for SSH tabs. */
  contextKey: string | null;
}

interface TerminalRuntime {
  term: Terminal;
  fit: FitAddon;
  hostEl: HTMLElement | null;
  opened: boolean;
  resizeObserver: ResizeObserver | null;
  resizeTimer: number | null;
  pendingOutput: string[];
  flushRafId: number | null;
}

const props = defineProps<{
  workspacePath: string | null;
  /**
   * The selected agent session's folder (repository or worktree). Shells
   * open there, and each folder keeps its own tabs. Null → workspace root.
   */
  workdir?: string | null;
  /**
   * Folders of the chats that still exist. Shells for a session folder no
   * chat uses any more are closed. Omit to keep every shell.
   */
  sessionWorkdirs?: readonly (string | null | undefined)[];
  visible: boolean;
  theme: ThemeMode;
  fontSize: number;
  sshLaunchRequest?: SshLaunchRequest | null;
  providerLaunchRequest?: ProviderTerminalLaunchRequest | null;
  embedded?: boolean;
}>();

const emit = defineEmits<{
  (e: 'close'): void;
  (e: 'state-change', label: string): void;
}>();

const tabs = ref<TerminalTabMeta[]>([]);
const activeTabId = ref<string | null>(null);
const panelHeight = ref(240);
let dragStartY = 0;
let dragStartHeight = 240;

function onResizeMouseDown(ev: MouseEvent): void {
  ev.preventDefault();
  dragStartY = ev.clientY;
  dragStartHeight = panelHeight.value;
  window.addEventListener('mousemove', onResizeMouseMove);
  window.addEventListener('mouseup', onResizeMouseUp);
}

function onResizeMouseMove(ev: MouseEvent): void {
  const delta = dragStartY - ev.clientY;
  const maxH = Math.max(240, Math.floor(window.innerHeight * 0.7));
  panelHeight.value = Math.min(maxH, Math.max(120, dragStartHeight + delta));
  if (activeTabId.value) {
    resizeTab(activeTabId.value);
  }
}

function onResizeMouseUp(): void {
  window.removeEventListener('mousemove', onResizeMouseMove);
  window.removeEventListener('mouseup', onResizeMouseUp);
  if (activeTabId.value) {
    resizeTab(activeTabId.value);
  }
}

// Keep xterm.js Terminal / FitAddon instances outside Vue's reactive proxy graph.
const runtimes = new Map<string, TerminalRuntime>();
let nextTabSeq = 0;
let unlistenData: UnlistenFn | null = null;
let unlistenExit: UnlistenFn | null = null;

const activeTab = computed(
  () => tabs.value.find((t) => t.id === activeTabId.value) ?? null,
);

/** The folder new shells open in; null means the workspace root. */
const currentWorkdir = computed(() => {
  const dir = props.workdir?.trim();
  return dir && dir !== props.workspacePath ? dir : null;
});
const currentContextKey = computed(() => currentWorkdir.value ?? props.workspacePath ?? '');
/** Tabs for the current folder, plus SSH tabs (not tied to a folder). */
const visibleTabs = computed(() =>
  tabs.value.filter((t) => t.contextKey === null || t.contextKey === currentContextKey.value),
);
/** Last active tab per folder, restored when switching back. */
const lastActiveByContext = new Map<string, string>();
const folderLabel = computed(() => {
  const dir = currentWorkdir.value;
  if (!dir) return null;
  return dir.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || dir;
});


function emitSummaryState(): void {
  const runningCount = tabs.value.filter((t) => t.sessionId !== null).length;
  if (runningCount > 0) {
    emit('state-change', runningCount === 1 ? 'running (1)' : `running (${runningCount})`);
  } else if (tabs.value.length > 0) {
    emit('state-change', activeTab.value?.status ?? 'idle');
  } else {
    emit('state-change', 'idle');
  }
}

async function closeSessionForTab(tab: TerminalTabMeta): Promise<void> {
  if (!tab.sessionId) return;
  const sid = tab.sessionId;
  tab.sessionId = null;
  tab.status = 'closed';
  try {
    await ptyClose(sid);
  } catch {
    // Ignore already-closed sessions during teardown
  }
  emitSummaryState();
}

async function startSessionForTab(tabId: string): Promise<void> {
  const tab = tabs.value.find((t) => t.id === tabId);
  const rt = runtimes.get(tabId);
  if (!tab || !rt || !rt.hostEl || !rt.opened) return;
  if (!tab.sshServerId && !props.workspacePath) return;

  await closeSessionForTab(tab);
  try {
    rt.fit.fit();
  } catch {
    // FitAddon can bail while the container is still laying out.
  }
  const cols = Math.max(20, rt.term.cols);
  const rows = Math.max(5, rt.term.rows);

  try {
    const sid = tab.sshServerId
      ? await ptySpawnSsh(tab.sshServerId, cols, rows)
      : tab.providerId
        ? await ptySpawnProvider(tab.providerId, cols, rows, tab.profileId, tab.workdir)
        : await ptySpawn(cols, rows, tab.workdir);
    tab.sessionId = sid;
    tab.status = 'running';
    emitSummaryState();
  } catch (err) {
    rt.term.writeln(`\r\n[PTY Error] ${formatIpcError(err)}`);
    tab.status = 'error';
    emitSummaryState();
  }
}

function tryOpenAndStart(tabId: string): void {
  if (!props.visible) return;
  const tab = tabs.value.find((t) => t.id === tabId);
  const rt = runtimes.get(tabId);
  if (!tab || !rt || !rt.hostEl) return;
  if (rt.hostEl.clientWidth === 0 || rt.hostEl.clientHeight === 0) return;

  if (!rt.opened) {
    rt.opened = true;
    rt.term.open(rt.hostEl);
  }
  try {
    rt.fit.fit();
  } catch {
    // Ignore transient layout errors; ResizeObserver will re-fit.
  }
  if (!tab.sessionId && (tab.sshServerId || props.workspacePath)) {
    void startSessionForTab(tabId);
  }
}

function resizeTab(tabId: string): void {
  if (!props.visible || activeTabId.value !== tabId) return;
  const tab = tabs.value.find((t) => t.id === tabId);
  const rt = runtimes.get(tabId);
  if (!tab || !rt || !rt.hostEl) return;
  if (!rt.opened) {
    tryOpenAndStart(tabId);
    return;
  }
  if (rt.hostEl.clientWidth === 0 || rt.hostEl.clientHeight === 0) return;

  const prevCols = rt.term.cols;
  const prevRows = rt.term.rows;
  try {
    rt.fit.fit();
  } catch {
    return;
  }
  if (tab.sessionId && (rt.term.cols !== prevCols || rt.term.rows !== prevRows)) {
    void ptyResize(
      tab.sessionId,
      Math.max(20, rt.term.cols),
      Math.max(5, rt.term.rows),
    );
  }
}

function bindHostEl(tabId: string, el: HTMLElement | null): void {
  const rt = runtimes.get(tabId);
  if (!rt || !el || rt.hostEl === el) return;

  rt.hostEl = el;
  rt.resizeObserver = new ResizeObserver(() => {
    if (!rt.opened) {
      tryOpenAndStart(tabId);
      return;
    }
    if (rt.resizeTimer !== null) {
      window.clearTimeout(rt.resizeTimer);
    }
    rt.resizeTimer = window.setTimeout(() => resizeTab(tabId), 50);
  });
  rt.resizeObserver.observe(el);

  requestAnimationFrame(() => {
    tryOpenAndStart(tabId);
  });
}

async function createTerminalTab(options?: {
  serverId?: string;
  providerId?: AgentProviderId;
  profileId?: string | null;
  title: string;
}): Promise<void> {
  if (!options?.serverId && !props.workspacePath) return;

  nextTabSeq += 1;
  const tabId = `term-${nextTabSeq}`;
  const term = markRaw(
    new Terminal({
      cursorBlink: true,
      scrollback: 2000,
      fontSize: props.fontSize,
      fontFamily: "'SF Mono', Menlo, Monaco, 'Cascadia Mono', monospace",
      letterSpacing: 0,
      theme: xtermTheme(props.theme),
    }),
  );
  const fit = markRaw(new FitAddon());
  term.loadAddon(fit);

  term.onData((data) => {
    const current = tabs.value.find((t) => t.id === tabId);
    if (current?.sessionId) {
      void ptyWrite(current.sessionId, data);
    }
  });

  runtimes.set(tabId, {
    term,
    fit,
    hostEl: null,
    opened: false,
    resizeObserver: null,
    resizeTimer: null,
    pendingOutput: [],
    flushRafId: null,
  });

  tabs.value = [
    ...tabs.value,
    {
      id: tabId,
      title: options ? options.title : `Shell ${nextTabSeq}`,
      sessionId: null,
      status: 'starting',
      sshServerId: options?.serverId ?? null,
      providerId: options?.providerId ?? null,
      profileId: options?.profileId ?? null,
      workdir: options?.serverId ? null : currentWorkdir.value,
      contextKey: options?.serverId ? null : currentContextKey.value,
    },
  ];
  activeTabId.value = tabId;
  await nextTick();
  resizeTab(tabId);
}

async function closeTerminalTab(tabId: string): Promise<void> {
  const idx = tabs.value.findIndex((t) => t.id === tabId);
  if (idx === -1) return;
  const tab = tabs.value[idx];
  await closeSessionForTab(tab);

  const rt = runtimes.get(tabId);
  if (rt) {
    if (rt.resizeTimer !== null) {
      window.clearTimeout(rt.resizeTimer);
    }
    if (rt.flushRafId !== null) {
      cancelAnimationFrame(rt.flushRafId);
      rt.flushRafId = null;
    }
    rt.pendingOutput.length = 0;
    rt.resizeObserver?.disconnect();
    rt.term.dispose();
    runtimes.delete(tabId);
  }

  const visibleIdx = visibleTabs.value.findIndex((t) => t.id === tabId);
  tabs.value = tabs.value.filter((t) => t.id !== tabId);
  for (const [key, id] of lastActiveByContext) {
    if (id === tabId) lastActiveByContext.delete(key);
  }

  if (activeTabId.value === tabId) {
    const remaining = visibleTabs.value;
    const fallback = remaining[Math.min(Math.max(visibleIdx, 0), remaining.length - 1)] ?? null;
    activeTabId.value = fallback ? fallback.id : null;
  }
  emitSummaryState();
}

async function closeAllTabs(): Promise<void> {
  const existing = [...tabs.value];
  for (const tab of existing) {
    await closeTerminalTab(tab.id);
  }
}

function selectTab(tabId: string): void {
  activeTabId.value = tabId;
  lastActiveByContext.set(currentContextKey.value, tabId);
  window.setTimeout(() => resizeTab(tabId), 20);
}

async function interruptActiveShell(): Promise<void> {
  if (!activeTab.value?.sessionId) return;
  await ptyInterrupt(activeTab.value.sessionId);
}

async function restartActiveShell(): Promise<void> {
  if (!activeTab.value) return;
  await startSessionForTab(activeTab.value.id);
}

function clearActiveTerminal(): void {
  if (!activeTabId.value) return;
  runtimes.get(activeTabId.value)?.term.clear();
}

function flushTerminalOutput(tabId: string): void {
  const rt = runtimes.get(tabId);
  if (!rt) return;
  if (rt.flushRafId !== null) {
    cancelAnimationFrame(rt.flushRafId);
    rt.flushRafId = null;
  }
  if (rt.pendingOutput.length === 0) return;
  const chunk = rt.pendingOutput.join('');
  rt.pendingOutput.length = 0;
  rt.term.write(chunk);
}

function enqueueTerminalOutput(tabId: string, data: string): void {
  const rt = runtimes.get(tabId);
  if (!rt) return;
  rt.pendingOutput.push(data);
  if (rt.flushRafId !== null) return;
  rt.flushRafId = requestAnimationFrame(() => {
    rt.flushRafId = null;
    flushTerminalOutput(tabId);
  });
}

onMounted(async () => {
  unlistenData = await onPtyData((payload) => {
    const target = tabs.value.find((t) => t.sessionId === payload.sessionId);
    if (target) {
      enqueueTerminalOutput(target.id, payload.data);
    }
  });

  unlistenExit = await onPtyExit((payload) => {
    const target = tabs.value.find((t) => t.sessionId === payload.sessionId);
    if (target) {
      flushTerminalOutput(target.id);
      target.sessionId = null;
      target.status = `exited (${payload.exitCode ?? 'unknown'})`;
      runtimes
        .get(target.id)
        ?.term.writeln(`\r\n[shell exited with code ${payload.exitCode ?? 'null'}]`);
      emitSummaryState();
    }
  });

  if (props.visible && props.workspacePath) {
    await createTerminalTab();
  }
});

// A different workspace closes every shell. A different session folder in
// the same workspace keeps the old shells running in the background and
// shows (or opens) the shells for the new folder.
watch(
  () => [props.workspacePath, currentContextKey.value] as const,
  async ([nextPath, nextKey], [prevPath, prevKey]) => {
    if (nextPath !== prevPath) {
      lastActiveByContext.clear();
      await closeAllTabs();
      if (nextPath && props.visible) await createTerminalTab();
      return;
    }
    if (nextKey === prevKey) return;
    if (activeTabId.value && prevKey) lastActiveByContext.set(prevKey, activeTabId.value);
    const remembered = lastActiveByContext.get(nextKey);
    const target =
      visibleTabs.value.find((t) => t.id === remembered) ??
      visibleTabs.value.find((t) => t.contextKey !== null) ??
      null;
    if (target) {
      selectTab(target.id);
    } else {
      activeTabId.value = visibleTabs.value[0]?.id ?? null;
      if (nextPath && props.visible) await createTerminalTab();
    }
  },
);

// Closing a chat closes the shells that were opened for its folder (unless
// another chat still uses it). The workspace root's shells always stay.
watch(
  () => props.sessionWorkdirs,
  async (dirs) => {
    if (!dirs) return;
    const live = new Set(dirs.filter((d): d is string => !!d));
    const stale = tabs.value.filter(
      (t) =>
        t.contextKey !== null &&
        t.workdir !== null &&
        !live.has(t.workdir) &&
        t.contextKey !== currentContextKey.value,
    );
    for (const tab of stale) {
      lastActiveByContext.delete(tab.contextKey!);
      await closeTerminalTab(tab.id);
    }
  },
);

watch(
  () => props.visible,
  (isVisible) => {
    if (!isVisible) return;
    if (visibleTabs.value.length === 0 && props.workspacePath) {
      void createTerminalTab();
      return;
    }
    if (activeTabId.value) {
      const id = activeTabId.value;
      requestAnimationFrame(() => {
        tryOpenAndStart(id);
        resizeTab(id);
      });
    }
  },
  { flush: 'post' },
);

watch(
  () => props.theme,
  (nextTheme) => {
    const palette = xtermTheme(nextTheme);
    for (const rt of runtimes.values()) {
      rt.term.options.theme = palette;
    }
  },
);

watch(
  () => props.fontSize,
  (nextSize) => {
    for (const [id, rt] of runtimes.entries()) {
      rt.term.options.fontSize = nextSize;
      resizeTab(id);
    }
  },
);

watch(
  () => props.sshLaunchRequest?.seq,
  async () => {
    if (props.sshLaunchRequest) {
      await createTerminalTab({
        serverId: props.sshLaunchRequest.serverId,
        title: props.sshLaunchRequest.title,
      });
    }
  },
);

watch(
  () => props.providerLaunchRequest?.seq,
  async () => {
    if (props.providerLaunchRequest) {
      await createTerminalTab({
        providerId: props.providerLaunchRequest.provider,
        profileId: props.providerLaunchRequest.profileId ?? null,
        title: props.providerLaunchRequest.title,
      });
    }
  },
);

onBeforeUnmount(() => {
  window.removeEventListener('mousemove', onResizeMouseMove);
  window.removeEventListener('mouseup', onResizeMouseUp);
  unlistenData?.();
  unlistenExit?.();
  void closeAllTabs();
});
</script>

<template>
  <section
    v-show="visible"
    class="terminal-panel"
    :class="{ embedded }"
    :style="embedded ? undefined : { height: `${panelHeight}px` }"
  >
    <div
      v-if="!embedded"
      class="terminal-resizer"
      title="Drag to resize terminal"
      @mousedown="onResizeMouseDown"
    />
    <div class="terminal-toolbar">
      <span v-if="!embedded" class="title">TERMINAL</span>

      <div class="term-tabs">
        <span
          v-if="folderLabel"
          class="term-folder"
          data-testid="terminal-folder"
          :title="`Shells open in ${currentWorkdir}`"
        >
          {{ folderLabel }}
        </span>
        <div
          v-for="tab in visibleTabs"
          :key="tab.id"
          class="term-tab"
          :class="{ active: tab.id === activeTabId }"
          @click="selectTab(tab.id)"
        >
          <span>{{ tab.title }}</span>
          <span class="dot" :class="{ on: tab.sessionId !== null }">●</span>
          <button
            type="button"
            class="close-term-btn"
            aria-label="Close terminal tab"
            @click.stop="closeTerminalTab(tab.id)"
          >
            ×
          </button>
        </div>
        <button
          type="button"
          class="tool-btn"
          :disabled="!workspacePath"
          @click="createTerminalTab()"
        >
          + New
        </button>
      </div>

      <div class="actions">
        <button
          type="button"
          class="tool-btn"
          :disabled="!activeTab?.sessionId"
          @click="interruptActiveShell"
        >
          Ctrl+C
        </button>
        <button
          type="button"
          class="tool-btn"
          :disabled="!activeTab || (!workspacePath && !activeTab.sshServerId)"
          @click="restartActiveShell"
        >
          Restart
        </button>
        <button
          type="button"
          class="tool-btn"
          :disabled="!activeTab"
          @click="clearActiveTerminal"
        >
          Clear
        </button>
        <button v-if="!embedded" type="button" class="tool-btn" @click="emit('close')">Hide</button>
      </div>
    </div>

    <div class="terminal-hosts">
      <div v-if="visibleTabs.length === 0" class="empty-terminal">
        {{ workspacePath ? 'Click + New to open a terminal session.' : 'Open a workspace to launch a terminal.' }}
      </div>
      <div
        v-for="tab in tabs"
        v-show="tab.id === activeTabId"
        :key="tab.id"
        :ref="(el) => bindHostEl(tab.id, el as HTMLElement | null)"
        class="terminal-host"
      />
    </div>
  </section>
</template>

<style scoped>
.terminal-panel {
  position: relative;
  flex-shrink: 0;
  display: flex;
  flex-direction: column;
  min-height: 120px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
}

.terminal-panel.embedded {
  flex: 1;
  height: 100%;
  min-height: 0;
  border-top: none;
}

.terminal-panel.embedded .terminal-toolbar {
  flex-wrap: wrap;
  gap: 6px;
  padding: 6px 10px;
}

.terminal-panel.embedded .actions {
  margin-left: 0;
}

.terminal-resizer {
  height: 5px;
  margin-top: -2px;
  cursor: ns-resize;
  background: transparent;
  transition: background-color 120ms ease;
}

.terminal-resizer:hover {
  background: var(--accent);
}

.terminal-toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 5px 10px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  font-size: 11px;
  flex-shrink: 0;
}

.title {
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.term-folder {
  flex-shrink: 0;
  max-width: 180px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  padding: 2px 8px;
  border-radius: 4px;
  background: var(--bg-hover);
  color: var(--text-secondary);
  font-size: 11px;
}

.term-tabs {
  display: flex;
  align-items: center;
  gap: 4px;
  overflow-x: auto;
}

.term-tab {
  display: flex;
  align-items: center;
  gap: 5px;
  padding: 2px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  cursor: pointer;
  user-select: none;
  white-space: nowrap;
  flex-shrink: 0;
}

.term-tab.active {
  background: var(--accent-muted);
  border-color: transparent;
  color: var(--text-primary);
}

.dot {
  font-size: 8px;
  color: var(--text-muted);
}

.dot.on {
  color: var(--ok);
}

.close-term-btn {
  border: 0;
  background: transparent;
  padding: 0 2px;
  cursor: pointer;
  color: var(--text-muted);
  font-size: 13px;
  line-height: 1;
}

.close-term-btn:hover {
  color: var(--text-primary);
}

.actions {
  margin-left: auto;
  display: flex;
  gap: 6px;
}

.tool-btn {
  border: 1px solid var(--border-subtle);
  background: var(--bg-elevated);
  border-radius: 4px;
  padding: 2px 8px;
  font-size: 11px;
  cursor: pointer;
}

.tool-btn:hover:not(:disabled) {
  background: var(--bg-hover);
  border-color: var(--border-strong);
}

.tool-btn:disabled {
  opacity: 0.45;
  cursor: default;
}

.terminal-hosts {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow: hidden;
  /* Padding lives on the container, not the xterm host: FitAddon measures the
     host's computed height (border-box) and would otherwise overshoot rows,
     clipping the last line flush against the bottom edge. */
  padding: 6px 8px 10px;
}

.terminal-host {
  width: 100%;
  height: 100%;
}

.empty-terminal {
  padding: 14px;
  font-size: 12px;
  color: var(--text-muted);
}
</style>
