import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import type {
  AppErrorPayload,
  DirEntry,
  ExternalEditorId,
  ExternalEditorInfo,
  FileContent,
  PtyDataPayload,
  PtyExitPayload,
  SaveResult,
  WorkspaceInfo,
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

export async function writeFile(relativePath: string, content: string): Promise<SaveResult> {
  return invoke<SaveResult>('write_file', { relativePath, content });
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
