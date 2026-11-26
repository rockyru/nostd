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
    writeFile: vi.fn(),
    detectExternalEditors: vi.fn(),
    openInExternalEditor: vi.fn(),
  };
});

describe('workspace store', () => {
  beforeEach(() => {
    setActivePinia(createPinia());
    vi.resetAllMocks();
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

    store.closeTab('README.md');
    expect(store.openTabs).toHaveLength(0);
    expect(store.activeTabPath).toBeNull();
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
});
