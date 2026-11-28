import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import ContextPackageSection from '../features/agents/ContextPackageSection.vue';
import * as ipcClient from '../ipc/client';
import type { ContextManifest } from '../ipc/types';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    contextIndexStatus: vi.fn(),
    contextIndexCancel: vi.fn(async () => true),
    contextRetrieve: vi.fn(),
    contextPackageRender: vi.fn(async () => '# nostd context package\n'),
  };
});

const manifest = (over: Partial<ContextManifest> = {}): ContextManifest => ({
  packageId: 'abcdef12-0000-4000-8000-000000000000',
  digest: 'd'.repeat(64),
  createdAtMs: 0,
  workspaceId: 'g1',
  repoIds: ['r1'],
  taskId: null,
  purpose: 'implement',
  strategy: 'balanced',
  query: 'q',
  explicitPaths: [],
  includeDiff: false,
  evidence: [
    {
      repoId: 'r1',
      relativePath: 'src/a.ts',
      startLine: 5,
      endLine: 9,
      contentHash: 'h',
      reasonCodes: ['lexical_match', 'changed_file'],
      estimatedTokens: 40,
      stale: true,
      kind: 'code',
      category: 'code',
    },
  ],
  estimatedTokens: 40,
  budget: 12000,
  tokenizerId: 'chars/4-estimate',
  warnings: [],
  excludedCounts: { secrets: 1, budget: 0 },
  allocation: {},
  heads: {},
  ...over,
});

function mountSection(strategy: 'balanced' | 'manual' = 'balanced') {
  return mount(ContextPackageSection, {
    props: {
      workspaceId: 'g1',
      repoId: 'r1',
      repoName: 'api',
      strategy,
      lastPrompt: 'fix the login bug',
    },
  });
}

describe('ContextPackageSection', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValue({
      workspaceId: 'g1',
      storageWarning: null,
      repos: [
        {
          repoId: 'r1',
          name: 'api',
          enabled: true,
          status: 'ready',
          fileCount: 3,
          chunkCount: 4,
          generation: 1,
          lastScanMs: 1,
          message: null,
          opId: null,
          queued: false,
          filesDone: 0,
          filesTotal: 0,
        },
      ],
    });
  });

  it('prefills the query, builds with the session strategy and lists evidence', async () => {
    vi.mocked(ipcClient.contextRetrieve).mockResolvedValue(manifest());
    const w = mountSection();
    await flushPromises();
    expect(w.get('[data-testid="context-package-index"]').text()).toBe('Ready');
    expect((w.get('#ctxpkg-query').element as HTMLTextAreaElement).value).toBe('fix the login bug');
    await w.get('[data-testid="context-package-build"]').trigger('click');
    await flushPromises();
    const req = vi.mocked(ipcClient.contextRetrieve).mock.calls[0][0];
    expect(req).toMatchObject({
      workspaceId: 'g1',
      repoIds: ['r1'],
      strategy: 'balanced',
      query: 'fix the login bug',
      includeDiff: false,
    });
    expect(req.opId).toBeTruthy();
    const list = w.get('[data-testid="context-package-evidence"]');
    expect(list.text()).toContain('src/a.ts:5-9');
    expect(list.text()).toContain('lexical');
    expect(list.text()).toContain('stale');
    expect(w.get('[data-testid="context-package-excluded"]').text()).toContain('1 possible secrets');
    await list.get('button').trigger('click');
    expect(w.emitted('open-evidence')?.[0]).toEqual(['r1', 'src/a.ts', 5]);
    await w.get('[data-testid="context-package-attach"]').trigger('click');
    await flushPromises();
    expect(ipcClient.contextPackageRender).toHaveBeenCalledWith('g1', manifest().packageId);
    expect(w.emitted('attach')?.[0]).toEqual(['nostd-context-abcdef12.md', '# nostd context package\n']);
  });

  it('needs explicit paths in manual mode and reports insufficient budget', async () => {
    vi.mocked(ipcClient.contextRetrieve).mockRejectedValue(
      new Error('Invalid input: insufficient_budget: required instructions need 900'),
    );
    const w = mountSection('manual');
    await flushPromises();
    const build = w.get('[data-testid="context-package-build"]');
    expect((build.element as HTMLButtonElement).disabled).toBe(true);
    await w.get('#ctxpkg-paths').setValue('src/a.ts');
    expect((build.element as HTMLButtonElement).disabled).toBe(false);
    await build.trigger('click');
    await flushPromises();
    expect(vi.mocked(ipcClient.contextRetrieve).mock.calls[0][0].explicitPaths).toEqual(['src/a.ts']);
    expect(w.get('[role="alert"]').text()).toContain('Insufficient budget');
  });

  it('cancels an in-flight build when the repository changes or on unmount', async () => {
    vi.mocked(ipcClient.contextRetrieve).mockReturnValue(new Promise(() => undefined));
    const w = mountSection();
    await flushPromises();
    await w.get('[data-testid="context-package-build"]').trigger('click');
    const op = vi.mocked(ipcClient.contextRetrieve).mock.calls[0][0].opId;
    await w.setProps({ repoId: 'r2' });
    expect(ipcClient.contextIndexCancel).toHaveBeenCalledWith(op);
    expect(w.get('[data-testid="context-package-build"]').text()).toBe('Build');
    await w.get('[data-testid="context-package-build"]').trigger('click');
    const op2 = vi.mocked(ipcClient.contextRetrieve).mock.calls[1][0].opId;
    w.unmount();
    expect(ipcClient.contextIndexCancel).toHaveBeenCalledWith(op2);
  });

  it('shows the not-indexed hint', async () => {
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValue({
      workspaceId: 'g1',
      storageWarning: null,
      repos: [],
    });
    const w = mountSection();
    await flushPromises();
    expect(w.get('[data-testid="context-package-index"]').text()).toBe(
      'Not indexed; enable in Settings → Context index',
    );
  });
});
