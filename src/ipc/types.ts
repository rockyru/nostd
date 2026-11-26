export interface WorkspaceInfo {
  canonicalPath: string;
  name: string;
}

export interface WorkspaceRecord {
  id: string;
  canonicalPath: string;
  name: string;
  pinned: boolean;
  lastOpenedMs: number;
}

export interface PersistedTab {
  relativePath: string;
  tabOrder: number;
  cursorLine: number;
  cursorCol: number;
  isActive: boolean;
}

export interface DirtyBufferRecord {
  relativePath: string;
  content: string;
  baseModifiedMs: number | null;
  updatedAtMs: number;
}

export interface WorkspaceSessionState {
  workspace: WorkspaceRecord;
  tabs: PersistedTab[];
  dirtyBuffers: DirtyBufferRecord[];
}

export type ThemeMode = 'dark' | 'light';
export type SidebarPanelId = 'explorer' | 'search' | 'git' | 'settings';

export interface AppSettings {
  theme: ThemeMode;
  editorFontSize: number;
  terminalFontSize: number;
  showTerminal: boolean;
  sidebarPanel: SidebarPanelId;
  lastWorkspacePath: string | null;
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

export interface WorkspaceFsEventPayload {
  paths: string[];
  kind: string;
}

export interface SearchMatch {
  relativePath: string;
  lineNumber: number;
  column: number;
  lineText: string;
}

export interface SearchResponse {
  matches: SearchMatch[];
  truncated: boolean;
  engine: string;
}

export interface GitFileChange {
  relativePath: string;
  indexStatus: string;
  worktreeStatus: string;
  staged: boolean;
  unstaged: boolean;
  untracked: boolean;
}

export interface GitStatusSummary {
  isRepo: boolean;
  branch: string | null;
  headSha: string | null;
  dirty: boolean;
  ahead: number;
  behind: number;
  entries: GitFileChange[];
}

export interface GitBranchInfo {
  name: string;
  headSha: string;
  upstream: string | null;
  isCurrent: boolean;
}

export interface GitFileDiff {
  relativePath: string;
  staged: boolean;
  originalContent: string;
  modifiedContent: string;
  isNewFile: boolean;
  isDeleted: boolean;
}

export interface GitWorktreeInfo {
  path: string;
  headSha: string | null;
  branch: string | null;
  isMain: boolean;
  isDetached: boolean;
  isDirty: boolean;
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
