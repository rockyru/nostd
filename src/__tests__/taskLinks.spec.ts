import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import type { GitHubPullRequest, TaskLink } from '../ipc/types';
import { ciResultText, pullLinksByUrl, taskLinkChipLabel } from '../utils/taskLinks';
import * as ipcClient from '../ipc/client';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    taskLinksForPulls: vi.fn(),
    taskLinkRecordCi: vi.fn(),
  };
});

const PR_URL = 'https://github.com/o/r/pull/7';

const link = (over: Partial<TaskLink> = {}): TaskLink => ({
  id: 'l1',
  taskId: 't1',
  taskKey: 'TASK-0001',
  taskTitle: 'Login',
  specId: 's1',
  specKey: 'SPEC-002',
  kind: 'pull_request',
  url: PR_URL,
  repoId: 'r1',
  reviewRunId: 'rev-1',
  createdMs: 1,
  ...over,
});

describe('task link helpers', () => {
  it('labels chips with and without a spec', () => {
    expect(taskLinkChipLabel(link())).toBe('Task TASK-0001 · SPEC-002');
    expect(taskLinkChipLabel(link({ specKey: null }))).toBe('Task TASK-0001');
  });

  it('keeps the first pull request link per URL and ignores other kinds', () => {
    const m = pullLinksByUrl([
      link({ kind: 'commit', url: 'abc1234' }),
      link({ id: 'a' }),
      link({ id: 'b' }),
    ]);
    expect(m.size).toBe(1);
    expect(m.get(PR_URL)?.id).toBe('a');
  });

  it('never states CI results by colour alone', () => {
    expect(ciResultText('pass', 1)).toBe('CI passed (1 run); recorded as evidence.');
    expect(ciResultText('fail', 2)).toContain('CI failed (2 runs)');
  });
});

describe('PullRequestsView task chips', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.clearAllMocks();
  });

  it('shows the chip on a linked PR and records CI only on click', async () => {
    const { useGitHubStore } = await import('../stores/github');
    const { useWorkspaceStore } = await import('../stores/workspace');
    const { useOpsStore } = await import('../stores/ops');
    const { useTasksStore } = await import('../stores/tasks');
    const store = useWorkspaceStore();
    store.workspaceGroups = [
      { id: 'g1', name: 'W', activeRepoId: 'r1', lastOpenedMs: 0, repos: [] },
    ];
    store.activeGroupId = 'g1';
    const github = useGitHubStore();
    const pull: GitHubPullRequest = {
      number: 7,
      title: 'A very long pull request title that must wrap in a narrow inspector',
      state: 'open',
      draft: false,
      author: 'me',
      headRef: 'feat/x',
      baseRef: 'main',
      htmlUrl: PR_URL,
      createdAt: '2026-01-01T00:00:00Z',
      updatedAt: '2026-01-01T00:00:00Z',
    };
    const other = { ...pull, number: 8, htmlUrl: 'https://github.com/o/r/pull/8' };
    github.binding = { workspaceId: 'r1', owner: 'o', repo: 'r', source: 'manual', updatedAtMs: 0 };
    github.pulls = [pull, other];
    vi.mocked(ipcClient.taskLinksForPulls).mockResolvedValue([link()]);
    vi.mocked(ipcClient.taskLinkRecordCi).mockResolvedValue({
      result: 'pass',
      commitSha: 'abc',
      runCount: 2,
      evidence: [],
    });
    const PullRequestsView = (await import('../features/ops/PullRequestsView.vue')).default;
    const wrapper = mount(PullRequestsView);
    await flushPromises();
    expect(ipcClient.taskLinksForPulls).toHaveBeenCalledWith('g1', [PR_URL, other.htmlUrl]);
    const chips = wrapper.findAll('[data-testid="pr-task-chip"]');
    expect(chips).toHaveLength(1);
    expect(chips[0].text()).toBe('Task TASK-0001 · SPEC-002');
    expect(ipcClient.taskLinkRecordCi).not.toHaveBeenCalled();

    useOpsStore().selectPull(7);
    await flushPromises();
    expect(wrapper.get('[data-testid="pr-detail-links"]').text()).toContain('Task TASK-0001');
    await wrapper.get('[data-testid="pr-record-ci"]').trigger('click');
    await flushPromises();
    expect(ipcClient.taskLinkRecordCi).toHaveBeenCalledWith('g1', 't1', PR_URL);
    expect(wrapper.text()).toContain('CI passed (2 runs)');

    await wrapper.get('button[aria-label="Open task TASK-0001 in Agents"]').trigger('click');
    expect(useTasksStore().agentsFocus).toMatchObject({ view: 'tasks', id: 't1' });
    expect(store.mode).toBe('agents');

    useOpsStore().selectPull(8);
    await flushPromises();
    expect(wrapper.find('[data-testid="pr-record-ci"]').exists()).toBe(false);
    wrapper.unmount();
  });
});
