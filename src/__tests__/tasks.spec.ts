import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import * as ipc from '../ipc/client';
import type { TaskDetail, TaskState, TaskSummary } from '../ipc/types';
import { useTasksStore } from '../stores/tasks';
import { useWorkspaceStore } from '../stores/workspace';
import {
  TASK_RUN_STATE_LABEL,
  TASK_STATE_LABEL,
  canStartRun,
  isActiveRunState,
  sessionsInRepo,
  taskRepoNames,
  taskStateTone,
  toSummary,
  transitionActionLabel,
  upsertSummary,
} from '../utils/tasks';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    listTasks: vi.fn(),
    getTask: vi.fn(),
    createTask: vi.fn(),
    transitionTask: vi.fn(),
    archiveTask: vi.fn(),
    setTaskDependencies: vi.fn(),
    startTaskRun: vi.fn(),
    finishTaskRun: vi.fn(),
  };
});

function summary(over: Partial<TaskSummary> = {}): TaskSummary {
  return {
    id: 't1',
    workspaceId: 'g1',
    stableKey: 'TASK-0001',
    title: 'One',
    state: 'backlog',
    stateReason: null,
    workflowMode: 'direct',
    primaryRepoId: 'r1',
    repoIds: ['r1'],
    revision: 1,
    updatedMs: 10,
    ...over,
  };
}

function detail(over: Partial<TaskDetail> = {}): TaskDetail {
  return {
    ...summary(),
    description: 'long text',
    specId: null,
    planId: null,
    createdMs: 1,
    requirementKeys: [],
    repos: [{ repoId: 'r1', baseRef: null }],
    dependencies: [],
    dependents: [],
    blockedBy: [],
    allowedTransitions: ['ready', 'canceled'],
    runs: [],
    ...over,
  };
}

describe('task helpers', () => {
  it('labels every state in text', () => {
    const states: TaskState[] = [
      'backlog', 'ready', 'running', 'awaiting_input', 'awaiting_approval', 'blocked',
      'validating', 'reviewing', 'completed', 'failed', 'canceled', 'stale',
    ];
    for (const s of states) {
      expect(TASK_STATE_LABEL[s]).toMatch(/\w/);
      expect(taskStateTone(s)).toBeTruthy();
    }
    expect(TASK_STATE_LABEL.canceled).toBe('Archived');
    expect(TASK_RUN_STATE_LABEL.interrupted).toBe('Interrupted');
    expect(transitionActionLabel('running')).toBe('Start');
    expect(transitionActionLabel('canceled')).toBe('Archive');
    expect(transitionActionLabel('completed')).toBe('Completed');
    expect(taskStateTone('failed')).toBe('danger');
    expect(taskStateTone('blocked')).toBe('attention');
  });

  it('knows which runs are active', () => {
    expect(isActiveRunState('running')).toBe(true);
    expect(isActiveRunState('awaiting_approval')).toBe(true);
    expect(isActiveRunState('interrupted')).toBe(false);
    expect(isActiveRunState('completed')).toBe(false);
  });

  it('orders ties by id and knows which states can start a run', () => {
    const a = summary({ id: 'b', updatedMs: 5 });
    const list = upsertSummary([a], summary({ id: 'a', updatedMs: 5 }));
    expect(list.map((t) => t.id)).toEqual(['a', 'b']);
    expect(canStartRun('ready')).toBe(true);
    expect(canStartRun('blocked')).toBe(true);
    expect(canStartRun('backlog')).toBe(false);
    expect(canStartRun('canceled')).toBe(false);
  });

  it('keeps only sessions working in the selected repository or its worktrees', () => {
    const repos = [
      { workspaceId: 'api', name: 'api', canonicalPath: '/src/api', role: null, defaultBranch: null, dependsOn: [] },
      { workspaceId: 'web', name: 'web', canonicalPath: '/src/web', role: null, defaultBranch: null, dependsOn: [] },
    ];
    const sessions = [
      { id: '1', workdir: '/src/api' },
      { id: '2', workdir: '/src/api-wt-nostd-agent-1' },
      { id: '3', workdir: '/src/web' },
      { id: '4', workdir: '/elsewhere' },
      { id: '5' },
    ];
    expect(sessionsInRepo(sessions, repos, 'api').map((s) => s.id)).toEqual(['1', '2']);
    expect(sessionsInRepo(sessions, repos, 'web').map((s) => s.id)).toEqual(['3']);
  });

  it('names repositories and marks removed ones', () => {
    const repos = [{ workspaceId: 'r1', name: 'api' }];
    expect(taskRepoNames(['r1', 'gone'], repos)).toEqual(['api', 'removed repository']);
  });

  it('upserts summaries newest first and strips detail fields', () => {
    const a = summary({ id: 'a', updatedMs: 30 });
    const b = summary({ id: 'b', updatedMs: 20 });
    let list = upsertSummary([a, b], summary({ id: 'c', updatedMs: 25 }));
    expect(list.map((t) => t.id)).toEqual(['a', 'c', 'b']);
    list = upsertSummary(list, summary({ id: 'b', updatedMs: 40 }));
    expect(list.map((t) => t.id)).toEqual(['b', 'a', 'c']);
    const s = toSummary(detail());
    expect(s).not.toHaveProperty('description');
    expect(s).not.toHaveProperty('runs');
  });
});

describe('tasks store', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.mocked(ipc.listTasks).mockReset();
    vi.mocked(ipc.getTask).mockReset();
    vi.mocked(ipc.createTask).mockReset();
    vi.mocked(ipc.transitionTask).mockReset();
    useWorkspaceStore().activeGroupId = 'g1';
  });

  it('loads summaries for the active workspace and clears without one', async () => {
    vi.mocked(ipc.listTasks).mockResolvedValue({ tasks: [summary()], total: 1, nextOffset: null });
    const store = useTasksStore();
    await store.load();
    expect(ipc.listTasks).toHaveBeenCalledWith('g1', null, 100, 0);
    expect(store.tasks).toHaveLength(1);
    useWorkspaceStore().activeGroupId = null;
    await store.load();
    expect(store.tasks).toEqual([]);
  });

  it('creates a task with the workspace scope and lists its summary only', async () => {
    vi.mocked(ipc.listTasks).mockResolvedValue({ tasks: [], total: 0, nextOffset: null });
    vi.mocked(ipc.createTask).mockResolvedValue(detail());
    const store = useTasksStore();
    await store.load();
    const d = await store.create('One', '', ['r1', 'r2'], 'r2');
    expect(d?.id).toBe('t1');
    expect(ipc.createTask).toHaveBeenCalledWith(
      { workspaceId: 'g1', repoIds: ['r1', 'r2'], primaryRepoId: 'r2' },
      'One',
      '',
    );
    expect(store.tasks).toHaveLength(1);
    expect(store.tasks[0]).not.toHaveProperty('description');
    expect(store.total).toBe(1);
  });

  it('transitions with the current revision and reloads on a conflict', async () => {
    vi.mocked(ipc.listTasks).mockResolvedValue({ tasks: [summary()], total: 1, nextOffset: null });
    vi.mocked(ipc.getTask).mockResolvedValueOnce(detail());
    const store = useTasksStore();
    await store.load();
    await store.select('t1');
    vi.mocked(ipc.transitionTask).mockResolvedValueOnce(
      detail({ state: 'ready', revision: 2, updatedMs: 11, allowedTransitions: ['running'] }),
    );
    expect(await store.transition('ready')).toBe(true);
    expect(ipc.transitionTask).toHaveBeenCalledWith('g1', 't1', 1, 'ready');
    expect(store.detail?.state).toBe('ready');
    expect(store.tasks[0].state).toBe('ready');

    vi.mocked(ipc.transitionTask).mockRejectedValueOnce({ code: 'CONFLICT', message: 'stale' });
    vi.mocked(ipc.getTask).mockResolvedValueOnce(detail({ state: 'blocked', revision: 5 }));
    expect(await store.transition('running')).toBe(false);
    expect(ipc.getTask).toHaveBeenLastCalledWith('g1', 't1');
    expect(store.detail?.revision).toBe(5);
    expect(store.error).toMatch(/changed since it was loaded/);

    vi.mocked(ipc.transitionTask).mockRejectedValueOnce({ code: 'INVALID_INPUT', message: 'nope' });
    expect(await store.transition('completed')).toBe(false);
    expect(store.error).toBe('[INVALID_INPUT] nope');
  });
});
