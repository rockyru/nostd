<script setup lang="ts">
import { markRaw, onBeforeUnmount, onMounted, shallowRef, watch } from 'vue';
import * as monaco from 'monaco-editor';
import { ensureMonacoWorkers } from './monacoWorkers';
import type { EditorTab } from '../../stores/workspace';

const props = defineProps<{
  tab: EditorTab;
  diffMode: boolean;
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

function disposeListeners(): void {
  for (const item of disposables) {
    item.dispose();
  }
  disposables = [];
}

function destroyEditors(): void {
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

function mountEditor(): void {
  if (!containerEl.value) return;
  ensureMonacoWorkers();
  destroyEditors();

  if (props.diffMode) {
    const orig = markRaw(
      monaco.editor.createModel(props.tab.savedContent, props.tab.language),
    );
    const mod = markRaw(monaco.editor.createModel(props.tab.content, props.tab.language));
    const diff = markRaw(
      monaco.editor.createDiffEditor(containerEl.value, {
        theme: 'vs-dark',
        automaticLayout: true,
        renderSideBySide: true,
        fontSize: 13,
        fontFamily: "var(--font-mono)",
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
    return;
  }

  const model = markRaw(monaco.editor.createModel(props.tab.content, props.tab.language));
  const editor = markRaw(
    monaco.editor.create(containerEl.value, {
      model,
      theme: 'vs-dark',
      automaticLayout: true,
      fontSize: 13,
      fontFamily: "var(--font-mono)",
      minimap: { enabled: false },
      tabSize: 2,
      scrollBeyondLastLine: false,
    }),
  );

  editor.addCommand(monaco.KeyMod.CtrlCmd | monaco.KeyCode.KeyS, () => {
    emit('save');
  });

  disposables.push(
    model.onDidChangeContent(() => {
      if (!applyingExternal) {
        emit('update:content', model.getValue());
      }
    }),
    editor.onDidChangeCursorPosition((ev) => {
      emit('cursor', ev.position.lineNumber, ev.position.column);
    }),
  );

  codeModel.value = model;
  codeEditor.value = editor;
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
  () => props.tab.savedContent,
  (nextSaved) => {
    if (originalModel.value && originalModel.value.getValue() !== nextSaved) {
      originalModel.value.setValue(nextSaved);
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

onBeforeUnmount(() => {
  destroyEditors();
});
</script>

<template>
  <div ref="containerEl" class="monaco-host" />
</template>

<style scoped>
.monaco-host {
  width: 100%;
  height: 100%;
  min-height: 0;
}
</style>
