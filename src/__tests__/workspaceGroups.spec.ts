import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useWorkspaceStore } from '../stores/workspace';
import * as ipcClient from '../ipc/client';
import type { WorkspaceGroup } from '../ipc/types';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    pickWorkspaceFolder: vi.fn(),
    openWorkspace: vi.fn(),
    listDirectory: vi.fn(),
    listRecentWorkspaces: vi.fn(),
    loadWorkspaceSession: vi.fn(),
    getAppSettings: vi.fn(),
    detectExternalEditors: vi.fn(),
    gitStatus: vi.fn(),
    gitBranches: vi.fn(),
    gitWorktrees: vi.fn(),
    listWorkspaceGroups: vi.fn(),
    createWorkspaceGroup: vi.fn(),
    renameWorkspaceGroup: vi.fn(),
    deleteWorkspaceGroup: vi.fn(),
    addRepoToWorkspaceGroup: vi.fn(),
    removeRepoFromWorkspaceGroup: vi.fn(),
    activateWorkspaceGroup: vi.fn(),
    searchWorkspace: vi.fn(),
    readFile: vi.fn(),
    repoSearch: vi.fn(),
    repoGitStatus: vi.fn(),
    repoListDirectory: vi.fn(),
  };
});

const api = { workspaceId: 'w-api', name: 'pulse-api', canonicalPath: '/src/pulse-api', role: null, defaultBranch: null, dependsOn: [] };
const web = { workspaceId: 'w-web', name: 'pulse-web', canonicalPath: '/src/pulse-web', role: null, defaultBranch: null, dependsOn: [] };

function group(over: Partial<WorkspaceGroup> = {}): WorkspaceGroup {
  return {
    id: 'g-pulse',
    name: 'PULSE Engineering',
    activeRepoId: 'w-web',
    lastOpenedMs: 2,
    repos: [api, web],
    ...over,
  };
}

const settings = {
  theme: 'dark',
  editorFontSize: 13,
  terminalFontSize: 13,
  showTerminal: false,
  sidebarPanel: 'explorer',
  lastWorkspacePath: null,
} as unknown as Awaited<ReturnType<typeof ipcClient.getAppSettings>>;

describe('workspace groups', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.resetAllMocks();
    vi.mocked(ipcClient.detectExternalEditors).mockResolvedValue([]);
    vi.mocked(ipcClient.getAppSettings).mockResolvedValue(settings);
    vi.mocked(ipcClient.listRecentWorkspaces).mockResolvedValue([]);
    vi.mocked(ipcClient.loadWorkspaceSession).mockResolvedValue(null);
    vi.mocked(ipcClient.listDirectory).mockResolvedValue([]);
    vi.mocked(ipcClient.gitStatus).mockResolvedValue({
      isRepo: false,
      branch: null,
      headSha: null,
      dirty: false,
      ahead: 0,
      behind: 0,
      entries: [],
    });
    vi.mocked(ipcClient.openWorkspace).mockImplementation(async (path: string) => ({
      canonicalPath: path,
      name: path.split('/').pop() ?? path,
    }));
  });

  it('restores the most recent workspace and opens its active repository on launch', async () => {
    vi.mocked(ipcClient.listWorkspaceGroups).mockResolvedValue([
      group(),
      group({ id: 'g-old', name: 'SURI', lastOpenedMs: 1, repos: [] }),
    ]);
    const store = useWorkspaceStore();
    await store.initApp();

    expect(store.activeGroup?.name).toBe('PULSE Engineering');
    expect(ipcClient.openWorkspace).toHaveBeenCalledWith('/src/pulse-web');
    expect(store.workspace?.canonicalPath).toBe('/src/pulse-web');
  });

  it('wraps the last opened folder in a workspace the first time', async () => {
    vi.mocked(ipcClient.getAppSettings).mockResolvedValue({
      ...settings,
      lastWorkspacePath: '/src/pulse-api',
    });
    vi.mocked(ipcClient.listWorkspaceGroups)
      .mockResolvedValueOnce([])
      .mockResolvedValue([group({ name: 'pulse-api', repos: [api], activeRepoId: 'w-api' })]);
    vi.mocked(ipcClient.createWorkspaceGroup).mockResolvedValue(
      group({ name: 'pulse-api', repos: [], activeRepoId: null }),
    );
    vi.mocked(ipcClient.addRepoToWorkspaceGroup).mockResolvedValue(
      group({ name: 'pulse-api', repos: [api], activeRepoId: 'w-api' }),
    );

    const store = useWorkspaceStore();
    await store.initApp();

    expect(ipcClient.createWorkspaceGroup).toHaveBeenCalledWith('pulse-api');
    expect(ipcClient.addRepoToWorkspaceGroup).toHaveBeenCalledWith('g-pulse', '/src/pulse-api');
    expect(store.activeGroup?.repos).toHaveLength(1);
  });

  it('switches repositories within a workspace and workspaces without reopening the same folder', async () => {
    vi.mocked(ipcClient.listWorkspaceGroups).mockResolvedValue([group()]);
    const store = useWorkspaceStore();
    await store.initApp();
    vi.mocked(ipcClient.openWorkspace).mockClear();

    vi.mocked(ipcClient.activateWorkspaceGroup).mockResolvedValueOnce(
      group({ activeRepoId: 'w-api' }),
    );
    await store.switchRepository('w-api');
    expect(ipcClient.activateWorkspaceGroup).toHaveBeenCalledWith('g-pulse', 'w-api');
    expect(ipcClient.openWorkspace).toHaveBeenCalledWith('/src/pulse-api');

    // Switching to the workspace that's already focused on this folder doesn't reopen it.
    vi.mocked(ipcClient.openWorkspace).mockClear();
    vi.mocked(ipcClient.activateWorkspaceGroup).mockResolvedValueOnce(
      group({ activeRepoId: 'w-api' }),
    );
    await store.switchWorkspaceGroup('g-pulse');
    expect(ipcClient.openWorkspace).not.toHaveBeenCalled();
  });

  it('adds a picked folder to the current workspace, or creates one when there is none', async () => {
    vi.mocked(ipcClient.listWorkspaceGroups).mockResolvedValue([]);
    vi.mocked(ipcClient.pickWorkspaceFolder).mockResolvedValue('/src/pulse-api');
    vi.mocked(ipcClient.createWorkspaceGroup).mockResolvedValue(
      group({ id: 'g-new', name: 'pulse-api', repos: [], activeRepoId: null }),
    );
    vi.mocked(ipcClient.addRepoToWorkspaceGroup).mockResolvedValue(
      group({ id: 'g-new', name: 'pulse-api', repos: [api], activeRepoId: 'w-api' }),
    );
    const store = useWorkspaceStore();
    await store.initApp();

    await store.openWorkspaceFolderDialog();
    expect(ipcClient.createWorkspaceGroup).toHaveBeenCalledWith('pulse-api');
    expect(ipcClient.addRepoToWorkspaceGroup).toHaveBeenCalledWith('g-new', '/src/pulse-api');
    expect(store.activeGroupId).toBe('g-new');
    expect(store.workspace?.canonicalPath).toBe('/src/pulse-api');

    vi.mocked(ipcClient.pickWorkspaceFolder).mockResolvedValue('/src/pulse-web');
    vi.mocked(ipcClient.addRepoToWorkspaceGroup).mockResolvedValue(
      group({ id: 'g-new', name: 'pulse-api', repos: [api, web], activeRepoId: 'w-web' }),
    );
    await store.addRepositoryDialog();
    expect(ipcClient.createWorkspaceGroup).toHaveBeenCalledTimes(1);
    expect(store.activeGroup?.repos.map((r) => r.name)).toEqual(['pulse-api', 'pulse-web']);
    expect(store.workspace?.canonicalPath).toBe('/src/pulse-web');
  });

  it('searches every repository, tags matches, and opens a match in another repository', async () => {
    vi.mocked(ipcClient.listWorkspaceGroups).mockResolvedValue([group()]);
    vi.mocked(ipcClient.searchWorkspace).mockResolvedValue({
      matches: [{ relativePath: 'src/App.vue', lineNumber: 3, column: 1, lineText: 'login()' }],
      truncated: false,
      engine: 'rg',
    });
    vi.mocked(ipcClient.repoSearch).mockResolvedValue({
      matches: [{ relativePath: 'routes/api.php', lineNumber: 9, column: 1, lineText: 'login' }],
      truncated: true,
      engine: 'rg',
    });
    vi.mocked(ipcClient.readFile).mockResolvedValue({
      relativePath: 'routes/api.php',
      content: '<?php\n',
      sizeBytes: 6,
      modifiedMs: 1,
    } as Awaited<ReturnType<typeof ipcClient.readFile>>);
    const store = useWorkspaceStore();
    await store.initApp();
    expect(store.focusedRepoId).toBe('w-web');

    await store.runSearch('login');
    expect(ipcClient.repoSearch).toHaveBeenCalledWith('w-api', 'login', false, 150);
    expect(store.searchResults.map((m) => `${m.repoName}:${m.relativePath}`)).toEqual([
      'pulse-web:src/App.vue',
      'pulse-api:routes/api.php',
    ]);
    expect(store.searchTruncated).toBe(true);

    // Focused-only search skips the other repositories.
    vi.mocked(ipcClient.repoSearch).mockClear();
    store.searchAllRepos = false;
    await store.runSearch('login');
    expect(ipcClient.repoSearch).not.toHaveBeenCalled();
    expect(store.searchResults).toHaveLength(1);

    vi.mocked(ipcClient.activateWorkspaceGroup).mockResolvedValueOnce(group({ activeRepoId: 'w-api' }));
    await store.openSearchMatch({
      relativePath: 'routes/api.php',
      lineNumber: 9,
      column: 1,
      lineText: 'login',
      repoId: 'w-api',
      repoName: 'pulse-api',
    });
    expect(ipcClient.openWorkspace).toHaveBeenLastCalledWith('/src/pulse-api');
    expect(store.focusedRepoId).toBe('w-api');
    expect(store.activeTabPath).toBe('routes/api.php');
  });

  it('loads Git status and read-only trees for repositories that are not focused', async () => {
    vi.mocked(ipcClient.listWorkspaceGroups).mockResolvedValue([group()]);
    vi.mocked(ipcClient.repoGitStatus).mockResolvedValue({
      isRepo: true,
      branch: 'main',
      headSha: 'abc',
      dirty: true,
      ahead: 0,
      behind: 0,
      entries: [{ path: 'a.php', status: 'M', staged: false }],
    } as unknown as Awaited<ReturnType<typeof ipcClient.repoGitStatus>>);
    vi.mocked(ipcClient.repoListDirectory).mockResolvedValue([
      { name: 'routes', relativePath: 'routes', isDir: true, isSymlink: false, sizeBytes: null },
    ]);
    const store = useWorkspaceStore();
    await store.initApp();

    await store.refreshRepoStatuses();
    expect(ipcClient.repoGitStatus).toHaveBeenCalledWith('w-api');
    expect(ipcClient.repoGitStatus).not.toHaveBeenCalledWith('w-web');
    expect(store.repoStatuses['w-api']?.branch).toBe('main');

    await store.toggleRepoDirectory('w-api', 'routes');
    expect(ipcClient.repoListDirectory).toHaveBeenCalledWith('w-api', 'routes');
    expect(store.repoExpanded['w-api']?.routes).toBe(true);
    expect(store.repoEntries['w-api']?.routes).toHaveLength(1);
  });

  it('deleting the active workspace falls back to the next one', async () => {
    vi.mocked(ipcClient.listWorkspaceGroups).mockResolvedValue([
      group(),
      group({ id: 'g-suri', name: 'SURI', repos: [] }),
    ]);
    vi.mocked(ipcClient.deleteWorkspaceGroup).mockResolvedValue();
    const store = useWorkspaceStore();
    await store.initApp();

    await store.deleteWorkspaceGroup('g-pulse');
    expect(store.workspaceGroups.map((g) => g.id)).toEqual(['g-suri']);
    expect(store.activeGroupId).toBe('g-suri');
  });
});
