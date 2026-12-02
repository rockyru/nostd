import { computed, ref } from 'vue';
import { acceptHMRUpdate, defineStore } from 'pinia';
import {
  activateWorkspaceGroup,
  addRepoToWorkspaceGroup,
  createWorkspaceGroup as ipcCreateWorkspaceGroup,
  deleteWorkspaceGroup as ipcDeleteWorkspaceGroup,
  listWorkspaceGroups,
  repoGitStatus,
  repoWorktrees as fetchRepoWorktrees,
  repoWorktreeRemove,
  repoListDirectory,
  repoSearch,
  removeRepoFromWorkspaceGroup,
  updateWorkspaceGroupRepo,
  renameWorkspaceGroup as ipcRenameWorkspaceGroup,
  clearDirtyBuffer,
  createDirectory,
  deleteEntry as ipcDeleteEntry,
  detectExternalEditors,
  formatIpcError,
  getAppSettings,
  gitBranches,
  gitFileDiff,
  gitStatus,
  gitWorktreeCreate,
  gitWorktreeRemove,
  gitWorktrees,
  listDirectory,
  listRecentWorkspaces,
  loadWorkspaceSession,
  openInExternalEditor as ipcOpenInExternalEditor,
  openWorkspace as ipcOpenWorkspace,
  pickWorkspaceFolder,
  agentOpenHtmlInBrowser,
  agentReadFile,
  agentGitFileDiff,
  agentReadMediaFile,
  ipcErrorCode,
  openHtmlInBrowser,
  readFile,
  readMediaFile,
  removeRecentWorkspace,
  saveDirtyBuffer,
  saveOpenTabs,
  searchWorkspace,
  setWorkspacePinned,
  updateAppSettings,
  writeFile,
} from '../ipc/client';
import type {
  AppSettings,
  DirEntry,
  FileContent,
  ExternalEditorId,
  ExternalEditorInfo,
  GitBranchInfo,
  GitStatusSummary,
  RepoWorktreeInfo,
  GitWorktreeInfo,
  PersistedTab,
  SearchMatch,
  SidebarPanelId,
  WorkspaceFsEventPayload,
  WorkspaceGroup,
  WorkspaceGroupRepoUpdate,
  WorkspaceInfo,
  WorkspaceRecord,
} from '../ipc/types';
import { detectLanguage } from '../features/editor/monacoWorkers';
import { fileOpenKind } from '../utils/fileKind';
import { toWorkspaceRelative } from '../utils/toolDiff';
import {
  DEFAULT_AGENT_WORKFLOW_CONFIG,
  normalizeAgentWorkflowConfig,
} from '../utils/agentWorkflow';

export interface EditorTab {
  relativePath: string;
  name: string;
  content: string;
  savedContent: string;
  language: string;
  dirty: boolean;
  modifiedMs: number | null;
  recoveredFromBackup: boolean;
  externalChangeDetected: boolean;
  diffOriginalContent: string | null;
  diffLabel: string | null;
  /**
   * How the tab is shown. Missing means `text` (Monaco). `image`/`pdf` use
   * the media viewer; `unsupported` is a binary file the editor can't show.
   */
  view?: 'text' | 'image' | 'pdf' | 'unsupported';
  /** Bytes for `image`/`pdf` tabs. */
  media?: { mimeType: string; dataBase64: string; sizeBytes: number } | null;
  /**
   * Set for a read-only file from an agent's own folder (isolated worktree or
   * another repository). Such tabs are keyed by absolute path, can't be
   * saved, and aren't restored on the next launch.
   */
  agentSource?: { workdir: string; relativePath: string } | null;
}

/** A read-only tab that shows a file in the media viewer (no text content). */
export function makeViewerTab(
  relativePath: string,
  view: 'image' | 'pdf' | 'unsupported',
  media: EditorTab['media'] = null,
): EditorTab {
  return {
    relativePath,
    name: relativePath.split('/').pop() ?? relativePath,
    content: '',
    savedContent: '',
    language: 'plaintext',
    dirty: false,
    modifiedMs: null,
    recoveredFromBackup: false,
    externalChangeDetected: false,
    diffOriginalContent: null,
    diffLabel: null,
    view,
    media,
  };
}

export type AppMode = 'editor' | 'agents' | 'ops';

const DEFAULT_SETTINGS: AppSettings = {
  theme: 'dark',
  editorFontSize: 13,
  terminalFontSize: 12,
  showTerminal: true,
  sidebarPanel: 'explorer',
  lastWorkspacePath: null,
  terminalTheme: 'match',
  agentWorkflow: { ...DEFAULT_AGENT_WORKFLOW_CONFIG },
};

export const useWorkspaceStore = defineStore('workspace', () => {
  const workspace = ref<WorkspaceInfo | null>(null);
  const workspaceId = ref<string | null>(null);
  const recentWorkspaces = ref<WorkspaceRecord[]>([]);
  /** Named workspaces (groups of repositories), most recently used first. */
  const workspaceGroups = ref<WorkspaceGroup[]>([]);
  const activeGroupId = ref<string | null>(null);
  const activeGroup = computed(
    () => workspaceGroups.value.find((g) => g.id === activeGroupId.value) ?? null,
  );
  /** Repository of the current workspace that the editor is focused on. */
  const focusedRepoId = computed(
    () =>
      activeGroup.value?.repos.find((r) => r.canonicalPath === workspace.value?.canonicalPath)
        ?.workspaceId ?? null,
  );
  /** Git status of every repository in the current workspace (W4). */
  const repoStatuses = ref<Record<string, GitStatusSummary | null>>({});
  /**
   * Whether a workspace repository (or the focused folder when `repoId` is
   * null) is a Git repository. Unknown status counts as Git so nothing is
   * blocked before the first status load.
   */
  function repoIsGit(repoId?: string | null): boolean {
    const id = repoId ?? focusedRepoId.value;
    const status =
      id && id !== focusedRepoId.value
        ? repoStatuses.value[id]
        : (gitSummary.value ?? (id ? repoStatuses.value[id] : null));
    return status ? status.isRepo : true;
  }
  /** Worktrees per workspace repository (W6); `null` when listing failed. */
  const repoWorktreeLists = ref<Record<string, RepoWorktreeInfo[] | null>>({});
  /** Read-only trees of the workspace's other repositories, by repo then directory. */
  const repoEntries = ref<Record<string, Record<string, DirEntry[]>>>({});
  const repoExpanded = ref<Record<string, Record<string, boolean>>>({});
  /** Search every repository of the workspace instead of only the focused one. */
  const searchAllRepos = ref(true);
  const settings = ref<AppSettings>({ ...DEFAULT_SETTINGS });
  const mode = ref<AppMode>('editor');

  const entriesByDir = ref<Record<string, DirEntry[]>>({});
  const expandedDirs = ref<Record<string, boolean>>({});
  const openTabs = ref<EditorTab[]>([]);
  const activeTabPath = ref<string | null>(null);
  const secondaryTabPath = ref<string | null>(null);
  const diffMode = ref(false);
  const filePreviewMode = ref(false);
  const pendingNewFileDir = ref<string | null>(null);
  const pendingCreateMode = ref<'file' | 'folder'>('file');
  const externalEditors = ref<ExternalEditorInfo[]>([]);
  const errorBanner = ref<string | null>(null);
  const statusMessage = ref('Ready');
  const cursorPosition = ref({ line: 1, column: 1 });
  const revealLine = ref<number | null>(null);
  const revealSeq = ref(0);

  const searchQuery = ref('');
  const searchCaseSensitive = ref(false);
  const searchResults = ref<SearchMatch[]>([]);
  const searchTruncated = ref(false);
  const searchEngine = ref<string>('');
  const searchLoading = ref(false);

  const gitSummary = ref<GitStatusSummary | null>(null);
  const gitBranchList = ref<GitBranchInfo[]>([]);
  const gitWorktreeList = ref<GitWorktreeInfo[]>([]);
  const gitLoading = ref(false);

  const dirtyTimers = new Map<string, ReturnType<typeof setTimeout>>();

  const activeTab = computed(
    () => openTabs.value.find((t) => t.relativePath === activeTabPath.value) ?? null,
  );
  const secondaryTab = computed(
    () => openTabs.value.find((t) => t.relativePath === secondaryTabPath.value) ?? null,
  );

  function applyTheme(theme: AppSettings['theme']): void {
    if (typeof document !== 'undefined') {
      document.documentElement.dataset.theme = theme;
    }
  }

  function clearError(): void {
    errorBanner.value = null;
  }

  function setError(err: unknown): void {
    errorBanner.value = formatIpcError(err);
  }

  function clearDirtyTimers(): void {
    for (const timer of dirtyTimers.values()) {
      clearTimeout(timer);
    }
    dirtyTimers.clear();
  }

  async function refreshExternalEditors(): Promise<void> {
    try {
      externalEditors.value = await detectExternalEditors();
    } catch (err) {
      setError(err);
    }
  }

  async function refreshRecentWorkspaces(): Promise<void> {
    try {
      const list = await listRecentWorkspaces();
      const seenPaths = new Set<string>();
      const deduped: WorkspaceRecord[] = [];
      for (const ws of list) {
        const normPath = ws.canonicalPath.replace(/\/+/g, '/').replace(/\/+$/, '').toLowerCase();
        if (seenPaths.has(normPath)) continue;
        seenPaths.add(normPath);
        deduped.push(ws);
      }
      recentWorkspaces.value = deduped;
    } catch {
      // Non-fatal in test/headless contexts
    }
  }

  async function initApp(): Promise<void> {
    await refreshExternalEditors();
    try {
      const loaded = await getAppSettings();
      settings.value = {
        ...loaded,
        // Settings is a dialog now, not a sidebar panel.
        sidebarPanel: loaded.sidebarPanel === 'settings' ? 'explorer' : loaded.sidebarPanel,
        agentWorkflow: normalizeAgentWorkflowConfig(loaded.agentWorkflow),
      };
      applyTheme(loaded.theme);
    } catch {
      applyTheme(settings.value.theme);
    }
    await refreshRecentWorkspaces();
    await refreshWorkspaceGroups();

    const lastPath = settings.value.lastWorkspacePath;
    const lastGroup = workspaceGroups.value[0] ?? null;
    if (lastGroup) {
      // Restore the most recently used workspace and its active repository.
      activeGroupId.value = lastGroup.id;
      const repo =
        lastGroup.repos.find((r) => r.workspaceId === lastGroup.activeRepoId) ??
        lastGroup.repos[0];
      if (repo) {
        try {
          await openWorkspacePath(repo.canonicalPath);
        } catch {
          errorBanner.value = null;
        }
      }
    } else if (lastPath) {
      // First run with workspaces: wrap the last folder in a workspace of its own.
      try {
        await openWorkspacePath(lastPath);
        if (workspace.value) {
          const g = await ipcCreateWorkspaceGroup(workspace.value.name);
          await addRepoToWorkspaceGroup(g.id, workspace.value.canonicalPath);
          activeGroupId.value = g.id;
          await refreshWorkspaceGroups();
        }
      } catch {
        // Ignore stale lastWorkspacePath on startup
        errorBanner.value = null;
      }
    }
  }

  async function refreshRepoStatuses(): Promise<void> {
    const g = activeGroup.value;
    if (!g) {
      repoStatuses.value = {};
      return;
    }
    const next: Record<string, GitStatusSummary | null> = {};
    await Promise.all(
      g.repos.map(async (r) => {
        if (r.workspaceId === focusedRepoId.value && gitSummary.value) {
          next[r.workspaceId] = gitSummary.value;
          return;
        }
        try {
          next[r.workspaceId] = await repoGitStatus(r.workspaceId);
        } catch {
          next[r.workspaceId] = null;
        }
      }),
    );
    repoStatuses.value = next;
    await refreshRepoWorktrees();
  }

  async function refreshRepoWorktrees(): Promise<void> {
    const g = activeGroup.value;
    if (!g) {
      repoWorktreeLists.value = {};
      return;
    }
    const next: Record<string, RepoWorktreeInfo[] | null> = {};
    await Promise.all(
      g.repos.map(async (r) => {
        try {
          next[r.workspaceId] = await fetchRepoWorktrees(r.workspaceId);
        } catch {
          next[r.workspaceId] = null;
        }
      }),
    );
    repoWorktreeLists.value = next;
  }

  /** Removes a clean, unused agent worktree of one repository. */
  async function removeRepoWorktree(repoId: string, worktreePath: string): Promise<boolean> {
    try {
      clearError();
      await repoWorktreeRemove(repoId, worktreePath);
      statusMessage.value = `Removed worktree ${worktreePath}`;
      if (repoId === focusedRepoId.value) await refreshGit();
      await refreshRepoWorktrees();
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  async function loadRepoDirectory(repoId: string, relativePath = ''): Promise<void> {
    try {
      const list = await repoListDirectory(repoId, relativePath);
      repoEntries.value = {
        ...repoEntries.value,
        [repoId]: { ...(repoEntries.value[repoId] ?? {}), [relativePath]: list },
      };
    } catch (err) {
      setError(err);
    }
  }

  async function toggleRepoDirectory(repoId: string, relativePath: string): Promise<void> {
    const cur = repoExpanded.value[repoId] ?? {};
    const open = !cur[relativePath];
    repoExpanded.value = { ...repoExpanded.value, [repoId]: { ...cur, [relativePath]: open } };
    if (open && !repoEntries.value[repoId]?.[relativePath]) {
      await loadRepoDirectory(repoId, relativePath);
    }
  }

  /** Opens a file from another repository: focus moves there, then the file opens. */
  async function openRepoFile(repoId: string, relativePath: string, line?: number): Promise<void> {
    if (repoId !== focusedRepoId.value) {
      await switchRepository(repoId);
    }
    await openFile(relativePath, line);
  }

  async function refreshWorkspaceGroups(): Promise<void> {
    try {
      workspaceGroups.value = await listWorkspaceGroups();
    } catch {
      // Non-fatal in test/headless contexts
    }
  }

  function replaceGroup(g: WorkspaceGroup): void {
    const i = workspaceGroups.value.findIndex((x) => x.id === g.id);
    if (i >= 0) workspaceGroups.value.splice(i, 1, g);
    else workspaceGroups.value.unshift(g);
  }

  function activeRepoOf(g: WorkspaceGroup) {
    return g.repos.find((r) => r.workspaceId === g.activeRepoId) ?? g.repos[0] ?? null;
  }

  /**
   * Switches the current workspace. Only the editor focus moves: agents,
   * terminals and dev servers of other workspaces keep running.
   */
  async function switchWorkspaceGroup(groupId: string): Promise<void> {
    try {
      clearError();
      const g = await activateWorkspaceGroup(groupId);
      replaceGroup(g);
      activeGroupId.value = g.id;
      const repo = activeRepoOf(g);
      if (repo && repo.canonicalPath !== workspace.value?.canonicalPath) {
        await openWorkspacePath(repo.canonicalPath);
      }
    } catch (err) {
      setError(err);
    }
  }

  /** Focuses another repository of the current workspace (tabs restore per repository). */
  async function switchRepository(workspaceId: string): Promise<void> {
    const gid = activeGroupId.value;
    if (!gid) return;
    try {
      clearError();
      const g = await activateWorkspaceGroup(gid, workspaceId);
      replaceGroup(g);
      const repo = g.repos.find((r) => r.workspaceId === workspaceId);
      if (repo && repo.canonicalPath !== workspace.value?.canonicalPath) {
        await openWorkspacePath(repo.canonicalPath);
      }
    } catch (err) {
      setError(err);
    }
  }

  async function createWorkspaceGroup(name: string): Promise<WorkspaceGroup | null> {
    try {
      clearError();
      const g = await ipcCreateWorkspaceGroup(name);
      replaceGroup(g);
      activeGroupId.value = g.id;
      return g;
    } catch (err) {
      setError(err);
      return null;
    }
  }

  async function renameWorkspaceGroup(groupId: string, name: string): Promise<void> {
    try {
      clearError();
      replaceGroup(await ipcRenameWorkspaceGroup(groupId, name));
    } catch (err) {
      setError(err);
    }
  }

  /** Removes the grouping only; repository folders, tabs and sessions are kept. */
  async function deleteWorkspaceGroup(groupId: string): Promise<void> {
    try {
      clearError();
      await ipcDeleteWorkspaceGroup(groupId);
      workspaceGroups.value = workspaceGroups.value.filter((g) => g.id !== groupId);
      if (activeGroupId.value === groupId) {
        activeGroupId.value = workspaceGroups.value[0]?.id ?? null;
      }
    } catch (err) {
      setError(err);
    }
  }

  /** Adds a folder to the current workspace (creating one if needed) and opens it. */
  async function addRepositoryPath(path: string): Promise<void> {
    try {
      clearError();
      let gid = activeGroupId.value;
      if (!gid) {
        const name = path.replace(/\/+$/, '').split('/').pop() || 'Workspace';
        const created = await ipcCreateWorkspaceGroup(name);
        gid = created.id;
        activeGroupId.value = gid;
      }
      const g = await addRepoToWorkspaceGroup(gid, path);
      replaceGroup(g);
      const repo = activeRepoOf(g);
      if (repo) await openWorkspacePath(repo.canonicalPath);
    } catch (err) {
      setError(err);
    }
  }

  async function addRepositoryDialog(): Promise<void> {
    try {
      clearError();
      const selected = await pickWorkspaceFolder();
      if (selected) await addRepositoryPath(selected);
    } catch (err) {
      setError(err);
    }
  }

  async function removeRepository(workspaceId: string): Promise<void> {
    const gid = activeGroupId.value;
    if (!gid) return;
    try {
      clearError();
      const g = await removeRepoFromWorkspaceGroup(gid, workspaceId);
      replaceGroup(g);
      const repo = activeRepoOf(g);
      if (repo && repo.canonicalPath !== workspace.value?.canonicalPath) {
        await openWorkspacePath(repo.canonicalPath);
      }
    } catch (err) {
      setError(err);
    }
  }

  /** Saves role, default branch and dependencies; returns false when rejected (e.g. a cycle). */
  async function updateRepository(
    workspaceId: string,
    update: WorkspaceGroupRepoUpdate,
  ): Promise<boolean> {
    const gid = activeGroupId.value;
    if (!gid) return false;
    try {
      clearError();
      replaceGroup(await updateWorkspaceGroupRepo(gid, workspaceId, update));
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  async function updateSettings(patch: Partial<AppSettings>): Promise<void> {
    const next: AppSettings = {
      ...settings.value,
      ...patch,
      agentWorkflow: normalizeAgentWorkflowConfig(
        patch.agentWorkflow ?? settings.value.agentWorkflow,
      ),
    };
    settings.value = next;
    applyTheme(next.theme);
    try {
      const saved = await updateAppSettings(next);
      settings.value = {
        ...saved,
        agentWorkflow: normalizeAgentWorkflowConfig(saved.agentWorkflow ?? next.agentWorkflow),
      };
      applyTheme(settings.value.theme);
    } catch (err) {
      setError(err);
    }
  }

  function setSidebarPanel(panel: SidebarPanelId): void {
    void updateSettings({ sidebarPanel: panel });
    if (panel === 'git' && workspace.value) {
      void refreshGit();
    }
  }

  function setMode(next: AppMode): void {
    mode.value = next;
  }

  async function pinWorkspace(id: string, pinned: boolean): Promise<void> {
    try {
      clearError();
      await setWorkspacePinned(id, pinned);
      await refreshRecentWorkspaces();
    } catch (err) {
      setError(err);
    }
  }

  async function forgetWorkspace(id: string): Promise<void> {
    try {
      clearError();
      await removeRecentWorkspace(id);
      await refreshRecentWorkspaces();
    } catch (err) {
      setError(err);
    }
  }

  async function persistTabsNow(): Promise<void> {
    if (!workspaceId.value) return;
    // Read-only agent-folder tabs are not part of the folder's session.
    const payload: PersistedTab[] = openTabs.value
      .filter((tab) => !tab.agentSource)
      .map((tab, idx) => ({
        relativePath: tab.relativePath,
        tabOrder: idx,
        cursorLine: tab.relativePath === activeTabPath.value ? cursorPosition.value.line : 1,
        cursorCol: tab.relativePath === activeTabPath.value ? cursorPosition.value.column : 1,
        isActive: tab.relativePath === activeTabPath.value,
      }));
    try {
      await saveOpenTabs(workspaceId.value, payload);
    } catch {
      // Non-fatal background session persistence
    }
  }

  async function openWorkspaceFolderDialog(): Promise<void> {
    try {
      clearError();
      const selected = await pickWorkspaceFolder();
      if (selected) {
        // Folders always open as a repository of the current workspace.
        await addRepositoryPath(selected);
      }
    } catch (err) {
      setError(err);
    }
  }

  async function openWorkspacePath(path: string): Promise<void> {
    try {
      clearError();
      clearDirtyTimers();

      const info = await ipcOpenWorkspace(path);
      workspace.value = info;
      settings.value.lastWorkspacePath = info.canonicalPath;
      entriesByDir.value = {};
      expandedDirs.value = {};
      openTabs.value = [];
      activeTabPath.value = null;
      diffMode.value = false;
      searchResults.value = [];
      searchTruncated.value = false;
      gitSummary.value = null;
      gitBranchList.value = [];
      gitWorktreeList.value = [];

      await loadDirectory('');
      await refreshRecentWorkspaces();

      let recoveredCount = 0;
      let session = null;
      try {
        session = await loadWorkspaceSession(info.canonicalPath);
      } catch {
        session = null;
      }

      if (session) {
        workspaceId.value = session.workspace.id;
        const dirtyMap = new Map(session.dirtyBuffers.map((b) => [b.relativePath, b]));
        const restoredTabs: EditorTab[] = [];
        let desiredActive: string | null = null;

        for (const ptab of session.tabs) {
          try {
            const mediaTab = await loadMediaTab(ptab.relativePath);
            if (mediaTab) {
              restoredTabs.push(mediaTab);
              if (ptab.isActive) desiredActive = mediaTab.relativePath;
              continue;
            }
            const diskFile = await readFile(ptab.relativePath);
            const dirtyEntry = dirtyMap.get(ptab.relativePath);
            const name = diskFile.relativePath.split('/').pop() ?? diskFile.relativePath;
            const recovered = dirtyEntry !== undefined && dirtyEntry.content !== diskFile.content;
            if (recovered) {
              recoveredCount += 1;
            }
            restoredTabs.push({
              relativePath: diskFile.relativePath,
              name,
              content: recovered ? dirtyEntry.content : diskFile.content,
              savedContent: diskFile.content,
              language: detectLanguage(diskFile.relativePath),
              dirty: recovered,
              modifiedMs: diskFile.modifiedMs,
              recoveredFromBackup: recovered,
              externalChangeDetected:
                recovered &&
                dirtyEntry?.baseModifiedMs !== null &&
                dirtyEntry?.baseModifiedMs !== undefined &&
                diskFile.modifiedMs !== dirtyEntry.baseModifiedMs,
              diffOriginalContent: null,
              diffLabel: null,
            });
            if (ptab.isActive) {
              desiredActive = diskFile.relativePath;
            }
          } catch {
            // Skip files removed or unreadable since previous session
          }
        }

        // Recover any dirty buffers that were not in editor_tabs yet
        for (const buf of session.dirtyBuffers) {
          if (restoredTabs.some((t) => t.relativePath === buf.relativePath)) {
            continue;
          }
          try {
            const diskFile = await readFile(buf.relativePath);
            if (buf.content === diskFile.content) continue;
            recoveredCount += 1;
            const name = diskFile.relativePath.split('/').pop() ?? diskFile.relativePath;
            restoredTabs.push({
              relativePath: diskFile.relativePath,
              name,
              content: buf.content,
              savedContent: diskFile.content,
              language: detectLanguage(diskFile.relativePath),
              dirty: true,
              modifiedMs: diskFile.modifiedMs,
              recoveredFromBackup: true,
              externalChangeDetected:
                buf.baseModifiedMs !== null && diskFile.modifiedMs !== buf.baseModifiedMs,
              diffOriginalContent: null,
              diffLabel: null,
            });
          } catch {
            // Skip deleted files
          }
        }

        openTabs.value = restoredTabs;
        activeTabPath.value = desiredActive ?? restoredTabs[0]?.relativePath ?? null;
      } else {
        workspaceId.value = null;
      }

      void refreshGit();

      statusMessage.value =
        recoveredCount > 0
          ? `Opened ${info.name} (recovered ${recoveredCount} unsaved buffer${recoveredCount > 1 ? 's' : ''})`
          : `Opened ${info.name}`;
    } catch (err) {
      setError(err);
    }
  }

  async function loadDirectory(relativePath = ''): Promise<void> {
    try {
      clearError();
      const entries = await listDirectory(relativePath || undefined);
      entriesByDir.value = {
        ...entriesByDir.value,
        [relativePath]: entries,
      };
    } catch (err) {
      setError(err);
    }
  }

  async function toggleDirectory(relativePath: string): Promise<void> {
    const next = !expandedDirs.value[relativePath];
    expandedDirs.value = {
      ...expandedDirs.value,
      [relativePath]: next,
    };
    if (next && !entriesByDir.value[relativePath]) {
      await loadDirectory(relativePath);
    }
  }

  async function createFile(relativePath: string): Promise<boolean> {
    const clean = relativePath.trim().replace(/^\/+/, '').replace(/\/+$/, '');
    if (!clean) return false;
    try {
      clearError();
      await writeFile(clean, '');
      const lastSlash = clean.lastIndexOf('/');
      const parentDir = lastSlash > 0 ? clean.slice(0, lastSlash) : '';
      if (parentDir) {
        expandedDirs.value = {
          ...expandedDirs.value,
          [parentDir]: true,
        };
      }
      await loadDirectory(parentDir);
      await openFile(clean);
      statusMessage.value = `Created ${clean}`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  async function createFolder(relativePath: string): Promise<boolean> {
    const clean = relativePath.trim().replace(/^\/+/, '').replace(/\/+$/, '');
    if (!clean) return false;
    try {
      clearError();
      const created = await createDirectory(clean);
      const lastSlash = created.lastIndexOf('/');
      const parentDir = lastSlash > 0 ? created.slice(0, lastSlash) : '';
      if (parentDir) {
        expandedDirs.value = {
          ...expandedDirs.value,
          [parentDir]: true,
        };
      }
      await loadDirectory(parentDir);
      expandedDirs.value = {
        ...expandedDirs.value,
        [created]: true,
      };
      await loadDirectory(created);
      statusMessage.value = `Created folder ${created}`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  async function deleteEntry(relativePath: string): Promise<boolean> {
    try {
      clearError();
      await ipcDeleteEntry(relativePath);
      const affectedTabs = openTabs.value.filter(
        (t) => t.relativePath === relativePath || t.relativePath.startsWith(`${relativePath}/`),
      );
      for (const tab of affectedTabs) {
        await closeTab(tab.relativePath);
      }
      const lastSlash = relativePath.lastIndexOf('/');
      const parentDir = lastSlash > 0 ? relativePath.slice(0, lastSlash) : '';
      await loadDirectory(parentDir);
      await refreshGit();
      statusMessage.value = `Deleted ${relativePath}`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  /** Image/PDF tab for media files; null for everything else. */
  async function loadMediaTab(relativePath: string): Promise<EditorTab | null> {
    const kind = fileOpenKind(relativePath);
    if (kind !== 'image' && kind !== 'pdf') return null;
    const media = await readMediaFile(relativePath);
    return makeViewerTab(media.relativePath, kind, {
      mimeType: media.mimeType,
      dataBase64: media.dataBase64,
      sizeBytes: media.sizeBytes,
    });
  }

  function addViewerTab(tab: EditorTab): void {
    openTabs.value = [...openTabs.value, tab];
    activeTabPath.value = tab.relativePath;
    statusMessage.value = `Opened ${tab.relativePath}`;
    void persistTabsNow();
  }

  /** Re-reads an image/PDF tab after the file changed on disk. */
  async function refreshViewerTab(tab: EditorTab): Promise<void> {
    if (tab.view !== 'image' && tab.view !== 'pdf') return;
    try {
      const fresh = await loadMediaTab(tab.relativePath);
      if (fresh) tab.media = fresh.media;
    } catch {
      // File removed or too large now; keep the last good image.
    }
  }

  /** True when `dir` is the open folder (or unset, meaning the open folder). */
  function isOpenFolder(dir: string | null | undefined): boolean {
    return !dir || dir === workspace.value?.canonicalPath;
  }

  /** Text of a file in an agent session's folder (the open folder or its own). */
  async function readSessionText(
    workdir: string | null | undefined,
    relativePath: string,
  ): Promise<FileContent> {
    return isOpenFolder(workdir) ? readFile(relativePath) : agentReadFile(workdir!, relativePath);
  }

  /**
   * Opens a file an agent produced. `path` may be absolute or relative to the
   * session folder `workdir`. HTML opens in the browser; images/PDFs in the
   * media viewer; anything else in the editor. Files in the open folder open
   * as normal tabs; files in an agent's own worktree/repository open
   * read-only.
   */
  async function openAgentFile(
    workdir: string | null | undefined,
    path: string,
    line?: number,
  ): Promise<void> {
    const root = workdir || workspace.value?.canonicalPath || null;
    const rel = toWorkspaceRelative(path, root);
    if (!rel) {
      errorBanner.value = `${path} is outside the agent's folder, so it can't be opened here.`;
      return;
    }
    const kind = fileOpenKind(rel);
    if (isOpenFolder(workdir)) {
      if (kind === 'html') await openInBrowser(rel);
      else await openFile(rel, line);
      return;
    }

    const folder = root!;
    const key = `${folder}/${rel}`;
    const existing = openTabs.value.find((t) => t.relativePath === key);
    if (existing) {
      activeTabPath.value = key;
      if (line !== undefined) {
        revealLine.value = line;
        revealSeq.value += 1;
      }
      return;
    }
    const label = `${rel.split('/').pop() ?? rel} · ${folder.split('/').pop() ?? folder}`;
    const agentSource = { workdir: folder, relativePath: rel };
    try {
      clearError();
      if (kind === 'html') {
        await agentOpenHtmlInBrowser(folder, rel);
        statusMessage.value = `Opened ${rel} in the browser`;
        return;
      }
      let tab: EditorTab;
      if (kind === 'image' || kind === 'pdf') {
        const media = await agentReadMediaFile(folder, rel);
        tab = makeViewerTab(key, kind, {
          mimeType: media.mimeType,
          dataBase64: media.dataBase64,
          sizeBytes: media.sizeBytes,
        });
      } else {
        try {
          const file = await agentReadFile(folder, rel);
          tab = {
            ...makeViewerTab(key, 'unsupported'),
            view: 'text',
            content: file.content,
            savedContent: file.content,
            language: detectLanguage(rel),
            modifiedMs: file.modifiedMs,
          };
        } catch (err) {
          if (ipcErrorCode(err) !== 'BINARY_OR_INVALID_UTF8') throw err;
          tab = makeViewerTab(key, 'unsupported');
        }
      }
      tab.name = label;
      tab.agentSource = agentSource;
      openTabs.value = [...openTabs.value, tab];
      activeTabPath.value = key;
      if (line !== undefined) {
        revealLine.value = line;
        revealSeq.value += 1;
      }
      statusMessage.value = `Opened ${rel} from ${folder} (read-only)`;
    } catch (err) {
      setError(err);
    }
  }

  /** Opens an `.html`/`.htm` workspace file in the default browser. */
  async function openInBrowser(relativePath: string): Promise<void> {
    try {
      clearError();
      await openHtmlInBrowser(relativePath);
      statusMessage.value = `Opened ${relativePath} in the browser`;
    } catch (err) {
      setError(err);
    }
  }

  async function openFile(relativePath: string, line?: number): Promise<void> {
    const existing = openTabs.value.find((t) => t.relativePath === relativePath);
    if (existing) {
      activeTabPath.value = existing.relativePath;
      if (line !== undefined) {
        revealLine.value = line;
        revealSeq.value += 1;
      }
      void persistTabsNow();
      return;
    }

    try {
      clearError();
      const mediaTab = await loadMediaTab(relativePath);
      if (mediaTab) {
        addViewerTab(mediaTab);
        return;
      }
      let file;
      try {
        file = await readFile(relativePath);
      } catch (err) {
        // Binary files the editor can't show open as an explanatory tab.
        if (ipcErrorCode(err) === 'BINARY_OR_INVALID_UTF8') {
          addViewerTab(makeViewerTab(relativePath, 'unsupported'));
          return;
        }
        throw err;
      }
      const name = relativePath.split('/').pop() ?? relativePath;
      const tab: EditorTab = {
        relativePath: file.relativePath,
        name,
        content: file.content,
        savedContent: file.content,
        language: detectLanguage(file.relativePath),
        dirty: false,
        modifiedMs: file.modifiedMs,
        recoveredFromBackup: false,
        externalChangeDetected: false,
        diffOriginalContent: null,
        diffLabel: null,
      };
      openTabs.value = [...openTabs.value, tab];
      activeTabPath.value = tab.relativePath;
      if (line !== undefined) {
        revealLine.value = line;
        revealSeq.value += 1;
      }
      statusMessage.value = `Loaded ${tab.relativePath}`;
      void persistTabsNow();
    } catch (err) {
      setError(err);
    }
  }

  function scheduleDirtyPersist(tab: EditorTab): void {
    if (!workspaceId.value) return;
    const key = tab.relativePath;
    const prev = dirtyTimers.get(key);
    if (prev) clearTimeout(prev);

    if (!tab.dirty) {
      dirtyTimers.delete(key);
      void clearDirtyBuffer(workspaceId.value, key).catch(() => {});
      return;
    }

    const wsId = workspaceId.value;
    const snapshot = tab.content;
    const baseMs = tab.modifiedMs;
    const timer = setTimeout(() => {
      dirtyTimers.delete(key);
      void saveDirtyBuffer(wsId, key, snapshot, baseMs).catch(() => {});
    }, 300);
    dirtyTimers.set(key, timer);
  }

  function updateTabContent(relativePath: string, content: string): void {
    const target = openTabs.value.find((t) => t.relativePath === relativePath);
    if (!target) return;
    target.content = content;
    target.dirty = content !== target.savedContent;
    if (!target.dirty) {
      target.recoveredFromBackup = false;
    }
    scheduleDirtyPersist(target);
  }

  /** Increments on every successful save (lets views re-check changed files). */
  const saveCount = ref(0);

  async function saveActiveTab(force = false): Promise<boolean> {
    const tab = activeTab.value;
    if (!tab) return false;
    if (tab.agentSource || (tab.view && tab.view !== 'text')) {
      statusMessage.value = `${tab.name} is read-only here`;
      return false;
    }

    try {
      clearError();
      // The user can keep typing while the write is in flight: only what was
      // sent counts as saved; later edits stay dirty and keep their backup.
      const written = tab.content;
      const result = await writeFile(
        tab.relativePath,
        written,
        tab.modifiedMs,
        force,
      );
      tab.savedContent = written;
      tab.dirty = tab.content !== written;
      tab.modifiedMs = result.modifiedMs;
      tab.recoveredFromBackup = false;
      tab.externalChangeDetected = false;
      tab.diffOriginalContent = null;
      tab.diffLabel = null;

      // Clean: drops the pending timer and the backup. Still dirty: backs up
      // the newer text against the new on-disk timestamp.
      scheduleDirtyPersist(tab);

      statusMessage.value = `Saved ${result.relativePath} (${result.sizeBytes} B)`;
      saveCount.value += 1;
      void refreshGit();
      return true;
    } catch (err) {
      if (
        typeof err === 'object' &&
        err !== null &&
        'code' in err &&
        (err as { code?: string }).code === 'FILE_CONFLICT'
      ) {
        tab.externalChangeDetected = true;
      }
      setError(err);
      return false;
    }
  }

  async function reloadTabFromDisk(relativePath: string): Promise<void> {
    const target = openTabs.value.find((t) => t.relativePath === relativePath);
    if (!target) return;
    if (target.view && target.view !== 'text') {
      await refreshViewerTab(target);
      return;
    }
    try {
      clearError();
      const fresh = await readFile(relativePath);
      target.content = fresh.content;
      target.savedContent = fresh.content;
      target.dirty = false;
      target.modifiedMs = fresh.modifiedMs;
      target.recoveredFromBackup = false;
      target.externalChangeDetected = false;
      if (workspaceId.value) {
        void clearDirtyBuffer(workspaceId.value, relativePath).catch(() => {});
      }
      statusMessage.value = `Reloaded ${relativePath} from disk`;
    } catch (err) {
      setError(err);
    }
  }

  async function handleFsChanged(payload: WorkspaceFsEventPayload): Promise<void> {
    if (!workspace.value) return;

    const dirsToRefresh = new Set<string>(['']);
    for (const rel of payload.paths) {
      const idx = rel.lastIndexOf('/');
      const parent = idx === -1 ? '' : rel.slice(0, idx);
      if (entriesByDir.value[parent] !== undefined) {
        dirsToRefresh.add(parent);
      }

      const openTab = openTabs.value.find((t) => t.relativePath === rel);
      if (!openTab) continue;
      if (openTab.view && openTab.view !== 'text') {
        await refreshViewerTab(openTab);
        continue;
      }

      try {
        const fresh = await readFile(rel);
        if (fresh.content === openTab.savedContent && fresh.modifiedMs === openTab.modifiedMs) {
          continue;
        }
        if (openTab.dirty) {
          openTab.externalChangeDetected = true;
        } else {
          openTab.content = fresh.content;
          openTab.savedContent = fresh.content;
          openTab.modifiedMs = fresh.modifiedMs;
          openTab.externalChangeDetected = false;
        }
      } catch {
        if (openTab.dirty) {
          openTab.externalChangeDetected = true;
        }
      }
    }

    for (const dir of dirsToRefresh) {
      if (entriesByDir.value[dir] !== undefined) {
        void loadDirectory(dir);
      }
    }
    void refreshGit();
  }

  function closeTab(relativePath: string): void {
    const idx = openTabs.value.findIndex((t) => t.relativePath === relativePath);
    if (idx === -1) return;

    const nextTabs = openTabs.value.filter((t) => t.relativePath !== relativePath);
    openTabs.value = nextTabs;

    if (activeTabPath.value === relativePath) {
      const fallback = nextTabs[Math.min(idx, nextTabs.length - 1)] ?? null;
      activeTabPath.value = fallback ? fallback.relativePath : null;
    }
    if (secondaryTabPath.value === relativePath) {
      secondaryTabPath.value = null;
    }
    void persistTabsNow();
  }

  function setActiveTab(relativePath: string): void {
    activeTabPath.value = relativePath;
    void persistTabsNow();
  }

  function setSecondaryTab(relativePath: string | null): void {
    secondaryTabPath.value = relativePath;
  }

  function toggleSplitEditor(): void {
    if (secondaryTabPath.value) {
      secondaryTabPath.value = null;
      return;
    }
    if (openTabs.value.length === 0) return;
    const other = openTabs.value.find((t) => t.relativePath !== activeTabPath.value);
    secondaryTabPath.value = other ? other.relativePath : activeTabPath.value;
  }

  function toggleDiffMode(): void {
    diffMode.value = !diffMode.value;
    if (!diffMode.value && activeTab.value) {
      activeTab.value.diffOriginalContent = null;
      activeTab.value.diffLabel = null;
    }
  }

  function setCursorPosition(line: number, column: number): void {
    cursorPosition.value = { line, column };
  }

  async function runSearch(query?: string): Promise<void> {
    if (!workspace.value) return;
    if (query !== undefined) {
      searchQuery.value = query;
    }
    try {
      clearError();
      searchLoading.value = true;
      const res = await searchWorkspace(searchQuery.value, searchCaseSensitive.value, 150);
      const g = activeGroup.value;
      const others =
        searchAllRepos.value && g ? g.repos.filter((r) => r.workspaceId !== focusedRepoId.value) : [];
      if (others.length === 0) {
        searchResults.value = res.matches;
        searchTruncated.value = res.truncated;
        searchEngine.value = res.engine;
        return;
      }
      const focused = g?.repos.find((r) => r.workspaceId === focusedRepoId.value);
      const tagged: SearchMatch[] = res.matches.map((m) => ({
        ...m,
        repoId: focused?.workspaceId,
        repoName: focused?.name ?? workspace.value?.name,
      }));
      let truncated = res.truncated;
      const query = searchQuery.value;
      const rest = await Promise.all(
        others.map(async (r) => {
          try {
            const out = await repoSearch(r.workspaceId, query, searchCaseSensitive.value, 150);
            truncated = truncated || out.truncated;
            return out.matches.map((m) => ({ ...m, repoId: r.workspaceId, repoName: r.name }));
          } catch {
            return [];
          }
        }),
      );
      searchResults.value = [...tagged, ...rest.flat()];
      searchTruncated.value = truncated;
      searchEngine.value = res.engine;
    } catch (err) {
      setError(err);
    } finally {
      searchLoading.value = false;
    }
  }

  async function openSearchMatch(match: SearchMatch): Promise<void> {
    if (match.repoId && match.repoId !== focusedRepoId.value) {
      await openRepoFile(match.repoId, match.relativePath, match.lineNumber);
      return;
    }
    await openFile(match.relativePath, match.lineNumber);
  }

  async function refreshGit(): Promise<void> {
    if (!workspace.value) return;
    try {
      gitLoading.value = true;
      const summary = await gitStatus();
      gitSummary.value = summary;
      if (summary.isRepo) {
        const [branches, worktrees] = await Promise.all([gitBranches(), gitWorktrees()]);
        gitBranchList.value = branches;
        gitWorktreeList.value = worktrees;
      } else {
        gitBranchList.value = [];
        gitWorktreeList.value = [];
      }
      void refreshRepoStatuses();
    } catch (err) {
      setError(err);
    } finally {
      gitLoading.value = false;
    }
  }

  async function openGitDiff(relativePath: string, staged: boolean): Promise<void> {
    try {
      clearError();
      const diff = await gitFileDiff(relativePath, staged);
      await openFile(relativePath);
      const tab = openTabs.value.find((t) => t.relativePath === relativePath);
      if (tab) {
        tab.diffOriginalContent = diff.originalContent;
        tab.diffLabel = staged ? 'HEAD vs Staged' : 'Index vs Working Tree';
      }
      diffMode.value = true;
      statusMessage.value = `Diff: ${relativePath} (${staged ? 'staged' : 'working tree'})`;
    } catch (err) {
      setError(err);
    }
  }

  /**
   * Diff of a file the agent changed, read from the session's own folder. In
   * the open folder this is `openGitDiff`; in a worktree or another repository
   * it opens a read-only tab for that folder's copy.
   */
  async function openAgentGitDiff(
    workdir: string | null | undefined,
    relativePath: string,
    staged: boolean,
  ): Promise<void> {
    if (isOpenFolder(workdir)) {
      await openGitDiff(relativePath, staged);
      return;
    }
    const folder = workdir!;
    try {
      clearError();
      const diff = await agentGitFileDiff(folder, relativePath, staged);
      const key = `${folder}/${relativePath}`;
      const label = `${relativePath.split('/').pop() ?? relativePath} · ${folder.split('/').pop() ?? folder}`;
      const tab: EditorTab = {
        ...makeViewerTab(key, 'unsupported'),
        view: 'text',
        content: diff.modifiedContent,
        savedContent: diff.modifiedContent,
        language: detectLanguage(relativePath),
      };
      tab.name = label;
      tab.agentSource = { workdir: folder, relativePath };
      tab.diffOriginalContent = diff.originalContent;
      tab.diffLabel = staged ? 'HEAD vs Staged' : 'Index vs Working Tree';
      openTabs.value = [...openTabs.value.filter((t) => t.relativePath !== key), tab];
      activeTabPath.value = key;
      diffMode.value = true;
      statusMessage.value = `Diff: ${relativePath} in ${folder.split('/').pop() ?? folder}`;
    } catch (err) {
      setError(err);
    }
  }

  async function createWorktree(
    branchName: string,
    createBranch: boolean,
    baseRef?: string,
  ): Promise<GitWorktreeInfo | null> {
    try {
      clearError();
      const created = await gitWorktreeCreate(branchName, createBranch, baseRef);
      await refreshGit();
      statusMessage.value = `Created worktree at ${created.path}`;
      return created;
    } catch (err) {
      setError(err);
      return null;
    }
  }

  async function removeWorktree(worktreePath: string): Promise<boolean> {
    try {
      clearError();
      await gitWorktreeRemove(worktreePath);
      await refreshGit();
      statusMessage.value = `Removed worktree ${worktreePath}`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
  }

  async function openInExternalEditor(editorId: ExternalEditorId): Promise<void> {
    if (!workspace.value) return;
    try {
      clearError();
      await ipcOpenInExternalEditor(editorId, activeTabPath.value ?? undefined);
      statusMessage.value = `Handed off to ${editorId}`;
    } catch (err) {
      setError(err);
    }
  }

  return {
    updateRepository,
    workspace,
    workspaceId,
    recentWorkspaces,
    workspaceGroups,
    activeGroupId,
    activeGroup,
    focusedRepoId,
    repoStatuses,
    repoIsGit,
    repoWorktreeLists,
    refreshRepoWorktrees,
    removeRepoWorktree,
    repoEntries,
    repoExpanded,
    searchAllRepos,
    refreshRepoStatuses,
    loadRepoDirectory,
    toggleRepoDirectory,
    openRepoFile,
    refreshWorkspaceGroups,
    switchWorkspaceGroup,
    switchRepository,
    createWorkspaceGroup,
    renameWorkspaceGroup,
    deleteWorkspaceGroup,
    addRepositoryPath,
    addRepositoryDialog,
    removeRepository,
    settings,
    mode,
    setMode,
    entriesByDir,
    expandedDirs,
    openTabs,
    activeTabPath,
    activeTab,
    secondaryTabPath,
    secondaryTab,
    diffMode,
    filePreviewMode,
    pendingNewFileDir,
    pendingCreateMode,
    externalEditors,
    errorBanner,
    statusMessage,
    cursorPosition,
    revealLine,
    revealSeq,
    searchQuery,
    searchCaseSensitive,
    searchResults,
    searchTruncated,
    searchEngine,
    searchLoading,
    gitSummary,
    gitBranchList,
    gitWorktreeList,
    gitLoading,
    clearError,
    initApp,
    updateSettings,
    setSidebarPanel,
    refreshExternalEditors,
    refreshRecentWorkspaces,
    pinWorkspace,
    forgetWorkspace,
    openWorkspaceFolderDialog,
    openWorkspacePath,
    loadDirectory,
    toggleDirectory,
    createFile,
    createFolder,
    deleteEntry,
    openFile,
    openInBrowser,
    openAgentFile,
    readSessionText,
    updateTabContent,
    saveActiveTab,
    saveCount,
    reloadTabFromDisk,
    handleFsChanged,
    closeTab,
    setActiveTab,
    setSecondaryTab,
    openAgentGitDiff,
    toggleSplitEditor,
    toggleDiffMode,
    setCursorPosition,
    runSearch,
    openSearchMatch,
    refreshGit,
    openGitDiff,
    createWorktree,
    removeWorktree,
    openInExternalEditor,
  };
});

if (import.meta.hot) {
  import.meta.hot.accept(acceptHMRUpdate(useWorkspaceStore, import.meta.hot));
}
