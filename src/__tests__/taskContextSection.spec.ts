import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import TaskContextSection from '../features/agents/TaskContextSection.vue';
import * as ipcClient from '../ipc/client';
import type { ContextManifest, SpecDetail, TaskDetail } from '../ipc/types';
import { useAgentsStore } from '../stores/agents';
import { composerHandoffTick, queueComposerAttachment, takeComposerAttachment } from '../utils/composerHandoff';
import { formatTaskContextMeta, isMandatorySpecItem } from '../utils/contextPackage';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    getSpec: vi.fn(),
    taskContextBuild: vi.fn(),
    contextIndexCancel: vi.fn(async () => true),
    contextPackageRender: vi.fn(async () => '# nostd context package\n'),
  };
});

const task = (over: Partial<TaskDetail> = {}): TaskDetail => ({
  id: 't1',
  workspaceId: 'g1',
  stableKey: 'TASK-0001',
  title: 'Login',
  state: 'running',
  stateReason: null,
  workflowMode: 'spec_lean',
  primaryRepoId: 'r1',
  repoIds: ['r1'],
  revision: 3,
  updatedMs: 1,
  description: '',
  specId: 's1',
  planId: null,
  createdMs: 1,
  repos: [{ repoId: 'r1', baseRef: null }],
  dependencies: [],
  dependents: [],
  blockedBy: [],
  allowedTransitions: [],
  runs: [],
  requirementKeys: ['REQ-001'],
  ...over,
});

const manifest: ContextManifest = {
  packageId: 'abcdef12-0000-4000-8000-000000000000',
  digest: 'd'.repeat(64),
  createdAtMs: 0,
  workspaceId: 'g1',
  repoIds: ['r1'],
  taskId: 't1',
  purpose: 'implement',
  strategy: 'balanced',
  query: 'q',
  explicitPaths: [],
  includeDiff: false,
  evidence: [
    {
      repoId: 'r1',
      relativePath: '.nostd/specs/SPEC-001-login/spec.md',
      startLine: 5,
      endLine: 5,
      contentHash: 'h',
      reasonCodes: ['required_requirement'],
      estimatedTokens: 12,
      stale: false,
      kind: 'spec',
      category: 'spec',
    },
  ],
  estimatedTokens: 500,
  budget: 12000,
  tokenizerId: 'chars/4-estimate',
  warnings: ['spec_not_approved: SPEC-001 is draft (not approved for this spec.md); its requirements are a draft'],
  excludedCounts: {},
  allocation: {},
  heads: {},
  taskContext: {
    taskId: 't1',
    stage: 'implement',
    specId: 's1',
    specRevisionHash: 'abcdef1234'.padEnd(64, '0'),
    planRevisionHash: null,
    requirementIds: ['REQ-001'],
    specApproved: false,
  },
};

describe('task context utils', () => {
  it('formats task provenance', () => {
    expect(formatTaskContextMeta(manifest)).toBe('Implement · spec abcdef12 (not approved) · REQ-001');
    expect(formatTaskContextMeta({ taskContext: undefined })).toBeNull();
    expect(isMandatorySpecItem(manifest.evidence[0])).toBe(true);
    expect(isMandatorySpecItem({ kind: 'code' })).toBe(false);
  });

  it('hands an attachment only to the target session, once', () => {
    const before = composerHandoffTick.value;
    queueComposerAttachment('s-a', 'pkg.md', 'body');
    expect(composerHandoffTick.value).toBe(before + 1);
    expect(takeComposerAttachment('s-b')).toBeNull();
    expect(takeComposerAttachment('s-a')).toEqual({ name: 'pkg.md', content: 'body' });
    expect(takeComposerAttachment('s-a')).toBeNull();
  });
});

describe('TaskContextSection', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.clearAllMocks();
    vi.mocked(ipcClient.getSpec).mockResolvedValue({
      specKey: 'SPEC-001',
      requirements: [
        { key: 'REQ-001', text: 'Users can log in.', line: 5 },
        { key: 'REQ-002', text: 'Users can reset.', line: 6 },
      ],
    } as unknown as SpecDetail);
    vi.mocked(ipcClient.taskContextBuild).mockResolvedValue(manifest);
  });

  it('lists linked requirements with their text', async () => {
    const w = mount(TaskContextSection, { props: { task: task() } });
    await flushPromises();
    expect(w.get('[data-testid="task-reqs"]').text()).toContain('Users can log in.');
    await w.get('[data-testid="task-reqs-edit"]').trigger('click');
    expect(w.findAll('[data-testid="task-reqs-editor"] input[type="checkbox"]')).toHaveLength(2);
  });

  it('builds a stage package, labels mandatory items and warns', async () => {
    const w = mount(TaskContextSection, { props: { task: task() } });
    await flushPromises();
    await w.get('[data-testid="task-context-stage"]').setValue('review');
    await w.get('[data-testid="task-context-build"]').trigger('click');
    await flushPromises();
    expect(ipcClient.taskContextBuild).toHaveBeenCalledWith('g1', 't1', 'review', null, null, expect.any(String));
    expect(w.text()).toContain('mandatory');
    expect(w.text()).toContain('requirement');
    expect(w.text()).toContain('not approved');
    // No live run session: attaching is unavailable.
    expect(w.get('[data-testid="task-context-attach"]').attributes('disabled')).toBeDefined();
    expect(w.find('[data-testid="task-context-no-session"]').exists()).toBe(true);
  });

  it('attaches to the run session without sending', async () => {
    const agents = useAgentsStore();
    agents.sessions = [{ id: 'sess1', provider: 'claude' } as never];
    const open = vi.spyOn(agents, 'openSession').mockImplementation(() => undefined as never);
    const w = mount(TaskContextSection, {
      props: {
        task: task({
          runs: [
            {
              id: 'run1',
              taskId: 't1',
              sessionId: 'sess1',
              provider: null,
              profileId: null,
              repoId: 'r1',
              state: 'running',
              checkpointBase: null,
              checkpointHead: null,
              startedMs: 1,
              endedMs: null,
              error: null,
            },
          ],
        }),
      },
    });
    await flushPromises();
    await w.get('[data-testid="task-context-build"]').trigger('click');
    await flushPromises();
    await w.get('[data-testid="task-context-attach"]').trigger('click');
    await flushPromises();
    expect(ipcClient.contextPackageRender).toHaveBeenCalledWith('g1', manifest.packageId);
    expect(open).toHaveBeenCalledWith('sess1');
    expect(takeComposerAttachment('sess1')?.content).toContain('nostd context package');
    expect(w.text()).toContain('Nothing is sent until you press Send');
  });

  it('reports insufficient budget plainly', async () => {
    vi.mocked(ipcClient.taskContextBuild).mockRejectedValue({
      code: 'INVALID_INPUT',
      message: 'Invalid input: insufficient_budget: required requirements do not fit',
    });
    const w = mount(TaskContextSection, { props: { task: task() } });
    await flushPromises();
    await w.get('[data-testid="task-context-build"]').trigger('click');
    await flushPromises();
    expect(w.get('[role="alert"]').text()).toContain('Insufficient budget');
  });
});
