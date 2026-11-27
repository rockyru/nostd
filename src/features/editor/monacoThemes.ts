import * as monaco from 'monaco-editor';
import type { ThemeMode } from '../../ipc/types';

let themesRegistered = false;

export function ensureMonacoThemes(): void {
  if (themesRegistered) return;
  themesRegistered = true;
  monaco.editor.defineTheme('nostd-dark', {
    base: 'vs-dark',
    inherit: true,
    rules: [],
    colors: {
      'editor.background': '#101010',
      'editorGutter.background': '#101010',
      'editorLineNumber.foreground': '#737373',
      'editorLineNumber.activeForeground': '#EDEDED',
      'editorCursor.foreground': '#B5FA48',
      'editor.selectionBackground': '#B5FA4829',
    },
  });
  monaco.editor.defineTheme('nostd-light', {
    base: 'vs',
    inherit: true,
    rules: [],
    colors: {
      'editor.background': '#FAFAF9',
      'editorGutter.background': '#FAFAF9',
      'editorLineNumber.foreground': '#71717A',
      'editorLineNumber.activeForeground': '#18181B',
      'editorCursor.foreground': '#4D7C0F',
      'editor.selectionBackground': '#4D7C0F2E',
    },
  });
}

export function monacoThemeName(mode: ThemeMode): string {
  return mode === 'light' ? 'nostd-light' : 'nostd-dark';
}
