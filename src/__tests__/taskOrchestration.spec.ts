import { beforeEach, describe, expect, it, vi } from 'vitest';
import { mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import type { Orchestration, TaskDetail } from '../ipc/types';
import { inScopeRepoIds, taskOrchestrationText, taskOrchestrationView } from '../utils/taskOrchestration';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    listOrchestrations: vi.fn(async () => []),
    reviewRunList: vi.fn(async () => []),
    reviewImportLegacy: vi.fn(async () => ({ imported: 0, skipped: 0, rejected: 0, rejectedIndexes: [] })),
    onAgentPermissionRequest: vi.fn(async () => () => {}),
    onAgentStateChanged: vi.fn(async () => () => {}),
  };
});

function task(over: Partial<TaskDetail> = {}): TaskDetail {
  return {
    id: 't1',
    workspaceId: 'g1',
    stableKey: 'TASK-0001',
    title: 'Ship orders',
    state: 'running',
    stateReason: null,
    workflowMode: 'direct',
    primaryRepoId: null,
    repoIds: ['api', 'web'],
    revision: 3,
    updatedMs: 1,
    description: 'Both sides',
    specId: null,
    planId: null,
    createdMs: 1,
    repos: [
      { repoId: 'api', baseRef: 'main', outOfScopeReason: null },
      { repoId: 'web', baseRef: null, outOfScopeReason: null },
    ],
    dependencies: [],
    dependents: [],
    blockedBy: [],
    allowedTransitions: [],
    runs: [
      {
        id: 'run-api',
        taskId: 't1',
        sessionId: 's-api',
        provider: 'codex',
        profileId: null,
        repoId: 'api',
        state: 'completed',
        checkpointBase: 'abcdef1234567',
        checkpointHead: '1234567abcdef',
        startedMs: 1,
        endedMs: 2,
        error: null,
      },
      {
        id: 'run-web',
        taskId: 't1',
        sessionId: 's-web',
        provider: 'codex',
        profileId: null,
        repoId: 'web',
        state: 'failed',
        checkpointBase: 'fedcba9876543',
        checkpointHead: null,
        startedMs: 1,
        endedMs: 2,
        error: 'Failed in the workspace task',
      },
    ],
    requirementKeys: [],
    ...over,
  } as TaskDetail;
}

function orch(over: Partial<Orchestration> = {}): Orchestration {
  return {
    id: 'o1',
    groupId: 'g1',
    task: 'TASK-0001: Ship orders',
    provider: 'codex',
    profileId: null,
    releasedLayer: -1,
    taskId: 't1',
    repos: [
      { repoId: 'api', layer: 0, status: 'done', sessionId: 's-api', taskRunId: 'run-api' },
      { repoId: 'web', layer: 1, status: 'failed', sessionId: 's-web', taskRunId: 'run-web' },
      { repoId: 'docs', layer: 2, status: 'pending', sessionId: null, taskRunId: null },
    ],
    createdMs: 1,
    updatedMs: 1,
    ...over,
  };
}

const names = { api: 'api', web: 'web', docs: 'docs' };

describe('taskOrchestrationView (SC-12 partial failure)', () => {
  it('shows per-repo status, failed repos, affected refs and recovery actions', () => {
    const v = taskOrchestrationView(task(), orch(), names);
    expect(v.summary).toBe('1 of 3 repositories failed: web');
    expect(v.failed.map((r) => r.repoId)).toEqual(['web']);
    const api = v.rows[0];
    expect(api.runState).toBe('completed');
    expect(api.refs).toEqual(['base main', 'from abcdef1', 'head 1234567']);
    expect(api.canRetry).toBe(false);
    const web = v.rows[1];
    expect(web.failed && web.canRetry && web.canMarkOutOfScope).toBe(true);
    expect(web.refs).toEqual(['from fedcba9']);
    // docs waits behind the failed layer: "Continue" releases it.
    expect(v.blockedLayer).toBe(2);
  });

  it('offers no retry once a repository is out of scope', () => {
    const t = task({
      repos: [
        { repoId: 'api', baseRef: 'main', outOfScopeReason: null },
        { repoId: 'web', baseRef: null, outOfScopeReason: 'API only for now' },
      ],
    });
    const v = taskOrchestrationView(t, orch(), names);
    expect(v.rows[1].outOfScopeReason).toBe('API only for now');
    expect(v.rows[1].canRetry || v.rows[1].canMarkOutOfScope).toBe(false);
    expect(inScopeRepoIds(t)).toEqual(['api']);
  });

  it('summarises progress without failures and builds the task text', () => {
    const v = taskOrchestrationView(
      task(),
      orch({ repos: [{ repoId: 'api', layer: 0, status: 'done', sessionId: null, taskRunId: null }] }),
      names,
    );
    expect(v.summary).toBe('All 1 repositories done');
    expect(v.blockedLayer).toBeNull();
    expect(taskOrchestrationText(task())).toBe('TASK-0001: Ship orders\n\nBoth sides');
    expect(taskOrchestrationText(task({ description: '  ' }))).toBe('TASK-0001: Ship orders');
  });
});

describe('TaskOrchestrationSection', () => {
  beforeEach(() => {
    localStorage.clear();
    setActivePinia(createPinia());
  });

  it('renders the partial failure with recovery actions', async () => {
    const { useWorkspaceTasksStore } = await import('../stores/workspaceTasks');
    const { useWorkspaceStore } = await import('../stores/workspace');
    const ws = useWorkspaceStore();
    ws.workspaceGroups = [
      {
        id: 'g1',
        name: 'W',
        activeRepoId: null,
        repos: [
          { workspaceId: 'api', name: 'api', canonicalPath: '/a', role: null, defaultBranch: null, dependsOn: [] },
          { workspaceId: 'web', name: 'web', canonicalPath: '/w', role: null, defaultBranch: null, dependsOn: ['api'] },
          { workspaceId: 'docs', name: 'docs', canonicalPath: '/d', role: null, defaultBranch: null, dependsOn: ['web'] },
        ],
      },
    ] as never;
    ws.activeGroupId = 'g1';
    const wt = useWorkspaceTasksStore();
    wt.orchestrations = [orch()];
    const Section = (await import('../features/agents/TaskOrchestrationSection.vue')).default;
    const w = mount(Section, { props: { task: task() } });
    expect(w.find('[data-testid="task-orchestration-summary"]').text()).toBe('1 of 3 repositories failed: web');
    const rows = w.findAll('[data-testid="task-orchestration-repo"]');
    expect(rows.map((r) => r.attributes('data-status'))).toEqual(['done', 'failed', 'pending']);
    expect(rows[1].text()).toContain('Failed');
    expect(rows[1].find('[data-testid="task-orchestration-retry"]').exists()).toBe(true);
    expect(rows[0].find('[data-testid="task-orchestration-retry"]').exists()).toBe(false);
    expect(rows[0].find('[data-testid="task-orchestration-refs"]').text()).toContain('base main');
    expect(w.find('[data-testid="task-orchestration-continue"]').exists()).toBe(true);
    await rows[1].find('[data-testid="task-orchestration-scope"]').trigger('click');
    expect(w.find('[data-testid="task-orchestration-scope-confirm"]').attributes('disabled')).toBeDefined();
  });

  it('offers to start a workspace task for a multi-repo task without one', async () => {
    const Section = (await import('../features/agents/TaskOrchestrationSection.vue')).default;
    const w = mount(Section, { props: { task: task({ state: 'ready', runs: [] }) } });
    expect(w.find('[data-testid="task-orchestration-start"]').exists()).toBe(true);
    const single = mount(Section, { props: { task: task({ repoIds: ['api'] }) } });
    expect(single.find('[data-testid="task-orchestration"]').exists()).toBe(false);
  });
});
