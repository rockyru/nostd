import { beforeEach, describe, expect, it, vi } from 'vitest';
import { flushPromises, mount } from '@vue/test-utils';
import { createPinia, setActivePinia } from 'pinia';
import ContextIndexCard from '../features/settings/ContextIndexCard.vue';
import { useWorkspaceStore } from '../stores/workspace';
import * as ipcClient from '../ipc/client';
import type { ContextRepoIndexStatus } from '../ipc/types';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    contextIndexStatus: vi.fn(),
    contextIndexEnable: vi.fn(async () => undefined),
    contextIndexStart: vi.fn(async () => 'op-1'),
    contextIndexCancel: vi.fn(async () => true),
    contextIndexClear: vi.fn(async () => undefined),
    onContextIndexProgress: vi.fn(async () => () => undefined),
  };
});

const row = (over: Partial<ContextRepoIndexStatus>): ContextRepoIndexStatus => ({
  repoId: 'r1',
  name: 'api',
  enabled: false,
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

describe('ContextIndexCard', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.clearAllMocks();
    const store = useWorkspaceStore();
    store.workspaceGroups = [
      {
        id: 'g1',
        name: 'W',
        activeRepoId: 'r1',
        lastOpenedMs: 0,
        repos: [
          {
            workspaceId: 'r1',
            name: 'api',
            canonicalPath: '/src/api',
            role: null,
            defaultBranch: null,
            dependsOn: [],
          },
        ],
      },
    ];
    store.activeGroupId = 'g1';
  });

  it('lists repositories off by default and opts one in by id', async () => {
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValue({
      workspaceId: 'g1',
      repos: [row({})],
      storageWarning: null,
    });
    const wrapper = mount(ContextIndexCard);
    await flushPromises();
    expect(ipcClient.contextIndexStatus).toHaveBeenCalledWith('g1');
    expect(wrapper.text()).toContain('Not indexed');
    expect(wrapper.text()).toContain('0 files · 0 chunks');
    const index = wrapper.get('button[aria-label="Index api"]');
    expect(index.attributes('disabled')).toBeDefined();
    await wrapper.get('input[aria-label="Enable context index for api"]').trigger('change');
    await flushPromises();
    expect(ipcClient.contextIndexEnable).toHaveBeenCalledWith('g1', 'r1', true);
    wrapper.unmount();
  });

  it('releases the progress listener when unmounted before listen resolves', async () => {
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValue({
      workspaceId: 'g1',
      repos: [],
      storageWarning: null,
    });
    const unlisten = vi.fn();
    let resolveListen: (fn: () => void) => void = () => undefined;
    vi.mocked(ipcClient.onContextIndexProgress).mockImplementationOnce(
      () => new Promise((resolve) => (resolveListen = resolve)),
    );
    const wrapper = mount(ContextIndexCard);
    wrapper.unmount();
    resolveListen(unlisten);
    await flushPromises();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });

  it('shows progress with a cancel control, and rebuild/clear when ready', async () => {
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValueOnce({
      workspaceId: 'g1',
      repos: [
        row({ enabled: true, status: 'indexing', opId: 'op-9', filesDone: 1, filesTotal: 4 }),
      ],
      storageWarning: null,
    });
    const wrapper = mount(ContextIndexCard);
    await flushPromises();
    expect(wrapper.text()).toContain('Indexing 25%');
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValue({
      workspaceId: 'g1',
      repos: [row({ enabled: true, status: 'ready', fileCount: 3, chunkCount: 5 })],
      storageWarning: null,
    });
    await wrapper.get('button[aria-label="Cancel indexing api"]').trigger('click');
    await flushPromises();
    expect(ipcClient.contextIndexCancel).toHaveBeenCalledWith('op-9');
    expect(wrapper.text()).toContain('Ready');
    await wrapper.get('button[aria-label="Rebuild api"]').trigger('click');
    await flushPromises();
    expect(ipcClient.contextIndexStart).toHaveBeenCalledWith('g1', ['r1'], true);
    await wrapper.get('button[aria-label="Clear context index of api"]').trigger('click');
    await flushPromises();
    expect(ipcClient.contextIndexClear).toHaveBeenCalledWith('g1', 'r1');
    wrapper.unmount();
  });

  it('shows the read-only MCP command line for enabled repositories', async () => {
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValue({
      workspaceId: 'g1',
      repos: [row({ enabled: true, status: 'ready', fileCount: 3 })],
      storageWarning: null,
    });
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    const wrapper = mount(ContextIndexCard);
    await flushPromises();
    const cmd = 'nostd-context serve --mcp --workspace g1 --repo r1';
    expect(wrapper.get('[data-testid="mcp-command"]').text()).toBe(cmd);
    await wrapper.get('[data-testid="mcp-copy"]').trigger('click');
    await flushPromises();
    expect(writeText).toHaveBeenCalledWith(cmd);
    expect(wrapper.text()).toContain('Command copied.');
    wrapper.unmount();
  });

  it('has no MCP command line until a repository is enabled', async () => {
    vi.mocked(ipcClient.contextIndexStatus).mockResolvedValue({
      workspaceId: 'g1',
      repos: [row({})],
      storageWarning: null,
    });
    const wrapper = mount(ContextIndexCard);
    await flushPromises();
    expect(wrapper.find('[data-testid="mcp-command"]').exists()).toBe(false);
    expect(wrapper.text()).toContain('Enable and index a repository');
    wrapper.unmount();
  });
});
