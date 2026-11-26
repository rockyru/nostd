import * as monaco from 'monaco-editor';
import type { ThemeMode } from '../../ipc/types';
import { ensureMonacoThemes, monacoThemeName } from '../editor/monacoThemes';

/**
 * Syntax highlighting for read-only snippets (agent diffs) using Monaco's
 * colorizer, so colors match the editor theme exactly.
 */

// monaco.editor.colorize() registers document.body for the theme's token CSS
// (mtk* classes), so no editor instance is needed.
let appliedTheme: string | null = null;

function escapeHtml(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

export function plainLines(text: string): string[] {
  const lines = text.split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  return lines.map(escapeHtml);
}

const cache = new Map<string, string[]>();
const CACHE_LIMIT = 200;
const MAX_HIGHLIGHT_CHARS = 200_000;

/** Returns per-line HTML (token spans) for `text`, or escaped plain lines on failure. */
export async function highlightLines(
  text: string,
  languageId: string,
  theme: ThemeMode,
): Promise<string[]> {
  const plain = plainLines(text);
  if (!text || languageId === 'plaintext' || text.length > MAX_HIGHLIGHT_CHARS) return plain;

  ensureMonacoThemes();
  const themeName = monacoThemeName(theme);
  if (appliedTheme !== themeName) {
    // Global in Monaco; editors already follow the same app theme.
    monaco.editor.setTheme(themeName);
    appliedTheme = themeName;
  }

  const key = `${languageId}\u0000${text}`;
  const hit = cache.get(key);
  if (hit) return hit;

  try {
    const html = await monaco.editor.colorize(text, languageId, { tabSize: 2 });
    const lines = html.split(/<br\s*\/?>/);
    while (lines.length > plain.length && lines[lines.length - 1].trim() === '') lines.pop();
    if (lines.length !== plain.length) return plain;
    if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value as string);
    cache.set(key, lines);
    return lines;
  } catch {
    return plain;
  }
}
