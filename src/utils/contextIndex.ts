import type { ContextIndexProgress, ContextRepoIndexStatus } from '../ipc/types';

/** Whole percent of files scanned, or `null` before the total is known. */
export function contextIndexPercent(repo: ContextRepoIndexStatus): number | null {
  if (repo.filesTotal <= 0) return null;
  return Math.max(0, Math.min(100, Math.floor((repo.filesDone / repo.filesTotal) * 100)));
}

/** A job is queued or running for this repository. */
export function contextIndexBusy(repo: ContextRepoIndexStatus): boolean {
  return repo.queued || repo.status === 'indexing' || repo.opId !== null;
}

/** Text label for the index state (never conveyed by colour alone). */
export function formatContextIndexState(repo: ContextRepoIndexStatus): string {
  if (repo.queued) return 'Queued';
  switch (repo.status) {
    case 'not_indexed':
      return 'Not indexed';
    case 'indexing': {
      const pct = contextIndexPercent(repo);
      return pct === null ? 'Indexing…' : `Indexing ${pct}%`;
    }
    case 'ready':
      return 'Ready';
    case 'stale':
      return 'Stale';
    case 'failed':
      return 'Failed';
    case 'canceled':
      return 'Canceled';
  }
}

export function formatContextCounts(repo: ContextRepoIndexStatus): string {
  const files = `${repo.fileCount} ${repo.fileCount === 1 ? 'file' : 'files'}`;
  const chunks = `${repo.chunkCount} ${repo.chunkCount === 1 ? 'chunk' : 'chunks'}`;
  return `${files} · ${chunks}`;
}

/**
 * Folds a progress event into the row. Events older than the last seen
 * sequence of the same operation are ignored; `lastSeq` is updated in place.
 * Terminal phases return the row unchanged: the caller refetches status.
 */
export function applyContextProgress(
  repo: ContextRepoIndexStatus,
  ev: ContextIndexProgress,
  lastSeq: Map<string, number>,
): ContextRepoIndexStatus {
  if (ev.repoId !== repo.repoId) return repo;
  const prev = lastSeq.get(ev.opId) ?? 0;
  if (ev.sequence <= prev) return repo;
  lastSeq.set(ev.opId, ev.sequence);
  if (ev.phase !== 'indexing') return repo;
  return {
    ...repo,
    status: 'indexing',
    queued: false,
    opId: ev.opId,
    filesDone: ev.filesDone,
    filesTotal: ev.filesTotal,
  };
}

export function isTerminalContextPhase(phase: ContextIndexProgress['phase']): boolean {
  return phase !== 'indexing';
}
