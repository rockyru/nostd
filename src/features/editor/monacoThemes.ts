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
      'editor.background': '#FAFAFA',
      'editorGutter.background': '#FAFAFA',
      'editorLineNumber.foreground': '#737373',
      'editorLineNumber.activeForeground': '#0A0A0A',
      'editorCursor.foreground': '#65A30D',
      'editor.selectionBackground': '#B7F34D38',
    },
  });
}

export function monacoThemeName(mode: ThemeMode): string {
  return mode === 'light' ? 'nostd-light' : 'nostd-dark';
}
