import { beforeEach, describe, expect, it, vi } from 'vitest';
import { createPinia, setActivePinia } from 'pinia';
import { useWorkspaceStore } from '../stores/workspace';
import * as ipcClient from '../ipc/client';

vi.mock('../ipc/client', async (importOriginal) => {
  const actual = await importOriginal<typeof import('../ipc/client')>();
  return {
    ...actual,
    pickWorkspaceFolder: vi.fn(),
    openWorkspace: vi.fn(),
    listDirectory: vi.fn(),
    readFile: vi.fn(),
    readMediaFile: vi.fn(),
    openHtmlInBrowser: vi.fn(),
    agentReadFile: vi.fn(),
    agentReadMediaFile: vi.fn(),
    agentOpenHtmlInBrowser: vi.fn(),
    writeFile: vi.fn(),
    listRecentWorkspaces: vi.fn(),
    setWorkspacePinned: vi.fn(),
    removeRecentWorkspace: vi.fn(),
    loadWorkspaceSession: vi.fn(),
    saveOpenTabs: vi.fn(),
    saveDirtyBuffer: vi.fn(),
    clearDirtyBuffer: vi.fn(),
    getAppSettings: vi.fn(),
    updateAppSettings: vi.fn(),
    searchWorkspace: vi.fn(),
    gitStatus: vi.fn(),
    gitBranches: vi.fn(),
    gitFileDiff: vi.fn(),
    gitWorktrees: vi.fn(),
    gitWorktreeCreate: vi.fn(),
    gitWorktreeRemove: vi.fn(),
    detectExternalEditors: vi.fn(),
    openInExternalEditor: vi.fn(),
  };
});

describe('workspace store', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.resetAllMocks();
    vi.mocked(ipcClient.listRecentWorkspaces).mockResolvedValue([]);
    vi.mocked(ipcClient.loadWorkspaceSession).mockResolvedValue(null);
    vi.mocked(ipcClient.saveOpenTabs).mockResolvedValue();
    vi.mocked(ipcClient.saveDirtyBuffer).mockResolvedValue();
    vi.mocked(ipcClient.clearDirtyBuffer).mockResolvedValue();
    vi.mocked(ipcClient.gitStatus).mockResolvedValue({
      isRepo: false,
      branch: null,
      headSha: null,
      dirty: false,
      ahead: 0,
      behind: 0,
      entries: [],
    });
  });

  it('opens workspace, loads file, tracks dirty edits, saves atomically, and toggles diff', async () => {
    vi.mocked(ipcClient.openWorkspace).mockResolvedValue({
      canonicalPath: '/tmp/sample-workspace',
      name: 'sample-workspace',
    });
    vi.mocked(ipcClient.listDirectory).mockResolvedValue([
      {
        name: 'src',
        relativePath: 'src',
        isDir: true,
        isSymlink: false,
        sizeBytes: null,
      },
      {
        name: 'README.md',
        relativePath: 'README.md',
        isDir: false,
        isSymlink: false,
        sizeBytes: 42,
      },
    ]);
    vi.mocked(ipcClient.readFile).mockResolvedValue({
      relativePath: 'README.md',
      content: '# Hello\n',
      sizeBytes: 8,
      modifiedMs: 1000,
    });
    vi.mocked(ipcClient.writeFile).mockResolvedValue({
      relativePath: 'README.md',
      sizeBytes: 14,
      modifiedMs: 2000,
    });

    const store = useWorkspaceStore();
    await store.openWorkspacePath('/tmp/sample-workspace');

    expect(store.workspace?.name).toBe('sample-workspace');
    expect(store.entriesByDir['']).toHaveLength(2);

    await store.openFile('README.md');
    expect(store.activeTab?.language).toBe('markdown');
    expect(store.activeTab?.dirty).toBe(false);

    store.updateTabContent('README.md', '# Hello world\n');
    expect(store.activeTab?.dirty).toBe(true);

    store.toggleDiffMode();
    expect(store.diffMode).toBe(true);

    const saved = await store.saveActiveTab();
    expect(saved).toBe(true);
    expect(store.activeTab?.dirty).toBe(false);
    expect(store.activeTab?.savedContent).toBe('# Hello world\n');

    // Typing while a save is in flight: only the written text counts as saved.
    store.updateTabContent('README.md', 'one');
    let finish: (v: { relativePath: string; sizeBytes: number; modifiedMs: number }) => void = () => {};
    vi.mocked(ipcClient.writeFile).mockReturnValueOnce(new Promise((r) => (finish = r)));
    const pending = store.saveActiveTab();
    store.updateTabContent('README.md', 'one two');
    finish({ relativePath: 'README.md', sizeBytes: 3, modifiedMs: 3000 });
    expect(await pending).toBe(true);
    expect(store.activeTab?.savedContent).toBe('one');
    expect(store.activeTab?.content).toBe('one two');
    expect(store.activeTab?.dirty).toBe(true);

    store.closeTab('README.md');
    expect(store.openTabs).toHaveLength(0);
    expect(store.activeTabPath).toBeNull();
  });

  it('opens images and PDFs in the media viewer, binary files as unsupported, and HTML in the browser', async () => {
    vi.mocked(ipcClient.readMediaFile).mockResolvedValueOnce({
      relativePath: 'docs/arch.png',
      mimeType: 'image/png',
      dataBase64: 'iVBORw0KGgo=',
      sizeBytes: 8,
    });
    const store = useWorkspaceStore();

    await store.openFile('docs/arch.png');
    expect(ipcClient.readFile).not.toHaveBeenCalled();
    expect(store.activeTab?.view).toBe('image');
    expect(store.activeTab?.media?.mimeType).toBe('image/png');
    expect(store.activeTab?.dirty).toBe(false);

    vi.mocked(ipcClient.readMediaFile).mockResolvedValueOnce({
      relativePath: 'report.PDF',
      mimeType: 'application/pdf',
      dataBase64: 'JVBERg==',
      sizeBytes: 4,
    });
    await store.openFile('report.PDF');
    expect(store.activeTab?.view).toBe('pdf');

    // A binary file that isn't a known media type: explanatory tab, no error.
    vi.mocked(ipcClient.readFile).mockRejectedValueOnce({
      code: 'BINARY_OR_INVALID_UTF8',
      message: 'Binary file: build/app.wasm',
    });
    await store.openFile('build/app.wasm');
    expect(store.activeTab?.view).toBe('unsupported');
    expect(store.errorBanner).toBeNull();
    expect(store.openTabs).toHaveLength(3);

    vi.mocked(ipcClient.openHtmlInBrowser).mockResolvedValueOnce();
    await store.openInBrowser('site/index.html');
    expect(ipcClient.openHtmlInBrowser).toHaveBeenCalledWith('site/index.html');
  });

  it('opens agent files from the open folder normally and from an agent worktree read-only', async () => {
    vi.mocked(ipcClient.openWorkspace).mockResolvedValue({
      canonicalPath: '/src/app',
      name: 'app',
    });
    vi.mocked(ipcClient.listDirectory).mockResolvedValue([]);
    const store = useWorkspaceStore();
    await store.openWorkspacePath('/src/app');
    store.workspaceId = 'ws-1';

    // Non-isolated session: normal tab, HTML goes to the browser.
    vi.mocked(ipcClient.readFile).mockResolvedValueOnce({
      relativePath: 'src/main.ts',
      content: 'x',
      sizeBytes: 1,
      modifiedMs: 1,
    });
    await store.openAgentFile('/src/app', '/src/app/src/main.ts');
    expect(store.activeTab?.relativePath).toBe('src/main.ts');
    expect(store.activeTab?.agentSource).toBeFalsy();
    vi.mocked(ipcClient.openHtmlInBrowser).mockResolvedValueOnce();
    await store.openAgentFile(null, 'site/index.html');
    expect(ipcClient.openHtmlInBrowser).toHaveBeenCalledWith('site/index.html');

    // Isolated session: read from its worktree, read-only, never persisted.
    const wt = '/src/app-wt-abc';
    vi.mocked(ipcClient.agentReadFile).mockResolvedValueOnce({
      relativePath: 'docs/plan.md',
      content: '# Plan',
      sizeBytes: 6,
      modifiedMs: 2,
    });
    vi.mocked(ipcClient.saveOpenTabs).mockClear();
    await store.openAgentFile(wt, `${wt}/docs/plan.md`);
    expect(ipcClient.agentReadFile).toHaveBeenCalledWith(wt, 'docs/plan.md');
    expect(store.activeTab?.relativePath).toBe(`${wt}/docs/plan.md`);
    expect(store.activeTab?.content).toBe('# Plan');
    expect(store.activeTab?.agentSource).toEqual({ workdir: wt, relativePath: 'docs/plan.md' });
    expect(store.activeTab?.name).toBe('plan.md · app-wt-abc');
    expect(await store.saveActiveTab()).toBe(false);
    expect(ipcClient.writeFile).not.toHaveBeenCalled();
    // Opening another file persists the tab list; the agent tab is left out.
    vi.mocked(ipcClient.readFile).mockResolvedValueOnce({
      relativePath: 'README.md',
      content: 'r',
      sizeBytes: 1,
      modifiedMs: 1,
    });
    await store.openFile('README.md');
    const persisted = vi.mocked(ipcClient.saveOpenTabs).mock.calls.at(-1)?.[1] ?? [];
    expect(persisted.map((t) => t.relativePath)).toEqual(['src/main.ts', 'README.md']);

    vi.mocked(ipcClient.agentReadMediaFile).mockResolvedValueOnce({
      relativePath: 'out/chart.png',
      mimeType: 'image/png',
      dataBase64: 'iVBORw0KGgo=',
      sizeBytes: 8,
    });
    await store.openAgentFile(wt, 'out/chart.png');
    expect(store.activeTab?.view).toBe('image');
    expect(store.activeTab?.agentSource?.workdir).toBe(wt);

    vi.mocked(ipcClient.agentOpenHtmlInBrowser).mockResolvedValueOnce();
    await store.openAgentFile(wt, 'out/report.html');
    expect(ipcClient.agentOpenHtmlInBrowser).toHaveBeenCalledWith(wt, 'out/report.html');

    // Absolute paths outside the session folder are refused.
    await store.openAgentFile(wt, '/etc/hosts');
    expect(store.errorBanner).toContain('outside the agent');
  });

  it('surfaces typed IPC errors in errorBanner', async () => {
    vi.mocked(ipcClient.readFile).mockRejectedValue({
      code: 'PATH_ESCAPE',
      message: 'Path escapes workspace boundary: ../secret.txt',
    });

    const store = useWorkspaceStore();
    await store.openFile('../secret.txt');

    expect(store.errorBanner).toBe('[PATH_ESCAPE] Path escapes workspace boundary: ../secret.txt');
  });

  it('restores saved tabs and recovers unsaved dirty buffers from session', async () => {
    vi.mocked(ipcClient.openWorkspace).mockResolvedValue({
      canonicalPath: '/tmp/vue-repo',
      name: 'vue-repo',
    });
    vi.mocked(ipcClient.listDirectory).mockResolvedValue([]);
    vi.mocked(ipcClient.loadWorkspaceSession).mockResolvedValue({
      workspace: {
        id: 'ws-1',
        canonicalPath: '/tmp/vue-repo',
        name: 'vue-repo',
        pinned: true,
        lastOpenedMs: 1000,
      },
      tabs: [
        {
          relativePath: 'src/App.vue',
          tabOrder: 0,
          cursorLine: 2,
          cursorCol: 1,
          isActive: true,
        },
      ],
      dirtyBuffers: [
        {
          relativePath: 'src/App.vue',
          content: '<template>Recovered</template>',
          baseModifiedMs: 500,
          updatedAtMs: 900,
        },
      ],
    });
    vi.mocked(ipcClient.readFile).mockResolvedValue({
      relativePath: 'src/App.vue',
      content: '<template>OnDisk</template>',
      sizeBytes: 27,
      modifiedMs: 500,
    });

    const store = useWorkspaceStore();
    await store.openWorkspacePath('/tmp/vue-repo');

    expect(store.workspaceId).toBe('ws-1');
    expect(store.openTabs).toHaveLength(1);
    expect(store.activeTab?.content).toBe('<template>Recovered</template>');
    expect(store.activeTab?.savedContent).toBe('<template>OnDisk</template>');
    expect(store.activeTab?.dirty).toBe(true);
    expect(store.activeTab?.recoveredFromBackup).toBe(true);
    expect(store.statusMessage).toContain('recovered 1 unsaved buffer');
  });

  it('handles external file conflicts with reload and force overwrite options', async () => {
    vi.mocked(ipcClient.openWorkspace).mockResolvedValue({
      canonicalPath: '/tmp/conflict-repo',
      name: 'conflict-repo',
    });
    vi.mocked(ipcClient.listDirectory).mockResolvedValue([]);
    vi.mocked(ipcClient.readFile)
      .mockResolvedValueOnce({
        relativePath: 'notes.txt',
        content: 'v1',
        sizeBytes: 2,
        modifiedMs: 100,
      })
      .mockResolvedValueOnce({
        relativePath: 'notes.txt',
        content: 'v2-disk',
        sizeBytes: 7,
        modifiedMs: 200,
      })
      .mockResolvedValueOnce({
        relativePath: 'notes.txt',
        content: 'v2-disk',
        sizeBytes: 7,
        modifiedMs: 200,
      });

    vi.mocked(ipcClient.writeFile)
      .mockRejectedValueOnce({
        code: 'FILE_CONFLICT',
        message: 'File modified externally on disk: notes.txt',
      })
      .mockResolvedValueOnce({
        relativePath: 'notes.txt',
        sizeBytes: 8,
        modifiedMs: 300,
      });

    const store = useWorkspaceStore();
    await store.openWorkspacePath('/tmp/conflict-repo');
    await store.openFile('notes.txt');

    store.updateTabContent('notes.txt', 'v2-local');
    await store.handleFsChanged({ paths: ['notes.txt'], kind: 'changed' });
    expect(store.activeTab?.externalChangeDetected).toBe(true);

    const rejected = await store.saveActiveTab(false);
    expect(rejected).toBe(false);
    expect(store.errorBanner).toContain('FILE_CONFLICT');

    const forced = await store.saveActiveTab(true);
    expect(forced).toBe(true);
    expect(store.activeTab?.externalChangeDetected).toBe(false);
    expect(store.activeTab?.modifiedMs).toBe(300);

    await store.reloadTabFromDisk('notes.txt');
    expect(store.activeTab?.content).toBe('v2-disk');
    expect(store.activeTab?.dirty).toBe(false);
  });

  it('runs workspace search, opens Git diffs, handles dirty worktree errors, and persists settings', async () => {
    vi.mocked(ipcClient.openWorkspace).mockResolvedValue({
      canonicalPath: '/tmp/laravel-repo',
      name: 'laravel-repo',
    });
    vi.mocked(ipcClient.listDirectory).mockResolvedValue([]);
    vi.mocked(ipcClient.searchWorkspace).mockResolvedValue({
      matches: [
        {
          relativePath: 'routes/web.php',
          lineNumber: 18,
          column: 5,
          lineText: "Route::get('/health', HealthController::class);",
        },
      ],
      truncated: false,
      engine: 'ripgrep',
    });
    vi.mocked(ipcClient.readFile).mockResolvedValue({
      relativePath: 'routes/web.php',
      content: '<?php\n// content\n',
      sizeBytes: 17,
      modifiedMs: 400,
    });
    vi.mocked(ipcClient.gitStatus).mockResolvedValue({
      isRepo: true,
      branch: 'feat/phase-1',
      headSha: 'abc1234',
      dirty: true,
      ahead: 0,
      behind: 0,
      entries: [
        {
          relativePath: 'routes/web.php',
          indexStatus: ' ',
          worktreeStatus: 'M',
          staged: false,
          unstaged: true,
          untracked: false,
        },
      ],
    });
    vi.mocked(ipcClient.gitBranches).mockResolvedValue([
      {
        name: 'feat/phase-1',
        headSha: 'abc1234',
        upstream: null,
        isCurrent: true,
      },
    ]);
    vi.mocked(ipcClient.gitWorktrees).mockResolvedValue([]);
    vi.mocked(ipcClient.gitFileDiff).mockResolvedValue({
      relativePath: 'routes/web.php',
      staged: false,
      originalContent: '<?php\n// old\n',
      modifiedContent: '<?php\n// content\n',
      isNewFile: false,
      isDeleted: false,
    });
    vi.mocked(ipcClient.gitWorktreeRemove).mockRejectedValue({
      code: 'GIT_DIRTY_WORKTREE',
      message: 'Refusing to remove dirty git worktree: /tmp/laravel-repo-wt-feat',
    });
    vi.mocked(ipcClient.updateAppSettings).mockImplementation(async (s) => s);

    const store = useWorkspaceStore();
    await store.openWorkspacePath('/tmp/laravel-repo');

    await store.runSearch('HealthController');
    expect(store.searchResults).toHaveLength(1);
    await store.openSearchMatch(store.searchResults[0]);
    expect(store.activeTabPath).toBe('routes/web.php');
    expect(store.revealLine).toBe(18);

    await store.refreshGit();
    expect(store.gitSummary?.branch).toBe('feat/phase-1');

    await store.openGitDiff('routes/web.php', false);
    expect(store.diffMode).toBe(true);
    expect(store.activeTab?.diffOriginalContent).toBe('<?php\n// old\n');

    const removed = await store.removeWorktree('/tmp/laravel-repo-wt-feat');
    expect(removed).toBe(false);
    expect(store.errorBanner).toContain('GIT_DIRTY_WORKTREE');

    await store.updateSettings({ theme: 'light', editorFontSize: 15 });
    expect(store.settings.theme).toBe('light');
    expect(document.documentElement.dataset.theme).toBe('light');
  });

  it('defaults mode to editor and switches between editor, agents, and ops', () => {
    const store = useWorkspaceStore();
    expect(store.mode).toBe('editor');

    store.setMode('agents');
    expect(store.mode).toBe('agents');

    store.setMode('ops');
    expect(store.mode).toBe('ops');

    store.setMode('editor');
    expect(store.mode).toBe('editor');
  });
});
