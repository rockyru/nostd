import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import MemorySection from '../features/agents/MemorySection.vue';
import * as ipcClient from '../ipc/client';
import type { MemoryRecord } from '../ipc/types';
import { useWorkspaceStore } from '../stores/workspace';
import {
  findingMemoryBody,
  memoryBytes,
  memoryExportFileName,
  memoryOriginLabel,
  memorySourceLabel,
  splitMemory,
} from '../utils/memory';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    memoryList: vi.fn(),
    memoryApprove: vi.fn(),
    memoryCreate: vi.fn(),
    memorySupersede: vi.fn(),
    memoryReject: vi.fn(),
    memoryDelete: vi.fn(),
  };
});

const rec = (over: Partial<MemoryRecord> = {}): MemoryRecord => ({
  id: 'm1',
  workspaceId: 'g1',
  repoId: 'r1',
  kind: 'convention',
  body: 'Errors use AppError',
  sourceRefs: { files: [], taskId: null, reviewRunId: null },
  origin: 'user',
  status: 'approved',
  statusReason: null,
  supersedesId: null,
  createdMs: 1,
  updatedMs: 1,
  expiresMs: null,
  ...over,
});

describe('memory utils (SC-14)', () => {
  it('splits approved/stale from pending and hides the rest', () => {
    const s = splitMemory([
      rec({ id: 'a' }),
      rec({ id: 's', status: 'stale' }),
      rec({ id: 'p', status: 'pending' }),
      rec({ id: 'r', status: 'rejected' }),
      rec({ id: 'x', status: 'superseded' }),
    ]);
    expect(s.approved.map((m) => m.id)).toEqual(['a', 's']);
    expect(s.pending.map((m) => m.id)).toEqual(['p']);
  });

  it('labels sources and origins', () => {
    expect(memorySourceLabel(rec())).toBeNull();
    const f = { repoId: 'r1', path: 'src/a.rs', startLine: 2, endLine: 2, contentHash: 'h' };
    expect(memorySourceLabel(rec({ sourceRefs: { files: [f], taskId: null, reviewRunId: null } }))).toBe('src/a.rs:2');
    expect(
      memorySourceLabel(rec({ sourceRefs: { files: [{ ...f, endLine: 4 }, f], taskId: null, reviewRunId: null } })),
    ).toBe('src/a.rs:2-4 (+1)');
    expect(memoryOriginLabel(rec({ origin: 'review' }))).toBe('from review');
    expect(memoryOriginLabel(rec({ sourceRefs: { files: [], taskId: 't', reviewRunId: null } }))).toBe('from task');
    expect(memoryOriginLabel(rec())).toBe('added by you');
  });

  it('builds export names and bounded finding bodies', () => {
    expect(memoryExportFileName('My Work/Space', Date.UTC(2026, 10, 28))).toBe('nostd-memory-my-work-space-2026-11-28.json');
    expect(memoryExportFileName('???', 0)).toBe('nostd-memory-workspace-1970-01-01.json');
    expect(findingMemoryBody(' No  unwrap ', 'in IPC\nhandlers')).toBe('No unwrap: in IPC handlers');
    expect(findingMemoryBody('x'.repeat(2000)).length).toBe(1000);
    expect(memoryBytes(' é ')).toBe(2);
  });
});

describe('MemorySection (SC-14)', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.mocked(ipcClient.memoryList).mockReset();
    vi.mocked(ipcClient.memoryApprove).mockReset();
    vi.mocked(ipcClient.memorySupersede).mockReset();
  });

  it('lists approved and pending, approves, and offers supersede on conflict', async () => {
    const ws = useWorkspaceStore();
    ws.activeGroupId = 'g1';
    const old = rec({ id: 'old' });
    const pending = rec({ id: 'new', status: 'pending', body: 'Errors use thiserror', origin: 'review' });
    vi.mocked(ipcClient.memoryList).mockResolvedValue([old, pending, rec({ id: 'st', status: 'stale', statusReason: 'source changed: a.rs:1-1' })]);
    vi.mocked(ipcClient.memoryApprove).mockResolvedValue({ memory: { ...pending, status: 'approved' }, conflicts: [old] });
    vi.mocked(ipcClient.memorySupersede).mockResolvedValue({ ...pending, status: 'approved', supersedesId: 'old' });
    const w = mount(MemorySection);
    await flushPromises();
    expect(w.findAll('[data-testid="memory-approved"]')).toHaveLength(2);
    expect(w.find('[data-testid="memory-stale"]').exists()).toBe(true);
    expect(w.text()).toContain('Not used in packages: source changed: a.rs:1-1');
    expect(w.findAll('[data-testid="memory-pending"]')).toHaveLength(1);
    await w.find('[data-testid="memory-approve"]').trigger('click');
    await flushPromises();
    expect(ipcClient.memoryApprove).toHaveBeenCalledWith('g1', 'new');
    const conflict = w.find('[data-testid="memory-conflict"]');
    expect(conflict.exists()).toBe(true);
    await conflict.findAll('button').find((b) => b.text() === 'Supersede')!.trigger('click');
    await flushPromises();
    expect(ipcClient.memorySupersede).toHaveBeenCalledWith('g1', 'new', 'old');
    expect(w.find('[data-testid="memory-conflict"]').exists()).toBe(false);
  });
});
