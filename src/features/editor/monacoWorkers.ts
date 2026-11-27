import editorWorker from 'monaco-editor/esm/vs/editor/editor.worker?worker';
import jsonWorker from 'monaco-editor/esm/vs/language/json/json.worker?worker';
import cssWorker from 'monaco-editor/esm/vs/language/css/css.worker?worker';
import htmlWorker from 'monaco-editor/esm/vs/language/html/html.worker?worker';
import tsWorker from 'monaco-editor/esm/vs/language/typescript/ts.worker?worker';

let workersConfigured = false;

export function ensureMonacoWorkers(): void {
  if (workersConfigured || typeof self === 'undefined') {
    return;
  }
  workersConfigured = true;

  // Monaco rejects pending hover/code-action requests with a "Canceled" error
  // when an editor is disposed (e.g. switching tabs). That is expected noise.
  if (typeof window !== 'undefined') {
    window.addEventListener('unhandledrejection', (ev) => {
      const reason = ev.reason as { name?: string; message?: string } | null;
      if (reason && reason.name === 'Canceled' && reason.message === 'Canceled') ev.preventDefault();
    });
  }

  (
    self as unknown as {
      MonacoEnvironment?: {
        getWorker: (_moduleId: string, label: string) => Worker;
      };
    }
  ).MonacoEnvironment = {
    getWorker(_moduleId: string, label: string): Worker {
      if (label === 'json') {
        return new jsonWorker();
      }
      if (label === 'css' || label === 'scss' || label === 'less') {
        return new cssWorker();
      }
      if (label === 'html' || label === 'handlebars' || label === 'razor' || label === 'vue') {
        return new htmlWorker();
      }
      if (label === 'typescript' || label === 'javascript') {
        return new tsWorker();
      }
      return new editorWorker();
    },
  };
}

export function detectLanguage(filePath: string): string {
  const lower = filePath.toLowerCase();
  if (lower.endsWith('.ts') || lower.endsWith('.tsx')) return 'typescript';
  if (lower.endsWith('.js') || lower.endsWith('.mjs') || lower.endsWith('.cjs')) return 'javascript';
  if (lower.endsWith('.vue') || lower.endsWith('.html')) return 'html';
  if (lower.endsWith('.json')) return 'json';
  if (lower.endsWith('.rs')) return 'rust';
  if (lower.endsWith('.md')) return 'markdown';
  if (lower.endsWith('.css')) return 'css';
  if (lower.endsWith('.scss')) return 'scss';
  if (lower.endsWith('.yml') || lower.endsWith('.yaml')) return 'yaml';
  if (lower.endsWith('.sh') || lower.endsWith('.zsh')) return 'shell';
  if (lower.endsWith('.php')) return 'php';
  if (lower.endsWith('.toml') || lower.endsWith('.ini')) return 'ini';
  return 'plaintext';
}
