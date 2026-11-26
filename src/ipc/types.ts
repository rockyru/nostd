export interface WorkspaceInfo {
  canonicalPath: string;
  name: string;
}

export interface DirEntry {
  name: string;
  relativePath: string;
  isDir: boolean;
  isSymlink: boolean;
  sizeBytes: number | null;
}

export interface FileContent {
  relativePath: string;
  content: string;
  sizeBytes: number;
  modifiedMs: number | null;
}

export interface SaveResult {
  relativePath: string;
  sizeBytes: number;
  modifiedMs: number | null;
}

export type ExternalEditorId = 'vs-code' | 'zed';

export interface ExternalEditorInfo {
  id: ExternalEditorId;
  name: string;
  appPath: string;
  available: boolean;
}

export interface PtyDataPayload {
  sessionId: string;
  data: string;
}

export interface PtyExitPayload {
  sessionId: string;
  exitCode: number | null;
}

export interface AppErrorPayload {
  code: string;
  message: string;
}
