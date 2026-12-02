<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue';
import {
  RemoteApiError,
  answerPermission,
  canSend,
  canStop,
  getToken,
  listSessions,
  me,
  pair,
  pairingCodeFromHash,
  sessionDetail,
  setToken,
  sendPrompt,
  sortSessions,
  stateLabel,
  stopTurn,
  type RemoteDevice,
  type RemotePendingPermission,
  type RemoteSessionSummary,
} from './api';
import {
  buildTranscript,
  mergeEvents,
  mergePrompts,
  type RemoteEvent,
  type RemotePrompt,
} from './transcript';
import { renderMarkdownHtml } from '../utils/markdown';

const LIST_POLL_MS = 3000;
const SESSION_POLL_MS = 1500;

type View = 'loading' | 'pair' | 'list' | 'session';

const view = ref<View>('loading');
const device = ref<RemoteDevice | null>(null);
const error = ref<string | null>(null);
const offline = ref(false);

// Pairing
const code = ref('');
const deviceName = ref(defaultDeviceName());
const pairing = ref(false);

// Session list
const sessions = ref<RemoteSessionSummary[]>([]);

// Open session
const openId = ref<string | null>(null);
const summary = ref<RemoteSessionSummary | null>(null);
const events = ref<RemoteEvent[]>([]);
const prompts = ref<RemotePrompt[]>([]);
const pending = ref<RemotePendingPermission[]>([]);
const truncated = ref(false);
const scroller = ref<HTMLElement | null>(null);

// Control (RC-2)
const draft = ref('');
const sending = ref(false);
const stopping = ref(false);
const answering = ref<string | null>(null);
const actionError = ref<string | null>(null);
const canControl = computed(() => device.value?.scope === 'control');

let timer: ReturnType<typeof setTimeout> | null = null;
let polling = false;

const standalone = computed(
  () =>
    (typeof navigator !== 'undefined' && (navigator as Navigator & { standalone?: boolean }).standalone === true) ||
    (typeof window !== 'undefined' && window.matchMedia?.('(display-mode: standalone)').matches),
);

const idle = computed(() => {
  const s = summary.value?.state;
  return s !== 'running' && s !== 'awaiting-approval' && s !== 'canceling';
});

const transcript = computed(() => buildTranscript(events.value, prompts.value, idle.value));

const PROVIDERS: Record<string, string> = {
  'claude-terminal': 'Claude',
  codex: 'Codex',
  antigravity: 'Antigravity',
  local: 'Local',
  openrouter: 'OpenRouter',
  'openai-api': 'OpenAI API',
  'anthropic-api': 'Anthropic API',
};

function providerLabel(id: string): string {
  return PROVIDERS[id] ?? id;
}

function defaultDeviceName(): string {
  const ua = typeof navigator !== 'undefined' ? navigator.userAgent : '';
  if (/iPhone/.test(ua)) return 'iPhone';
  if (/iPad/.test(ua)) return 'iPad';
  if (/Android/.test(ua)) return 'Android phone';
  return 'Phone';
}

function markdown(text: string): string {
  return renderMarkdownHtml(text);
}

function stopTimer(): void {
  if (timer) clearTimeout(timer);
  timer = null;
}

function schedule(ms: number): void {
  stopTimer();
  if (document.visibilityState === 'hidden') return;
  timer = setTimeout(() => void tick(), ms);
}

function handleError(err: unknown): void {
  if (err instanceof RemoteApiError && err.status === 401) {
    setToken(null);
    device.value = null;
    error.value = 'This phone is no longer paired. Pair it again from the Mac.';
    view.value = 'pair';
    stopTimer();
    return;
  }
  if (err instanceof RemoteApiError && err.status === 0) {
    offline.value = true;
    return;
  }
  error.value = err instanceof Error ? err.message : String(err);
}

async function tick(): Promise<void> {
  if (polling) return;
  polling = true;
  try {
    if (view.value === 'list') {
      // The Mac can allow or remove control at any time; keep the scope fresh.
      const [list, self] = await Promise.all([listSessions(), me()]);
      sessions.value = sortSessions(list);
      device.value = self;
      offline.value = false;
      schedule(LIST_POLL_MS);
    } else if (view.value === 'session' && openId.value) {
      await pollSession();
      offline.value = false;
      schedule(SESSION_POLL_MS);
    }
  } catch (err) {
    handleError(err);
    if (view.value === 'session' && err instanceof RemoteApiError && err.status === 404) {
      error.value = 'That session has ended.';
      backToList();
      return;
    }
    if (view.value !== 'pair') schedule(view.value === 'session' ? SESSION_POLL_MS * 2 : LIST_POLL_MS * 2);
  } finally {
    polling = false;
  }
}

function nearBottom(): boolean {
  const el = scroller.value;
  return !el || el.scrollHeight - el.scrollTop - el.clientHeight < 120;
}

async function scrollToBottom(): Promise<void> {
  await nextTick();
  const el = scroller.value;
  if (el) el.scrollTop = el.scrollHeight;
}

async function pollSession(): Promise<void> {
  const id = openId.value;
  if (!id) return;
  const first = events.value.length === 0 && prompts.value.length === 0;
  const lastSeq = events.value.length > 0 ? events.value[events.value.length - 1].sequence : undefined;
  const lastPrompt = prompts.value.length > 0 ? prompts.value[prompts.value.length - 1].id : undefined;
  const d = await sessionDetail(
    id,
    lastSeq === undefined ? undefined : lastSeq + 1,
    first ? undefined : (lastPrompt ?? 0),
  );
  if (openId.value !== id) return;
  const stick = first || nearBottom();
  summary.value = d.summary;
  pending.value = d.pendingPermissions;
  if (first) truncated.value = d.truncated;
  const nextEvents = mergeEvents(events.value, d.events);
  const nextPrompts = mergePrompts(prompts.value, d.prompts);
  const grew = nextEvents !== events.value || nextPrompts !== prompts.value;
  events.value = nextEvents;
  prompts.value = nextPrompts;
  if (grew && stick) await scrollToBottom();
}

/** Re-reads this phone's scope (the Mac can allow or remove control). */
async function refreshDevice(): Promise<void> {
  try {
    device.value = await me();
  } catch (err) {
    handleError(err);
  }
}

async function runAction(action: () => Promise<void>): Promise<void> {
  actionError.value = null;
  try {
    await action();
  } catch (err) {
    if (err instanceof RemoteApiError && err.status === 403) void refreshDevice();
    if (err instanceof RemoteApiError && err.status === 401) {
      handleError(err);
      return;
    }
    actionError.value = err instanceof Error ? err.message : String(err);
  }
  stopTimer();
  void tick();
}

async function send(): Promise<void> {
  const id = openId.value;
  const text = draft.value.trim();
  if (!id || !text || sending.value) return;
  sending.value = true;
  await runAction(async () => {
    await sendPrompt(id, text);
    draft.value = '';
    if (summary.value) summary.value = { ...summary.value, state: 'running' };
    await scrollToBottom();
  });
  sending.value = false;
}

function onComposerKey(ev: KeyboardEvent): void {
  // The keyboard's Send key sends; Shift+Enter (hardware keyboards) adds a line.
  if (ev.key === 'Enter' && !ev.shiftKey && !ev.isComposing) {
    ev.preventDefault();
    void send();
  }
}

async function stop(): Promise<void> {
  const id = openId.value;
  if (!id || stopping.value) return;
  stopping.value = true;
  await runAction(() => stopTurn(id));
  stopping.value = false;
}

async function answer(p: RemotePendingPermission, decision: 'allow' | 'deny'): Promise<void> {
  const id = openId.value;
  if (!id || answering.value) return;
  answering.value = String(p.requestId);
  await runAction(async () => {
    await answerPermission(id, p.requestId, decision);
    pending.value = pending.value.filter((x) => x !== p);
  });
  answering.value = null;
}

function openSession(s: RemoteSessionSummary): void {
  openId.value = s.id;
  summary.value = s;
  events.value = [];
  prompts.value = [];
  pending.value = [];
  truncated.value = false;
  error.value = null;
  actionError.value = null;
  draft.value = '';
  view.value = 'session';
  stopTimer();
  void tick();
  void refreshDevice();
}

function backToList(): void {
  openId.value = null;
  summary.value = null;
  events.value = [];
  prompts.value = [];
  view.value = 'list';
  stopTimer();
  void tick();
}

async function submitPairing(): Promise<void> {
  const c = code.value.replace(/\s/g, '');
  if (!/^\d{6}$/.test(c)) {
    error.value = 'Enter the 6-digit code shown on your Mac.';
    return;
  }
  pairing.value = true;
  error.value = null;
  try {
    const res = await pair(c, deviceName.value.trim() || 'Phone');
    setToken(res.token);
    device.value = res.device;
    code.value = '';
    view.value = 'list';
    void tick();
  } catch (err) {
    error.value = err instanceof Error ? err.message : String(err);
  } finally {
    pairing.value = false;
  }
}

function forget(): void {
  setToken(null);
  device.value = null;
  stopTimer();
  view.value = 'pair';
}

function onVisibility(): void {
  if (document.visibilityState === 'visible' && (view.value === 'list' || view.value === 'session')) {
    void tick();
  } else {
    stopTimer();
  }
}

onMounted(async () => {
  document.addEventListener('visibilitychange', onVisibility);
  const fromHash = pairingCodeFromHash(window.location.hash);
  if (fromHash) {
    // Keep the one-time code out of history and screenshots of the URL bar.
    history.replaceState(null, '', window.location.pathname);
  }
  if (getToken()) {
    try {
      device.value = await me();
      view.value = 'list';
      void tick();
      return;
    } catch (err) {
      if (!(err instanceof RemoteApiError && err.status === 401)) {
        handleError(err);
        view.value = 'list';
        schedule(LIST_POLL_MS);
        return;
      }
      setToken(null);
    }
  }
  view.value = 'pair';
  if (fromHash) {
    code.value = fromHash;
    void submitPairing();
  }
});

onUnmounted(() => {
  document.removeEventListener('visibilitychange', onVisibility);
  stopTimer();
});
</script>

<template>
  <div class="app" :class="view">
    <!-- Pairing -->
    <main v-if="view === 'pair'" class="pair">
      <img src="/remote-icon.svg" alt="" class="logo" width="56" height="56" />
      <h1>Pair with your Mac</h1>
      <p class="muted">
        On your Mac, open nostd → Settings → Remote control → <strong>Pair a phone</strong>, then
        scan the QR code or type the code here.
      </p>
      <form class="pair-form" @submit.prevent="submitPairing">
        <label>
          <span>Code</span>
          <input
            v-model="code"
            inputmode="numeric"
            autocomplete="one-time-code"
            maxlength="7"
            placeholder="123456"
            aria-label="Pairing code"
          />
        </label>
        <label>
          <span>This device</span>
          <input v-model="deviceName" maxlength="60" aria-label="Device name" />
        </label>
        <button type="submit" class="primary" :disabled="pairing">
          {{ pairing ? 'Pairing…' : 'Pair' }}
        </button>
      </form>
      <p v-if="error" class="err" role="alert">{{ error }}</p>
    </main>

    <!-- Session list -->
    <template v-else-if="view === 'list'">
      <header class="bar">
        <h1>Sessions</h1>
        <button type="button" class="link" @click="forget">Unpair</button>
      </header>
      <p v-if="offline" class="banner" role="status">Cannot reach your Mac. Retrying…</p>
      <p v-if="error" class="banner err" role="alert">{{ error }}</p>
      <p v-if="!standalone" class="hint">
        Tip: tap Share → <strong>Add to Home Screen</strong> to open this like an app.
      </p>
      <main class="list">
        <p v-if="sessions.length === 0" class="empty muted">
          No chats shared yet. On your Mac, open a chat's ⋯ menu and choose
          <strong>Share to Phone</strong>.
        </p>
        <button
          v-for="s in sessions"
          :key="s.id"
          type="button"
          class="row"
          :data-state="s.state"
          @click="openSession(s)"
        >
          <span class="row-top">
            <span class="folder">{{ s.folder || 'Chat' }}</span>
            <span class="chip" :data-state="s.state">{{ stateLabel(s.state) }}</span>
          </span>
          <span class="row-sub">{{ providerLabel(s.provider) }}</span>
          <span v-if="s.lastPrompt" class="row-prompt">{{ s.lastPrompt }}</span>
        </button>
      </main>
      <footer v-if="device" class="foot muted">
        Paired as {{ device.name }} · {{ canControl ? 'can send and approve' : 'view only' }}
      </footer>
    </template>

    <!-- One session -->
    <template v-else-if="view === 'session'">
      <header class="bar">
        <button type="button" class="link" aria-label="Back to sessions" @click="backToList">‹ Sessions</button>
        <span v-if="summary" class="chip" :data-state="summary.state">{{ stateLabel(summary.state) }}</span>
      </header>
      <div v-if="summary" class="session-head">
        <h1>{{ summary.folder || 'Chat' }}</h1>
        <span class="muted">{{ providerLabel(summary.provider) }}</span>
      </div>
      <p v-if="offline" class="banner" role="status">Cannot reach your Mac. Retrying…</p>
      <main ref="scroller" class="chat">
        <p v-if="truncated" class="notice">Earlier messages are on your Mac.</p>
        <template v-for="item in transcript" :key="item.id">
          <div v-if="item.kind === 'user'" class="msg user">
            <div class="bubble">{{ item.text }}</div>
            <div v-if="item.files" class="files">📎 {{ item.files.join(', ') }}</div>
          </div>
          <!-- eslint-disable-next-line vue/no-v-html -- renderMarkdownHtml escapes all input -->
          <div v-else-if="item.kind === 'assistant'" class="msg assistant md" v-html="markdown(item.text)" />
          <details v-else-if="item.kind === 'thought'" class="thought">
            <summary>Thinking</summary>
            <p>{{ item.text }}</p>
          </details>
          <div v-else-if="item.kind === 'tool'" class="tool" :data-status="item.status">
            <span class="dot" aria-hidden="true" />
            <span class="tool-title">{{ item.title }}</span>
          </div>
          <p v-else class="notice">{{ item.text }}</p>
        </template>
        <p v-if="summary?.state === 'running'" class="working" role="status">Working…</p>
        <p v-if="summary?.lastError" class="err">{{ summary.lastError }}</p>
      </main>
      <section v-if="pending.length > 0" class="approvals" aria-label="Waiting for approval">
        <div v-for="p in pending" :key="String(p.requestId)" class="approval">
          <strong>{{ p.toolName }}</strong>
          <span>{{ p.title }}</span>
          <div v-if="canControl" class="approval-actions">
            <button
              type="button"
              class="secondary"
              :disabled="answering !== null"
              @click="answer(p, 'deny')"
            >
              Deny
            </button>
            <button
              type="button"
              class="primary"
              :disabled="answering !== null"
              @click="answer(p, 'allow')"
            >
              {{ answering === String(p.requestId) ? 'Sending…' : 'Allow once' }}
            </button>
          </div>
          <span v-else class="muted">This phone can only view. Answer on your Mac.</span>
        </div>
      </section>
      <p v-if="actionError" class="banner err" role="alert">{{ actionError }}</p>
      <form v-if="canControl && summary" class="composer" @submit.prevent="send">
        <textarea
          v-model="draft"
          rows="1"
          maxlength="20000"
          placeholder="Message the agent"
          aria-label="Message"
          enterkeyhint="send"
          :disabled="!canSend(summary.state)"
          @keydown="onComposerKey"
        />
        <button
          v-if="canStop(summary.state)"
          type="button"
          class="stop"
          :disabled="stopping"
          aria-label="Stop the agent"
          @click="stop"
        >
          {{ stopping ? '…' : 'Stop' }}
        </button>
        <button
          v-else
          type="submit"
          class="primary send"
          :disabled="sending || !draft.trim() || !canSend(summary.state)"
        >
          {{ sending ? '…' : 'Send' }}
        </button>
      </form>
      <p v-else-if="summary" class="foot muted">View only. Allow control for this phone on your Mac.</p>
    </template>

    <main v-else class="pair"><p class="muted">Connecting…</p></main>
  </div>
</template>
