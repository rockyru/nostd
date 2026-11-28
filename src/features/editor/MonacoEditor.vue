<script setup lang="ts">
import { markRaw, onBeforeUnmount, onMounted, shallowRef, watch } from 'vue';
import * as monaco from 'monaco-editor';
import { ensureMonacoWorkers } from './monacoWorkers';
import { ensureMonacoThemes, monacoThemeName } from './monacoThemes';
import {
  lspGetDiagnostics,
  lspListActive,
  lspNotifyDocument,
  lspRequestCompletions,
  lspRequestHover,
} from '../../ipc/client';
import type { EditorTab } from '../../stores/workspace';
import type { ThemeMode } from '../../ipc/types';
import type { ReviewMarker } from '../../utils/codeReview';

const props = defineProps<{
  tab: EditorTab;
  diffMode: boolean;
  theme: ThemeMode;
  fontSize: number;
  diffOriginalContent?: string | null;
  revealLine?: number | null;
  revealSeq?: number;
  /** Open code-review findings in this file. */
  reviewMarkers?: ReviewMarker[];
}>();

const emit = defineEmits<{
  (e: 'update:content', value: string): void;
  (e: 'save'): void;
  (e: 'cursor', line: number, column: number): void;
}>();

const containerEl = shallowRef<HTMLElement | null>(null);
const codeEditor = shallowRef<monaco.editor.IStandaloneCodeEditor | null>(null);
const diffEditor = shallowRef<monaco.editor.IStandaloneDiffEditor | null>(null);
const codeModel = shallowRef<monaco.editor.ITextModel | null>(null);
const originalModel = shallowRef<monaco.editor.ITextModel | null>(null);
const modifiedModel = shallowRef<monaco.editor.ITextModel | null>(null);

let disposables: monaco.IDisposable[] = [];
let applyingExternal = false;
let lspDocVersion = 1;
let lspSyncTimer: ReturnType<typeof setTimeout> | null = null;
let lspServerRunning = false;
let reviewDecorations: monaco.editor.IEditorDecorationsCollection | null = null;

function reviewMarkerSeverity(sev: ReviewMarker['severity']): monaco.MarkerSeverity {
  if (sev === 'critical' || sev === 'high') return monaco.MarkerSeverity.Error;
  if (sev === 'medium') return monaco.MarkerSeverity.Warning;
  return monaco.MarkerSeverity.Info;
}

/** Review findings as markers (squiggle, hover, overview ruler) plus a margin stripe. */
function applyReviewMarkers(): void {
  const editor = props.diffMode ? diffEditor.value?.getModifiedEditor() : codeEditor.value;
  const model = props.diffMode ? modifiedModel.value : codeModel.value;
  if (!editor || !model) return;
  const markers = (props.reviewMarkers ?? []).map((m) => {
    const line = Math.min(Math.max(1, m.line), model.getLineCount());
    return { m, line };
  });
  monaco.editor.setModelMarkers(
    model,
    'nostd-review',
    markers.map(({ m, line }) => ({
      startLineNumber: line,
      startColumn: model.getLineFirstNonWhitespaceColumn(line) || 1,
      endLineNumber: line,
      endColumn: model.getLineMaxColumn(line),
      message: m.message,
      severity: reviewMarkerSeverity(m.severity),
      source: 'nostd review',
    })),
  );
  reviewDecorations?.clear();
  reviewDecorations = editor.createDecorationsCollection(
    markers.map(({ m, line }) => ({
      range: new monaco.Range(line, 1, line, 1),
      options: {
        isWholeLine: true,
        linesDecorationsClassName: `nostd-review-line nostd-review-${m.severity}`,
      },
    })),
  );
}

function lspServerForLanguage(lang: string): string | null {
  switch (lang) {
    case 'rust':
      return 'rust-analyzer';
    case 'typescript':
    case 'javascript':
      return 'typescript-language-server';
    case 'html':
      return 'vue-language-server';
    case 'php':
      return 'intelephense';
    case 'python':
      return 'pyright';
    case 'go':
      return 'gopls';
    default:
      return null;
  }
}

async function syncLspDiagnostics(isOpen: boolean): Promise<void> {
  const model = codeModel.value;
  if (!model || props.diffMode) return;
  const serverId = lspServerForLanguage(props.tab.language);
  if (!serverId) return;
  try {
    const active = await lspListActive();
    lspServerRunning = active.some((s) => s.serverId === serverId);
    if (!lspServerRunning) return;
    lspDocVersion += 1;
    await lspNotifyDocument({
      serverId,
      relativePath: props.tab.relativePath,
      languageId: props.tab.language,
      version: lspDocVersion,
      text: model.getValue(),
      isOpen,
    });
    const diags = await lspGetDiagnostics(serverId, props.tab.relativePath);
    monaco.editor.setModelMarkers(
      model,
      'nostd-lsp',
      diags.map((d) => ({
        startLineNumber: d.line + 1,
        startColumn: d.character + 1,
        endLineNumber: d.endLine + 1,
        endColumn: d.endCharacter + 1,
        message: d.source ? `[${d.source}] ${d.message}` : d.message,
        severity:
          d.severity === 1
            ? monaco.MarkerSeverity.Error
            : d.severity === 2
              ? monaco.MarkerSeverity.Warning
              : monaco.MarkerSeverity.Info,
      })),
    );
  } catch {
    // Non-fatal in headless / inactive LSP contexts
  }
}

function disposeListeners(): void {
  for (const item of disposables) {
    item.dispose();
  }
  disposables = [];
}

function destroyEditors(): void {
  if (lspSyncTimer) {
    clearTimeout(lspSyncTimer);
    lspSyncTimer = null;
  }
  lspServerRunning = false;
  reviewDecorations = null;
  disposeListeners();

  if (codeEditor.value) {
    codeEditor.value.dispose();
    codeEditor.value = null;
  }
  if (diffEditor.value) {
    diffEditor.value.dispose();
    diffEditor.value = null;
  }
  if (codeModel.value) {
    codeModel.value.dispose();
    codeModel.value = null;
  }
  if (originalModel.value) {
    originalModel.value.dispose();
    originalModel.value = null;
  }
  if (modifiedModel.value) {
    modifiedModel.value.dispose();
    modifiedModel.value = null;
  }
}

function applyReveal(line: number | null | undefined): void {
  if (!line || line < 1) return;
  const target = props.diffMode ? diffEditor.value?.getModifiedEditor() : codeEditor.value;
  if (!target) return;
  target.revealLineInCenter(line);
  target.setPosition({ lineNumber: line, column: 1 });
  target.focus();
}

function mountEditor(): void {
  if (!containerEl.value) return;
  ensureMonacoWorkers();
  ensureMonacoThemes();
  destroyEditors();

  const theme = monacoThemeName(props.theme);

  if (props.diffMode) {
    const originalText = props.diffOriginalContent ?? props.tab.savedContent;
    const orig = markRaw(monaco.editor.createModel(originalText, props.tab.language));
    const mod = markRaw(monaco.editor.createModel(props.tab.content, props.tab.language));
    const diff = markRaw(
      monaco.editor.createDiffEditor(containerEl.value, {
        theme,
        automaticLayout: true,
        renderSideBySide: true,
        fontSize: props.fontSize,
        fontFamily: "'SF Mono', Menlo, Monaco, 'Cascadia Mono', monospace",
        minimap: { enabled: false },
        scrollBeyondLastLine: false,
      }),
    );
    diff.setModel({ original: orig, modified: mod });

    const modEditor = diff.getModifiedEditor();
    modEditor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => {
      emit('save');
    });

    disposables.push(
      mod.onDidChangeContent(() => {
        if (!applyingExternal) {
          emit('update:content', mod.getValue());
        }
      }),
      modEditor.onDidChangeCursorPosition((ev) => {
        emit('cursor', ev.position.lineNumber, ev.position.column);
      }),
    );

    originalModel.value = orig;
    modifiedModel.value = mod;
    diffEditor.value = diff;
    applyReveal(props.revealLine);
    applyReviewMarkers();
    return;
  }

  const model = markRaw(monaco.editor.createModel(props.tab.content, props.tab.language));
  const editor = markRaw(
    monaco.editor.create(containerEl.value, {
      model,
      theme,
      // Files from an agent's own worktree/repository are view-only here.
      readOnly: !!props.tab.agentSource,
      automaticLayout: true,
      fontSize: props.fontSize,
      fontFamily: "'SF Mono', Menlo, Monaco, 'Cascadia Mono', monospace",
      minimap: { enabled: false },
      tabSize: 2,
      wordWrap: 'on',
      scrollBeyondLastLine: false,
      autoClosingBrackets: 'always',
      autoClosingQuotes: 'always',
      autoSurround: 'languageDefined',
      bracketPairColorization: { enabled: true },
      matchBrackets: 'always',
      guides: { bracketPairs: true, indentation: true },
      autoIndent: 'full',
      quickSuggestions: { other: true, comments: false, strings: true },
      suggestOnTriggerCharacters: true,
      acceptSuggestionOnEnter: 'on',
      tabCompletion: 'on',
      wordBasedSuggestions: 'currentDocument',
    }),
  );

  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => {
    emit('save');
  });

  const activeServerId = lspServerForLanguage(props.tab.language);
  if (activeServerId) {
    const tabPath = props.tab.relativePath;
    disposables.push(
      monaco.languages.registerCompletionItemProvider(props.tab.language, {
        triggerCharacters: ['.', ':', '/'],
        async provideCompletionItems(m, pos) {
          if (m !== model || !lspServerRunning) return { suggestions: [] };
          try {
            const items = await lspRequestCompletions(
              activeServerId,
              tabPath,
              pos.lineNumber - 1,
              pos.column - 1,
            );
            const word = m.getWordUntilPosition(pos);
            const range = {
              startLineNumber: pos.lineNumber,
              endLineNumber: pos.lineNumber,
              startColumn: word.startColumn,
              endColumn: word.endColumn,
            };
            return {
              suggestions: items.map((item) => ({
                label: item.label,
                kind: (item.kind ?? monaco.languages.CompletionItemKind.Text) as monaco.languages.CompletionItemKind,
                detail: item.detail ?? undefined,
                insertText: item.insertText ?? item.label,
                range,
              })),
            };
          } catch {
            return { suggestions: [] };
          }
        },
      }),
      monaco.languages.registerHoverProvider(props.tab.language, {
        async provideHover(m, pos) {
          if (m !== model || !lspServerRunning) return null;
          try {
            const hover = await lspRequestHover(
              activeServerId,
              tabPath,
              pos.lineNumber - 1,
              pos.column - 1,
            );
            if (!hover || !hover.contents) return null;
            return {
              contents: [{ value: hover.contents }],
            };
          } catch {
            return null;
          }
        },
      }),
    );
  }

  const VOID_HTML_TAGS = new Set([
    'area',
    'base',
    'br',
    'col',
    'embed',
    'hr',
    'img',
    'input',
    'link',
    'meta',
    'param',
    'source',
    'track',
    'wbr',
  ]);

  disposables.push(
    model.onDidChangeContent((ev) => {
      if (!applyingExternal) {
        const change = ev.changes[0];
        if (change && change.text === '>' && ev.changes.length === 1) {
          const lang = model.getLanguageId();
          if (['html', 'xml', 'javascript', 'typescript', 'php'].includes(lang)) {
            const pos = editor.getPosition();
            if (pos) {
              const lineText = model.getLineContent(pos.lineNumber);
              const before = lineText.slice(0, pos.column - 1);
              const after = lineText.slice(pos.column - 1);
              const match = before.match(/<([A-Za-z][A-Za-z0-9:._-]*)(?:\s[^<>]*?)?>$/);
              if (
                match &&
                !before.endsWith('/>') &&
                !before.startsWith('</') &&
                !VOID_HTML_TAGS.has(match[1].toLowerCase()) &&
                !after.startsWith(`</${match[1]}>`)
              ) {
                applyingExternal = true;
                editor.executeEdits('nostd-auto-close-tag', [
                  {
                    range: new monaco.Range(pos.lineNumber, pos.column, pos.lineNumber, pos.column),
                    text: `</${match[1]}>`,
                    forceMoveMarkers: true,
                  },
                ]);
                editor.setPosition(pos);
                applyingExternal = false;
              }
            }
          }
        }
        emit('update:content', model.getValue());
        if (lspSyncTimer) clearTimeout(lspSyncTimer);
        lspSyncTimer = setTimeout(() => {
          void syncLspDiagnostics(false);
        }, 350);
      }
    }),
    editor.onDidChangeCursorPosition((ev) => {
      emit('cursor', ev.position.lineNumber, ev.position.column);
    }),
  );

  codeModel.value = model;
  codeEditor.value = editor;
  applyReveal(props.revealLine);
  applyReviewMarkers();
  void syncLspDiagnostics(true);
}

onMounted(() => {
  mountEditor();
});

watch(
  () => [props.tab.relativePath, props.diffMode] as const,
  () => {
    mountEditor();
  },
);

watch(
  () => props.theme,
  (nextTheme) => {
    monaco.editor.setTheme(monacoThemeName(nextTheme));
  },
);

watch(
  () => props.fontSize,
  (nextSize) => {
    codeEditor.value?.updateOptions({ fontSize: nextSize });
    diffEditor.value?.getOriginalEditor().updateOptions({ fontSize: nextSize });
    diffEditor.value?.getModifiedEditor().updateOptions({ fontSize: nextSize });
  },
);

watch(
  () => props.diffOriginalContent ?? props.tab.savedContent,
  (nextOriginal) => {
    if (originalModel.value && originalModel.value.getValue() !== nextOriginal) {
      originalModel.value.setValue(nextOriginal);
    }
  },
);

watch(
  () => props.tab.content,
  (nextContent) => {
    const activeModel = props.diffMode ? modifiedModel.value : codeModel.value;
    if (activeModel && activeModel.getValue() !== nextContent) {
      applyingExternal = true;
      activeModel.setValue(nextContent);
      applyingExternal = false;
    }
  },
);

watch(
  () => [props.revealLine, props.revealSeq] as const,
  ([line]) => {
    applyReveal(line);
  },
);

watch(
  () => JSON.stringify(props.reviewMarkers ?? []),
  () => applyReviewMarkers(),
);

onBeforeUnmount(() => {
  destroyEditors();
});
</script>

<template>
  <div ref="containerEl" class="monaco-host" />
</template>

<style>
/* Margin stripe for review findings (Monaco renders outside scoped styles). */
.nostd-review-line {
  margin-left: 3px;
  width: 3px !important;
  border-radius: 2px;
}
.nostd-review-critical,
.nostd-review-high {
  background: var(--status-failed, #e5484d);
}
.nostd-review-medium {
  background: var(--status-awaiting, #f5a524);
}
.nostd-review-low,
.nostd-review-info {
  background: var(--accent, #3b82f6);
}
</style>

<style scoped>
.monaco-host {
  width: 100%;
  height: 100%;
  min-height: 0;
}
</style>
