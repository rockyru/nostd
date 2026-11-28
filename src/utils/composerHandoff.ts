/**
 * SC-09: hands a rendered context package from the task detail to the
 * composer of a specific session. The text itself is kept out of reactive
 * state (it can be large); only a counter is reactive so the dashboard can
 * pick it up once that session's composer is open. Nothing is sent: the
 * composer only shows it as an attachment until the user presses Send.
 */
import { ref } from 'vue';

interface PendingAttachment {
  sessionId: string;
  name: string;
  content: string;
}

let pending: PendingAttachment | null = null;

/** Bumped on every queue; watch it, then call `takeComposerAttachment`. */
export const composerHandoffTick = ref(0);

export function queueComposerAttachment(sessionId: string, name: string, content: string): void {
  pending = { sessionId, name, content };
  composerHandoffTick.value += 1;
}

let pendingDraft: { sessionId: string; text: string } | null = null;

/**
 * SC-13: queues text to insert into a session's composer draft (e.g.
 * `/speckit.plan …`). Nothing is sent until the user presses Send.
 */
export function queueComposerDraft(sessionId: string, text: string): void {
  pendingDraft = { sessionId, text };
  composerHandoffTick.value += 1;
}

/** The queued draft text for `sessionId` (removed), or null. */
export function takeComposerDraft(sessionId: string | null): string | null {
  if (!pendingDraft || !sessionId || pendingDraft.sessionId !== sessionId) return null;
  const { text } = pendingDraft;
  pendingDraft = null;
  return text;
}

/** Inserts `text` into an existing draft (on its own line). */
export function insertIntoDraft(current: string, text: string): string {
  if (!current.trim()) return text;
  return `${current.replace(/\s+$/, '')}\n${text}`;
}

/** The queued attachment for `sessionId` (removed), or null. */
export function takeComposerAttachment(sessionId: string | null): { name: string; content: string } | null {
  if (!pending || !sessionId || pending.sessionId !== sessionId) return null;
  const { name, content } = pending;
  pending = null;
  return { name, content };
}
