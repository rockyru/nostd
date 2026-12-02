/**
 * Turns the agent event log plus the backend prompt log into chat rows for
 * the phone (ADR 0004). Follows the desktop chat's rules in
 * AgentDashboard.vue, without diffs, questions or usage meters.
 */
import { splitAttachedFiles } from '../utils/attachments';
import { CONTEXT_COMPACT_METHOD, formatCompactNotice } from '../utils/compactNotice';

export interface RemoteEvent {
  sequence: number;
  method: string;
  payload: unknown;
}

export interface RemotePrompt {
  id: number;
  afterSequence: number;
  text: string;
}

export type TranscriptKind = 'user' | 'assistant' | 'thought' | 'tool' | 'notice';

export interface TranscriptItem {
  id: string;
  kind: TranscriptKind;
  text: string;
  title?: string;
  /** Tool steps only. */
  status?: 'run' | 'ok' | 'fail';
  /** Names of files attached to a user prompt. */
  files?: string[];
}

const CONTEXT_RESET_METHOD = 'nostd/context-reset';
const TURN_STOPPED_METHOD = 'nostd/turn-stopped';

/** Telemetry the chat never shows. */
const HIDDEN_METHODS = new Set([
  'claude/usage',
  'acp/models',
  'acp/usage',
  'http/models',
  'http/usage',
  'codex/usage',
  'codex/rateLimits',
  'codex/models',
]);

const HIDDEN_UPDATES = new Set([
  'available_commands_update',
  'usage_update',
  'current_mode_update',
  'config_option_update',
  'session_info_update',
  'user_message_chunk',
]);

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

export function extractText(u: Record<string, unknown>): string {
  const content = u.content;
  if (typeof content === 'string') return content;
  if (Array.isArray(content)) {
    return content
      .map((part) => {
        if (typeof part === 'string') return part;
        const rec = asRecord(part);
        return rec && typeof rec.text === 'string' ? rec.text : '';
      })
      .join('');
  }
  const cObj = asRecord(content);
  if (cObj && typeof cObj.text === 'string') return cObj.text;
  for (const key of ['text', 'delta', 'message', 'prompt']) {
    if (typeof u[key] === 'string') return u[key] as string;
  }
  return '';
}

export function toolTitle(u: Record<string, unknown>): string {
  for (const key of ['title', 'toolName', 'name']) {
    const v = u[key];
    if (typeof v === 'string' && v.trim()) return v.trim();
  }
  const args = asRecord(u.args ?? u.rawInput);
  if (args) {
    const cmd = args.CommandLine ?? args.command ?? args.Path ?? args.path;
    if (typeof cmd === 'string' && cmd.trim()) return cmd.trim().slice(0, 90);
  }
  if (typeof u.kind === 'string' && u.kind.trim()) return u.kind.trim();
  return 'Tool step';
}

function toolStatus(raw: unknown): 'run' | 'ok' | 'fail' | undefined {
  if (typeof raw !== 'string') return undefined;
  if (raw === 'completed' || raw === 'success' || raw === 'done') return 'ok';
  if (raw === 'failed' || raw === 'error' || raw === 'cancelled' || raw === 'canceled') return 'fail';
  return 'run';
}

/**
 * @param idle the session is not running a turn, so tool steps still marked
 *   running lost their final update and are shown as done.
 */
export function buildTranscript(
  events: RemoteEvent[],
  prompts: RemotePrompt[],
  idle: boolean,
): TranscriptItem[] {
  const items: TranscriptItem[] = [];
  const toolsById = new Map<string, TranscriptItem>();
  const ordered = [...prompts].sort((a, b) => a.afterSequence - b.afterSequence || a.id - b.id);
  let promptIdx = 0;

  const flushPromptsUpTo = (seq: number) => {
    while (promptIdx < ordered.length && ordered[promptIdx].afterSequence <= seq) {
      const p = ordered[promptIdx];
      const split = splitAttachedFiles(p.text);
      items.push({
        id: `prompt-${p.id}`,
        kind: 'user',
        text: split.text,
        files: split.files.length > 0 ? split.files.map((f) => f.name) : undefined,
      });
      promptIdx += 1;
    }
  };

  flushPromptsUpTo(0);

  for (const ev of events) {
    flushPromptsUpTo(ev.sequence - 1);
    if (HIDDEN_METHODS.has(ev.method)) continue;
    const payload = asRecord(ev.payload);

    if (ev.method === CONTEXT_RESET_METHOD) {
      const reason = payload?.reason;
      items.push({
        id: `notice-${ev.sequence}`,
        kind: 'notice',
        text: typeof reason === 'string' ? reason : 'The agent started a fresh context.',
      });
      continue;
    }
    if (ev.method === TURN_STOPPED_METHOD) {
      items.push({ id: `stopped-${ev.sequence}`, kind: 'notice', text: 'Stopped' });
      continue;
    }
    if (ev.method === CONTEXT_COMPACT_METHOD) {
      items.push({
        id: `compact-${ev.sequence}`,
        kind: 'notice',
        text: formatCompactNotice(payload),
      });
      continue;
    }

    const update = asRecord(payload?.update) ?? payload ?? {};
    const updateType = String(update.sessionUpdate ?? update.type ?? ev.method ?? '');
    if (HIDDEN_UPDATES.has(updateType)) continue;
    const text = extractText(update);
    const last = items[items.length - 1];

    if (
      updateType === 'agent_message_chunk' ||
      updateType === 'agent_message' ||
      updateType === 'assistant_message'
    ) {
      if (!text) continue;
      if (last?.kind === 'assistant') last.text += text;
      else items.push({ id: `msg-${ev.sequence}`, kind: 'assistant', text });
      continue;
    }

    if (updateType === 'agent_thought_chunk' || updateType === 'thought') {
      if (!text) continue;
      if (last?.kind === 'thought') last.text += text;
      else items.push({ id: `thought-${ev.sequence}`, kind: 'thought', title: 'Thinking', text });
      continue;
    }

    const toolId = typeof update.toolCallId === 'string' ? update.toolCallId : null;
    const title = toolTitle(update);
    const status = toolStatus(update.status);
    const existing = toolId ? toolsById.get(toolId) : undefined;
    if (existing) {
      if (title !== 'Tool step') existing.title = title;
      if (status) existing.status = status;
      continue;
    }
    const item: TranscriptItem = {
      id: toolId ? `tool-${toolId}` : `step-${ev.sequence}`,
      kind: 'tool',
      title,
      status: status ?? 'run',
      text: '',
    };
    if (toolId) toolsById.set(toolId, item);
    items.push(item);
  }

  flushPromptsUpTo(Number.MAX_SAFE_INTEGER);

  // A step from a finished turn must not spin forever if its last update
  // was missed.
  let sawLaterUser = false;
  for (let i = items.length - 1; i >= 0; i -= 1) {
    const it = items[i];
    if (it.kind === 'user') sawLaterUser = true;
    else if (it.kind === 'tool' && it.status === 'run' && (sawLaterUser || idle)) it.status = 'ok';
  }
  return items;
}

/** Appends `incoming` events newer than the last one held. */
export function mergeEvents(held: RemoteEvent[], incoming: RemoteEvent[]): RemoteEvent[] {
  const lastSeq = held.length > 0 ? held[held.length - 1].sequence : -1;
  const fresh = incoming.filter((e) => e.sequence > lastSeq);
  return fresh.length > 0 ? held.concat(fresh) : held;
}

/** Appends prompts with ids not yet held. */
export function mergePrompts(held: RemotePrompt[], incoming: RemotePrompt[]): RemotePrompt[] {
  const lastId = held.length > 0 ? held[held.length - 1].id : 0;
  const fresh = incoming.filter((p) => p.id > lastId);
  return fresh.length > 0 ? held.concat(fresh) : held;
}
