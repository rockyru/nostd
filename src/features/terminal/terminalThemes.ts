import type { ITheme } from '@xterm/xterm';
import type { TerminalThemeSetting, ThemeMode } from '../../ipc/types';

/**
 * Full ANSI palettes per theme. Without one, xterm falls back to its default
 * neon green / cyan, which is unreadable on a light background.
 */
const DARK: ITheme = {
  background: '#101010',
  foreground: '#ededed',
  cursor: '#b5fa48',
  cursorAccent: '#101010',
  selectionBackground: 'rgba(181, 250, 72, 0.25)',
  black: '#2a2a2a',
  red: '#e06c6c',
  green: '#b5fa48',
  yellow: '#e5b567',
  blue: '#82aaff',
  magenta: '#c792ea',
  cyan: '#7fd4d4',
  white: '#d4d4d4',
  brightBlack: '#737373',
  brightRed: '#f08a8a',
  brightGreen: '#c8ff70',
  brightYellow: '#f0c987',
  brightBlue: '#a5c2ff',
  brightMagenta: '#dcaaf5',
  brightCyan: '#a3e6e6',
  brightWhite: '#ffffff',
};

/** Dark, saturated ANSI colours that keep ≥4.5:1 contrast on the light canvas. */
const LIGHT: ITheme = {
  background: '#fafaf9',
  foreground: '#18181b',
  cursor: '#4d7c0f',
  cursorAccent: '#fafaf9',
  selectionBackground: 'rgba(77, 124, 15, 0.18)',
  black: '#18181b',
  red: '#b91c1c',
  green: '#3f6212',
  yellow: '#92400e',
  blue: '#1d4ed8',
  magenta: '#7e22ce',
  cyan: '#0e7490',
  white: '#52525b',
  brightBlack: '#52525b',
  brightRed: '#991b1b',
  brightGreen: '#365314',
  brightYellow: '#78350f',
  brightBlue: '#1e40af',
  brightMagenta: '#6b21a8',
  brightCyan: '#155e75',
  brightWhite: '#3f3f46',
};

/** Terminal colours in effect: the terminal setting, or the app theme for "match". */
export function resolveTerminalTheme(
  setting: TerminalThemeSetting | undefined,
  appTheme: ThemeMode,
): ThemeMode {
  return setting === 'dark' || setting === 'light' ? setting : appTheme;
}

export function xtermTheme(mode: ThemeMode): ITheme {
  return mode === 'light' ? LIGHT : DARK;
}

/** ANSI colour keys of a palette, for contrast tests. */
export const ANSI_KEYS = [
  'black',
  'red',
  'green',
  'yellow',
  'blue',
  'magenta',
  'cyan',
  'white',
  'brightBlack',
  'brightRed',
  'brightGreen',
  'brightYellow',
  'brightBlue',
  'brightMagenta',
  'brightCyan',
  'brightWhite',
] as const;
