<script setup lang="ts">
import { markRaw, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue';
import { Terminal } from '@xterm/xterm';
import { FitAddon } from '@xterm/addon-fit';
import '@xterm/xterm/css/xterm.css';
import type { UnlistenFn } from '@tauri-apps/api/event';
import {
  formatIpcError,
  onPtyData,
  onPtyExit,
  ptyClose,
  ptyInterrupt,
  ptyResize,
  ptySpawn,
  ptyWrite,
} from '../../ipc/client';

const props = defineProps<{
  workspacePath: string | null;
  visible: boolean;
}>();

const emit = defineEmits<{
  (e: 'close'): void;
  (e: 'state-change', label: string): void;
}>();

const hostEl = shallowRef<HTMLElement | null>(null);
const terminal = shallowRef<Terminal | null>(null);
const fitAddon = shallowRef<FitAddon | null>(null);
const sessionId = ref<string | null>(null);

let unlistenData: UnlistenFn | null = null;
let unlistenExit: UnlistenFn | null = null;
let resizeObserver: ResizeObserver | null = null;
let resizeTimer: number | null = null;

async function closeActiveSession(): Promise<void> {
  if (!sessionId.value) return;
  const sid = sessionId.value;
  sessionId.value = null;
  emit('state-change', 'closed');
  try {
    await ptyClose(sid);
  } catch {
    // Ignore already-closed sessions during teardown
  }
}

async function startSession(): Promise<void> {
  if (!props.workspacePath || !terminal.value || !fitAddon.value) return;
  await closeActiveSession();
  fitAddon.value.fit();
  const cols = Math.max(20, terminal.value.cols);
  const rows = Math.max(5, terminal.value.rows);

  try {
    const sid = await ptySpawn(cols, rows);
    sessionId.value = sid;
    emit('state-change', 'running');
  } catch (err) {
    terminal.value.writeln(`\r\n[PTY Error] ${formatIpcError(err)}`);
    emit('state-change', 'error');
  }
}

async function interruptShell(): Promise<void> {
  if (!sessionId.value) return;
  await ptyInterrupt(sessionId.value);
}

function clearTerminal(): void {
  terminal.value?.clear();
}

function handleResize(): void {
  if (!props.visible || !fitAddon.value || !terminal.value) return;
  fitAddon.value.fit();
  if (sessionId.value) {
    void ptyResize(
      sessionId.value,
      Math.max(20, terminal.value.cols),
      Math.max(5, terminal.value.rows),
    );
  }
}

onMounted(async () => {
  if (!hostEl.value) return;

  const term = markRaw(
    new Terminal({
      cursorBlink: true,
      scrollback: 2000,
      fontSize: 12,
      fontFamily: "var(--font-mono)",
      theme: {
        background: '#0e1014',
        foreground: '#e6ebf2',
        cursor: '#5b9dff',
      },
    }),
  );
  const fit = markRaw(new FitAddon());
  term.loadAddon(fit);
  term.open(hostEl.value);
  fit.fit();

  term.onData((data) => {
    if (sessionId.value) {
      void ptyWrite(sessionId.value, data);
    }
  });

  terminal.value = term;
  fitAddon.value = fit;

  unlistenData = await onPtyData((payload) => {
    if (payload.sessionId === sessionId.value) {
      terminal.value?.write(payload.data);
    }
  });

  unlistenExit = await onPtyExit((payload) => {
    if (payload.sessionId === sessionId.value) {
      sessionId.value = null;
      emit('state-change', `exited (${payload.exitCode ?? 'unknown'})`);
      terminal.value?.writeln(`\r\n[shell exited with code ${payload.exitCode ?? 'null'}]`);
    }
  });

  resizeObserver = new ResizeObserver(() => {
    if (resizeTimer !== null) {
      window.clearTimeout(resizeTimer);
    }
    resizeTimer = window.setTimeout(handleResize, 50);
  });
  resizeObserver.observe(hostEl.value);

  if (props.workspacePath) {
    await startSession();
  }
});

watch(
  () => props.workspacePath,
  async (nextPath) => {
    if (nextPath) {
      await startSession();
    } else {
      await closeActiveSession();
    }
  },
);

watch(
  () => props.visible,
  (isVisible) => {
    if (isVisible) {
      window.setTimeout(handleResize, 20);
    }
  },
);

onBeforeUnmount(() => {
  if (resizeTimer !== null) {
    window.clearTimeout(resizeTimer);
  }
  resizeObserver?.disconnect();
  unlistenData?.();
  unlistenExit?.();
  void closeActiveSession();
  terminal.value?.dispose();
  terminal.value = null;
  fitAddon.value = null;
});
</script>

<template>
  <section v-show="visible" class="terminal-panel">
    <div class="terminal-toolbar">
      <span class="title">TERMINAL</span>
      <span class="status-pill">{{ sessionId ? 'active' : 'idle' }}</span>
      <div class="actions">
        <button type="button" class="tool-btn" :disabled="!sessionId" @click="interruptShell">
          Ctrl+C
        </button>
        <button type="button" class="tool-btn" :disabled="!workspacePath" @click="startSession">
          Restart
        </button>
        <button type="button" class="tool-btn" @click="clearTerminal">Clear</button>
        <button type="button" class="tool-btn" @click="emit('close')">Hide</button>
      </div>
    </div>
    <div ref="hostEl" class="terminal-host" />
  </section>
</template>

<style scoped>
.terminal-panel {
  display: flex;
  flex-direction: column;
  height: 230px;
  min-height: 140px;
  border-top: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
}

.terminal-toolbar {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 5px 10px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  font-size: 11px;
}

.title {
  font-weight: 600;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.status-pill {
  font-size: 11px;
  color: var(--text-secondary);
  background: var(--bg-elevated);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 1px 6px;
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

.terminal-host {
  flex: 1;
  min-height: 0;
  padding: 6px 8px;
  overflow: hidden;
}
</style>
