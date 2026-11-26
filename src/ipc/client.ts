import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import type {
  AppErrorPayload,
  AppSettings,
  DirEntry,
  ExternalEditorId,
  ExternalEditorInfo,
  FileContent,
  GitBranchInfo,
  GitFileDiff,
  GitStatusSummary,
  GitWorktreeInfo,
  PersistedTab,
  PtyDataPayload,
  PtyExitPayload,
  SaveResult,
  SearchResponse,
  WorkspaceFsEventPayload,
  WorkspaceInfo,
  WorkspaceRecord,
  WorkspaceSessionState,
} from './types';

export async function pickWorkspaceFolder(): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title: 'Open Project Folder',
  });
  return typeof selected === 'string' ? selected : null;
}

export async function openWorkspace(path: string): Promise<WorkspaceInfo> {
  return invoke<WorkspaceInfo>('open_workspace', { path });
}

export async function getWorkspace(): Promise<WorkspaceInfo | null> {
  return invoke<WorkspaceInfo | null>('get_workspace');
}

export async function listDirectory(relativePath?: string): Promise<DirEntry[]> {
  return invoke<DirEntry[]>('list_directory', {
    relativePath: relativePath ?? null,
  });
}

export async function readFile(relativePath: string): Promise<FileContent> {
  return invoke<FileContent>('read_file', { relativePath });
}

export async function writeFile(
  relativePath: string,
  content: string,
  expectedModifiedMs?: number | null,
  force?: boolean,
): Promise<SaveResult> {
  return invoke<SaveResult>('write_file', {
    relativePath,
    content,
    expectedModifiedMs: expectedModifiedMs ?? null,
    force: force ?? null,
  });
}

export async function listRecentWorkspaces(): Promise<WorkspaceRecord[]> {
  return invoke<WorkspaceRecord[]>('list_recent_workspaces');
}

export async function setWorkspacePinned(
  workspaceId: string,
  pinned: boolean,
): Promise<WorkspaceRecord> {
  return invoke<WorkspaceRecord>('set_workspace_pinned', { workspaceId, pinned });
}

export async function removeRecentWorkspace(workspaceId: string): Promise<void> {
  return invoke<void>('remove_recent_workspace', { workspaceId });
}

export async function loadWorkspaceSession(
  canonicalPath: string,
): Promise<WorkspaceSessionState | null> {
  return invoke<WorkspaceSessionState | null>('load_workspace_session', { canonicalPath });
}

export async function saveOpenTabs(workspaceId: string, tabs: PersistedTab[]): Promise<void> {
  return invoke<void>('save_open_tabs', { workspaceId, tabs });
}

export async function saveDirtyBuffer(
  workspaceId: string,
  relativePath: string,
  content: string,
  baseModifiedMs: number | null,
): Promise<void> {
  return invoke<void>('save_dirty_buffer', {
    workspaceId,
    relativePath,
    content,
    baseModifiedMs,
  });
}

export async function clearDirtyBuffer(
  workspaceId: string,
  relativePath: string,
): Promise<void> {
  return invoke<void>('clear_dirty_buffer', { workspaceId, relativePath });
}

export async function getAppSettings(): Promise<AppSettings> {
  return invoke<AppSettings>('get_app_settings');
}

export async function updateAppSettings(settings: AppSettings): Promise<AppSettings> {
  return invoke<AppSettings>('update_app_settings', { settings });
}

export async function searchWorkspace(
  query: string,
  caseSensitive: boolean,
  maxResults = 150,
): Promise<SearchResponse> {
  return invoke<SearchResponse>('search_workspace', {
    query,
    caseSensitive,
    maxResults,
  });
}

export async function gitStatus(): Promise<GitStatusSummary> {
  return invoke<GitStatusSummary>('git_status');
}

export async function gitBranches(): Promise<GitBranchInfo[]> {
  return invoke<GitBranchInfo[]>('git_branches');
}

export async function gitFileDiff(relativePath: string, staged: boolean): Promise<GitFileDiff> {
  return invoke<GitFileDiff>('git_file_diff', { relativePath, staged });
}

export async function gitWorktrees(): Promise<GitWorktreeInfo[]> {
  return invoke<GitWorktreeInfo[]>('git_worktrees');
}

export async function gitWorktreeCreate(
  branchName: string,
  createBranch: boolean,
  baseRef?: string,
): Promise<GitWorktreeInfo> {
  return invoke<GitWorktreeInfo>('git_worktree_create', {
    branchName,
    createBranch,
    baseRef: baseRef?.trim() ? baseRef.trim() : null,
  });
}

export async function gitWorktreeRemove(worktreePath: string): Promise<void> {
  return invoke<void>('git_worktree_remove', { worktreePath });
}

export async function ptySpawn(cols: number, rows: number): Promise<string> {
  return invoke<string>('pty_spawn', { cols, rows });
}

export async function ptyWrite(sessionId: string, data: string): Promise<void> {
  return invoke<void>('pty_write', { sessionId, data });
}

export async function ptyResize(sessionId: string, cols: number, rows: number): Promise<void> {
  return invoke<void>('pty_resize', { sessionId, cols, rows });
}

export async function ptyInterrupt(sessionId: string): Promise<void> {
  return invoke<void>('pty_interrupt', { sessionId });
}

export async function ptyClose(sessionId: string): Promise<void> {
  return invoke<void>('pty_close', { sessionId });
}

export async function detectExternalEditors(): Promise<ExternalEditorInfo[]> {
  return invoke<ExternalEditorInfo[]>('detect_external_editors');
}

export async function openInExternalEditor(
  editorId: ExternalEditorId,
  relativePath?: string,
): Promise<void> {
  return invoke<void>('open_in_external_editor', {
    editorId,
    relativePath: relativePath ?? null,
  });
}

export async function onPtyData(
  handler: (payload: PtyDataPayload) => void,
): Promise<UnlistenFn> {
  return listen<PtyDataPayload>('pty:data', (event) => handler(event.payload));
}

export async function onPtyExit(
  handler: (payload: PtyExitPayload) => void,
): Promise<UnlistenFn> {
  return listen<PtyExitPayload>('pty:exit', (event) => handler(event.payload));
}

export async function onWorkspaceFsChanged(
  handler: (payload: WorkspaceFsEventPayload) => void,
): Promise<UnlistenFn> {
  return listen<WorkspaceFsEventPayload>('workspace:fs-changed', (event) =>
    handler(event.payload),
  );
}

export function formatIpcError(err: unknown): string {
  if (typeof err === 'object' && err !== null && 'message' in err) {
    const payload = err as Partial<AppErrorPayload>;
    if (typeof payload.code === 'string' && typeof payload.message === 'string') {
      return `[${payload.code}] ${payload.message}`;
    }
    if (typeof payload.message === 'string') {
      return payload.message;
    }
  }
  if (err instanceof Error) {
    return err.message;
  }
  return String(err);
}
