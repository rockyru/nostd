import { describe, expect, it } from 'vitest';
import type { ContextIndexProgress, ContextRepoIndexStatus } from '../ipc/types';
import {
  applyContextProgress,
  contextIndexBusy,
  contextIndexPercent,
  formatContextCounts,
  formatContextIndexState,
  isTerminalContextPhase,
} from '../utils/contextIndex';

const repo = (over: Partial<ContextRepoIndexStatus> = {}): ContextRepoIndexStatus => ({
  repoId: 'r1',
  name: 'api',
  enabled: true,
  status: 'not_indexed',
  fileCount: 0,
  chunkCount: 0,
  generation: 0,
  lastScanMs: null,
  message: null,
  opId: null,
  queued: false,
  filesDone: 0,
  filesTotal: 0,
  ...over,
});

const ev = (over: Partial<ContextIndexProgress> = {}): ContextIndexProgress => ({
  opId: 'op',
  sequence: 1,
  workspaceId: 'w',
  repoId: 'r1',
  phase: 'indexing',
  filesDone: 5,
  filesTotal: 20,
  message: null,
  ...over,
});

describe('context index status formatting', () => {
  it('labels every state in text', () => {
    expect(formatContextIndexState(repo())).toBe('Not indexed');
    expect(formatContextIndexState(repo({ status: 'indexing' }))).toBe('Indexing…');
    expect(
      formatContextIndexState(repo({ status: 'indexing', filesDone: 3, filesTotal: 8 })),
    ).toBe('Indexing 37%');
    expect(formatContextIndexState(repo({ status: 'ready' }))).toBe('Ready');
    expect(formatContextIndexState(repo({ status: 'stale' }))).toBe('Stale');
    expect(formatContextIndexState(repo({ status: 'failed' }))).toBe('Failed');
    expect(formatContextIndexState(repo({ status: 'canceled' }))).toBe('Canceled');
    expect(formatContextIndexState(repo({ status: 'ready', queued: true }))).toBe('Queued');
  });

  it('clamps the percentage and pluralises counts', () => {
    expect(contextIndexPercent(repo())).toBeNull();
    expect(contextIndexPercent(repo({ filesDone: 30, filesTotal: 20 }))).toBe(100);
    expect(formatContextCounts(repo({ fileCount: 1, chunkCount: 3 }))).toBe('1 file · 3 chunks');
    expect(formatContextCounts(repo({ fileCount: 2, chunkCount: 1 }))).toBe('2 files · 1 chunk');
  });

  it('knows when a job is queued or running', () => {
    expect(contextIndexBusy(repo())).toBe(false);
    expect(contextIndexBusy(repo({ queued: true }))).toBe(true);
    expect(contextIndexBusy(repo({ opId: 'op' }))).toBe(true);
    expect(contextIndexBusy(repo({ status: 'indexing' }))).toBe(true);
  });
});

describe('applyContextProgress', () => {
  it('applies in-order progress and drops stale or foreign events', () => {
    const seq = new Map<string, number>();
    const a = applyContextProgress(repo(), ev({ sequence: 2 }), seq);
    expect(a.status).toBe('indexing');
    expect(a.filesDone).toBe(5);
    expect(a.opId).toBe('op');
    const stale = applyContextProgress(a, ev({ sequence: 1, filesDone: 1 }), seq);
    expect(stale).toBe(a);
    const other = applyContextProgress(a, ev({ sequence: 9, repoId: 'r2' }), seq);
    expect(other).toBe(a);
    const done = applyContextProgress(a, ev({ sequence: 3, phase: 'ready' }), seq);
    expect(done).toBe(a);
    expect(seq.get('op')).toBe(3);
    expect(isTerminalContextPhase('ready')).toBe(true);
    expect(isTerminalContextPhase('indexing')).toBe(false);
  });
});
