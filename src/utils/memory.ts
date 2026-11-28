/**
 * SC-14: helpers for approved engineering memory and checkpoints. Pure
 * functions plus a change counter; the records live in context.db.
 */
import { ref } from 'vue';
import type { MemoryKind, MemoryRecord, MemoryStatus } from '../ipc/types';

/** Bumped when records change outside the inspector list (e.g. a task proposal). */
export const memoryChangedTick = ref(0);

export const MEMORY_KIND_LABEL: Record<MemoryKind, string> = {
  decision: 'Decision',
  convention: 'Convention',
  fact: 'Fact',
  blocker: 'Blocker',
  checkpoint: 'Checkpoint',
  review_finding: 'Review finding',
};

/** Kinds a user can add or propose (checkpoints come from a task snapshot). */
export const MEMORY_INPUT_KINDS = ['decision', 'convention', 'fact', 'blocker', 'review_finding'] as const;

export const MEMORY_STATUS_LABEL: Record<MemoryStatus, string> = {
  pending: 'Pending',
  approved: 'Approved',
  rejected: 'Rejected',
  stale: 'Stale',
  superseded: 'Superseded',
};

/** Matches the backend bound (bytes, UTF-8). */
export const MAX_MEMORY_BYTES = 4096;

export function memoryBytes(text: string): number {
  return new TextEncoder().encode(text.trim()).length;
}

/**
 * Inspector lists: approved (plus stale, which need re-approval) and
 * pending proposals. Rejected and superseded records are only exported.
 */
export function splitMemory(list: readonly MemoryRecord[]): { approved: MemoryRecord[]; pending: MemoryRecord[] } {
  return {
    approved: list.filter((m) => m.status === 'approved' || m.status === 'stale'),
    pending: list.filter((m) => m.status === 'pending'),
  };
}

/** "src/a.rs:2-4" for the first source reference (+N more). */
export function memorySourceLabel(m: MemoryRecord): string | null {
  const files = m.sourceRefs.files;
  if (!files.length) return null;
  const f = files[0];
  const range = f.startLine === f.endLine ? `${f.startLine}` : `${f.startLine}-${f.endLine}`;
  return `${f.path}:${range}${files.length > 1 ? ` (+${files.length - 1})` : ''}`;
}

export function memoryOriginLabel(m: MemoryRecord): string {
  if (m.origin === 'review') return 'from review';
  if (m.origin === 'agent_proposal') return 'agent proposal';
  if (m.origin === 'task') return 'from task';
  return 'added by you';
}

export function memoryExportFileName(workspaceName: string, nowMs: number): string {
  const slug =
    workspaceName
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, '-')
      .replace(/^-+|-+$/g, '')
      .slice(0, 40) || 'workspace';
  const day = new Date(nowMs).toISOString().slice(0, 10);
  return `nostd-memory-${slug}-${day}.json`;
}

/** The text of a "Remember as convention" proposal from a review finding. */
export function findingMemoryBody(title: string, detail?: string | null): string {
  const t = title.replace(/\s+/g, ' ').trim();
  const d = (detail ?? '').replace(/\s+/g, ' ').trim();
  const text = d ? `${t}: ${d}` : t;
  // Keep within the bound (characters ~ bytes for the common case).
  return text.length > 1000 ? `${text.slice(0, 997)}...` : text;
}
