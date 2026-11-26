import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import {
  detectExternalEditors,
  formatIpcError,
  listDirectory,
  openInExternalEditor as ipcOpenInExternalEditor,
  openWorkspace as ipcOpenWorkspace,
  pickWorkspaceFolder,
  readFile,
  writeFile,
} from '../ipc/client';
import type {
  DirEntry,
  ExternalEditorId,
  ExternalEditorInfo,
  WorkspaceInfo,
} from '../ipc/types';
import { detectLanguage } from '../features/editor/monacoWorkers';

export interface EditorTab {
  relativePath: string;
  name: string;
  content: string;
  savedContent: string;
  language: string;
  dirty: boolean;
}

export const useWorkspaceStore = defineStore('workspace', () => {
  const workspace = ref<WorkspaceInfo | null>(null);
  const entriesByDir = ref<Record<string, DirEntry[]>>({});
  const expandedDirs = ref<Record<string, boolean>>({});
  const openTabs = ref<EditorTab[]>([]);
  const activeTabPath = ref<string | null>(null);
  const diffMode = ref(false);
  const externalEditors = ref<ExternalEditorInfo[]>([]);
  const errorBanner = ref<string | null>(null);
  const statusMessage = ref('Ready');
  const cursorPosition = ref({ line: 1, column: 1 });

  const activeTab = computed(
    () => openTabs.value.find((t) => t.relativePath === activeTabPath.value) ?? null,
  );

  function clearError(): void {
    errorBanner.value = null;
  }

  function setError(err: unknown): void {
    errorBanner.value = formatIpcError(err);
  }

  async function refreshExternalEditors(): Promise<void> {
    try {
      externalEditors.value = await detectExternalEditors();
    } catch (err) {
      setError(err);
    }
  }

  async function openWorkspaceFolderDialog(): Promise<void> {
    try {
      clearError();
      const selected = await pickWorkspaceFolder();
      if (selected) {
        await openWorkspacePath(selected);
      }
    } catch (err) {
      setError(err);
    }
  }

  async function openWorkspacePath(path: string): Promise<void> {
    try {
      clearError();
      const info = await ipcOpenWorkspace(path);
      workspace.value = info;
      entriesByDir.value = {};
      expandedDirs.value = {};
      openTabs.value = [];
      activeTabPath.value = null;
      diffMode.value = false;
      await loadDirectory('');
      statusMessage.value = `Opened ${info.name}`;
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

  async function openFile(relativePath: string): Promise<void> {
    const existing = openTabs.value.find((t) => t.relativePath === relativePath);
    if (existing) {
      activeTabPath.value = existing.relativePath;
      return;
    }

    try {
      clearError();
      const file = await readFile(relativePath);
      const name = relativePath.split('/').pop() ?? relativePath;
      const tab: EditorTab = {
        relativePath: file.relativePath,
        name,
        content: file.content,
        savedContent: file.content,
        language: detectLanguage(file.relativePath),
        dirty: false,
      };
      openTabs.value = [...openTabs.value, tab];
      activeTabPath.value = tab.relativePath;
      statusMessage.value = `Loaded ${tab.relativePath}`;
    } catch (err) {
      setError(err);
    }
  }

  function updateTabContent(relativePath: string, content: string): void {
    const target = openTabs.value.find((t) => t.relativePath === relativePath);
    if (!target) return;
    target.content = content;
    target.dirty = content !== target.savedContent;
  }

  async function saveActiveTab(): Promise<boolean> {
    const tab = activeTab.value;
    if (!tab) return false;

    try {
      clearError();
      const result = await writeFile(tab.relativePath, tab.content);
      tab.savedContent = tab.content;
      tab.dirty = false;
      statusMessage.value = `Saved ${result.relativePath} (${result.sizeBytes} B)`;
      return true;
    } catch (err) {
      setError(err);
      return false;
    }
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
  }

  function setActiveTab(relativePath: string): void {
    activeTabPath.value = relativePath;
  }

  function toggleDiffMode(): void {
    diffMode.value = !diffMode.value;
  }

  function setCursorPosition(line: number, column: number): void {
    cursorPosition.value = { line, column };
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
    workspace,
    entriesByDir,
    expandedDirs,
    openTabs,
    activeTabPath,
    activeTab,
    diffMode,
    externalEditors,
    errorBanner,
    statusMessage,
    cursorPosition,
    clearError,
    refreshExternalEditors,
    openWorkspaceFolderDialog,
    openWorkspacePath,
    loadDirectory,
    toggleDirectory,
    openFile,
    updateTabContent,
    saveActiveTab,
    closeTab,
    setActiveTab,
    toggleDiffMode,
    setCursorPosition,
    openInExternalEditor,
  };
});
